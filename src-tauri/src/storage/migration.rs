//! Non-destructive, idempotent Nexora -> VeilCopilot data, credential, and model migration.
//!
//! Safety guarantees:
//! - Legacy root `%LOCALAPPDATA%\com.aidesktop.copilot\` and legacy Credential Manager
//!   prefix `com.aidesktop.copilot/provider` are strictly READ-ONLY forever.
//! - Existing VeilCopilot destination files and credentials are NEVER overwritten.
//! - Journal `migration/nexora-v1.json` stores status enums/sizes only (NEVER secrets or key lengths).
//! - Actual destination filesystem & Credential Manager state always override a stale journal.
//! - Profile directory migrates atomically as a complete validated unit via sibling staging.
//! - Model files copy in chunks with `sync_all()`, SHA-256 verification, cancellation, and disk preflight.
//! - Symlinks, junctions, reparse points, and path traversal names are rejected.

use crate::intelligence::ProviderId;
use crate::storage::conversations::{CONVERSATIONS_FILE_NAME, StoredConversation};
use crate::storage::credentials::{
    CREDENTIAL_SERVICE_PREFIX, CredentialStore, LEGACY_CREDENTIAL_SERVICE_PREFIX,
};
use crate::storage::files::{now_epoch_ms, write_json_atomic};
use crate::storage::profile::{
    DOCUMENTS_DIR_NAME, DocumentRecord, EXTRACTED_DIR_NAME, PROFILE_DIR_NAME, PROFILE_FILE_NAME,
    ProfileData,
};
use crate::storage::settings::{AppSettings, SETTINGS_FILE_NAME};
use crate::transcription::model_manager::ModelManager;
use crate::transcription::streaming_models::StreamingModelManager;
use crate::windows::single_instance::{NamedMutexGuard, SignalOnDrop};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Instant;

#[derive(Debug, Deserialize)]
struct ConversationsMigrationSchema {
    #[serde(default)]
    #[allow(dead_code)]
    version: u32,
    #[serde(default)]
    #[allow(dead_code)]
    active_conversation_id: Option<String>,
    #[serde(default)]
    #[allow(dead_code)]
    conversations: Vec<StoredConversation>,
}

pub const LEGACY_APP_IDENTIFIER: &str = "com.aidesktop.copilot";
pub const NEW_APP_IDENTIFIER: &str = "app.veilcopilot.desktop";
pub const MIGRATION_MUTEX_NAME: &str = "Local\\VeilCopilot.Migration.v1";
pub const MIGRATION_DIR_NAME: &str = "migration";
pub const MIGRATION_JOURNAL_NAME: &str = "nexora-v1.json";
pub const MIGRATION_JOURNAL_VERSION: u32 = 1;
pub const MIGRATION_IN_PROGRESS_ERR: &str =
    "MIGRATION_IN_PROGRESS: VeilCopilot is migrating your Nexora data. Please wait a moment.";
pub const LOW_DISK_SAFETY_MARGIN_BYTES: u64 = 256 * 1024 * 1024;
const COPY_CHUNK_BYTES: usize = 4 * 1024 * 1024;
const STAGING_SENTINEL_NAME: &str = "STAGING_COMPLETE";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MigrationItemStatus {
    NotStarted,
    InProgress,
    Completed,
    CompletedRecovered,
    NotNeeded,
    Copied,
    CopiedRecovered,
    CopiedVerified,
    SkippedExisting,
    SkippedPart,
    NotFound,
    ConflictSkipped,
    PartialConflict,
    DeferredLowDisk,
    SourceCorrupt,
    PartialSourceMissingDocs,
    VerificationFailed,
    PartialFailure,
    Failed,
    Error,
}

impl MigrationItemStatus {
    pub fn is_terminal_ok(self) -> bool {
        matches!(
            self,
            Self::Completed
                | Self::CompletedRecovered
                | Self::NotNeeded
                | Self::Copied
                | Self::CopiedRecovered
                | Self::CopiedVerified
                | Self::SkippedExisting
                | Self::SkippedPart
                | Self::NotFound
                | Self::ConflictSkipped
        )
    }

    pub fn needs_attention(self) -> bool {
        matches!(
            self,
            Self::ConflictSkipped
                | Self::PartialConflict
                | Self::DeferredLowDisk
                | Self::SourceCorrupt
                | Self::PartialSourceMissingDocs
                | Self::VerificationFailed
                | Self::PartialFailure
                | Self::Failed
                | Self::Error
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelFileStatus {
    pub status: MigrationItemStatus,
    pub bytes: u64,
    /// True ONLY when verified against an authoritative pinned catalog SHA-256 digest.
    pub hash_verified_against_catalog: bool,
    /// True when destination byte stream matched source byte stream SHA-256 during copy.
    pub copy_integrity_verified: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MigrationJournal {
    pub version: u32,
    pub overall: MigrationItemStatus,
    pub storage: MigrationItemStatus,
    pub credentials: MigrationItemStatus,
    pub models: MigrationItemStatus,
    pub settings: MigrationItemStatus,
    pub conversations: MigrationItemStatus,
    pub profile: MigrationItemStatus,
    pub backups_copied: u32,
    /// Per-provider status enum ONLY (never secret values or secret lengths).
    pub credential_statuses: BTreeMap<String, MigrationItemStatus>,
    /// Per-relative-model-path status metadata.
    pub model_statuses: BTreeMap<String, ModelFileStatus>,
    pub warnings: Vec<String>,
    pub updated_at_ms: u64,
}

impl Default for MigrationJournal {
    fn default() -> Self {
        Self {
            version: MIGRATION_JOURNAL_VERSION,
            overall: MigrationItemStatus::NotStarted,
            storage: MigrationItemStatus::NotStarted,
            credentials: MigrationItemStatus::NotStarted,
            models: MigrationItemStatus::NotStarted,
            settings: MigrationItemStatus::NotStarted,
            conversations: MigrationItemStatus::NotStarted,
            profile: MigrationItemStatus::NotStarted,
            backups_copied: 0,
            credential_statuses: BTreeMap::new(),
            model_statuses: BTreeMap::new(),
            warnings: Vec::new(),
            updated_at_ms: now_epoch_ms(),
        }
    }
}

impl MigrationJournal {
    pub fn is_all_terminal(&self) -> bool {
        self.storage.is_terminal_ok()
            && self.credentials.is_terminal_ok()
            && self.models.is_terminal_ok()
    }

    fn push_warning(&mut self, msg: String) {
        if self.warnings.len() < 32 && !self.warnings.contains(&msg) {
            self.warnings.push(msg);
        }
    }

    fn recompute_overall(&mut self) {
        let states = [self.storage, self.credentials, self.models];
        if states.iter().any(|s| *s == MigrationItemStatus::InProgress) {
            self.overall = MigrationItemStatus::InProgress;
        } else if states.iter().any(|s| {
            matches!(
                s,
                MigrationItemStatus::Failed
                    | MigrationItemStatus::Error
                    | MigrationItemStatus::PartialFailure
                    | MigrationItemStatus::VerificationFailed
            )
        }) {
            self.overall = MigrationItemStatus::PartialFailure;
        } else if states
            .iter()
            .any(|s| *s == MigrationItemStatus::DeferredLowDisk)
        {
            self.overall = MigrationItemStatus::DeferredLowDisk;
        } else if states.iter().any(|s| s.needs_attention()) {
            self.overall = MigrationItemStatus::ConflictSkipped;
        } else if states.iter().all(|s| *s == MigrationItemStatus::NotNeeded) {
            self.overall = MigrationItemStatus::NotNeeded;
        } else if states.iter().all(|s| s.is_terminal_ok()) {
            self.overall = MigrationItemStatus::Completed;
        }
        self.updated_at_ms = now_epoch_ms();
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MigrationRuntimeStatus {
    pub tier1_active: bool,
    pub tier1_ready: bool,
    pub models_active: bool,
    pub locked_by_other: bool,
    pub models_bytes_done: u64,
    pub models_bytes_total: u64,
    pub active_model_ids: Vec<String>,
    pub has_legacy_data: bool,
    pub journal: MigrationJournal,
}

impl Default for MigrationRuntimeStatus {
    fn default() -> Self {
        Self {
            tier1_active: false,
            tier1_ready: true,
            models_active: false,
            locked_by_other: false,
            models_bytes_done: 0,
            models_bytes_total: 0,
            active_model_ids: Vec::new(),
            has_legacy_data: false,
            journal: MigrationJournal::default(),
        }
    }
}

/// Shared coordinator exposed through Tauri state so IPC commands and shutdown
/// logic can query/gate/cancel migration safely without blocking on `join()`.
pub struct MigrationCoordinator {
    tier1_active: AtomicBool,
    tier1_ready: AtomicBool,
    models_active: AtomicBool,
    locked_by_other: AtomicBool,
    has_legacy_data: AtomicBool,
    models_bytes_done: AtomicU64,
    models_bytes_total: AtomicU64,
    cancel_flag: Arc<AtomicBool>,
    retry_in_progress: AtomicBool,
    active_model_ids: Mutex<HashSet<String>>,
    journal: Mutex<MigrationJournal>,
    tier2_done_rx: Mutex<Option<Receiver<()>>>,
    tier2_handle: Mutex<Option<JoinHandle<()>>>,
    legacy_root: Mutex<Option<PathBuf>>,
    new_root: Mutex<Option<PathBuf>>,
}

impl Default for MigrationCoordinator {
    fn default() -> Self {
        Self::new()
    }
}

impl MigrationCoordinator {
    pub fn new() -> Self {
        Self {
            tier1_active: AtomicBool::new(false),
            tier1_ready: AtomicBool::new(true),
            models_active: AtomicBool::new(false),
            locked_by_other: AtomicBool::new(false),
            has_legacy_data: AtomicBool::new(false),
            models_bytes_done: AtomicU64::new(0),
            models_bytes_total: AtomicU64::new(0),
            cancel_flag: Arc::new(AtomicBool::new(false)),
            retry_in_progress: AtomicBool::new(false),
            active_model_ids: Mutex::new(HashSet::new()),
            journal: Mutex::new(MigrationJournal::default()),
            tier2_done_rx: Mutex::new(None),
            tier2_handle: Mutex::new(None),
            legacy_root: Mutex::new(None),
            new_root: Mutex::new(None),
        }
    }

    pub fn configure_roots(&self, legacy_root: PathBuf, new_root: PathBuf) {
        if let Ok(mut g) = self.legacy_root.lock() {
            *g = Some(legacy_root);
        }
        if let Ok(mut g) = self.new_root.lock() {
            *g = Some(new_root);
        }
    }

    pub fn roots(&self) -> (Option<PathBuf>, Option<PathBuf>) {
        let legacy = self.legacy_root.lock().ok().and_then(|g| g.clone());
        let new = self.new_root.lock().ok().and_then(|g| g.clone());
        (legacy, new)
    }

    pub fn cancel_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.cancel_flag)
    }

    pub fn reset_cancel(&self) {
        self.cancel_flag.store(false, Ordering::SeqCst);
    }

    pub fn signal_cancel(&self) {
        self.cancel_flag.store(true, Ordering::SeqCst);
    }

    pub fn is_tier1_ready(&self) -> bool {
        self.tier1_ready.load(Ordering::SeqCst)
    }

    pub fn set_tier1_state(&self, active: bool, ready: bool) {
        self.tier1_active.store(active, Ordering::SeqCst);
        self.tier1_ready.store(ready, Ordering::SeqCst);
    }

    /// Atomically reserves the single retry slot (prevents double-click TOCTOU races).
    /// Released automatically via `RetryGuard::drop` on return, error, or panic.
    pub fn try_begin_retry(&self) -> Option<RetryGuard<'_>> {
        if self
            .retry_in_progress
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
        {
            Some(RetryGuard {
                flag: &self.retry_in_progress,
            })
        } else {
            None
        }
    }

    /// Reserves `models_active = true` before spawning Tier 2 so download/init
    /// commands cannot slip into the gap between Tier 1 finishing and Tier 2 starting.
    pub fn reserve_models_active(&self) {
        self.models_active.store(true, Ordering::SeqCst);
    }

    pub fn set_locked_by_other(&self, locked: bool) {
        self.locked_by_other.store(locked, Ordering::SeqCst);
    }

    pub fn set_has_legacy_data(&self, has: bool) {
        self.has_legacy_data.store(has, Ordering::SeqCst);
    }

    pub fn set_models_active(&self, active: bool) {
        self.models_active.store(active, Ordering::SeqCst);
        if !active {
            if let Ok(mut set) = self.active_model_ids.lock() {
                set.clear();
            }
        }
    }

    pub fn is_models_active(&self) -> bool {
        self.models_active.load(Ordering::SeqCst)
    }

    pub fn set_active_model_ids(&self, ids: HashSet<String>) {
        if let Ok(mut set) = self.active_model_ids.lock() {
            *set = ids;
        }
    }

    pub fn is_model_migrating(&self, model_id: &str) -> bool {
        if !self.models_active.load(Ordering::SeqCst) {
            return false;
        }
        let Ok(set) = self.active_model_ids.lock() else {
            return true;
        };
        // Fail closed while Tier 2 is reserved before discovery populates `active_model_ids`.
        if set.is_empty() {
            return true;
        }
        set.contains(model_id)
    }

    pub fn set_model_progress(&self, done: u64, total: u64) {
        self.models_bytes_done.store(done, Ordering::SeqCst);
        self.models_bytes_total.store(total, Ordering::SeqCst);
    }

    pub fn set_journal(&self, journal: MigrationJournal) {
        if let Ok(mut g) = self.journal.lock() {
            *g = journal;
        }
    }

    pub fn snapshot(&self) -> MigrationRuntimeStatus {
        let active_model_ids = self
            .active_model_ids
            .lock()
            .map(|g| {
                let mut v: Vec<String> = g.iter().cloned().collect();
                v.sort();
                v
            })
            .unwrap_or_default();
        let journal = self.journal.lock().map(|g| g.clone()).unwrap_or_default();
        MigrationRuntimeStatus {
            tier1_active: self.tier1_active.load(Ordering::SeqCst),
            tier1_ready: self.tier1_ready.load(Ordering::SeqCst),
            models_active: self.models_active.load(Ordering::SeqCst),
            locked_by_other: self.locked_by_other.load(Ordering::SeqCst),
            models_bytes_done: self.models_bytes_done.load(Ordering::SeqCst),
            models_bytes_total: self.models_bytes_total.load(Ordering::SeqCst),
            active_model_ids,
            has_legacy_data: self.has_legacy_data.load(Ordering::SeqCst),
            journal,
        }
    }

    pub fn register_tier2_worker(&self, rx: Receiver<()>, handle: JoinHandle<()>) {
        if let Ok(mut r) = self.tier2_done_rx.lock() {
            *r = Some(rx);
        }
        if let Ok(mut h) = self.tier2_handle.lock() {
            *h = Some(handle);
        }
    }

    /// Signals cancellation and waits until `deadline` using `mpsc::recv_timeout`.
    /// Never calls unbounded `JoinHandle::join()` when the deadline expires.
    pub fn wait_for_tier2_shutdown(&self, deadline: Instant) -> bool {
        self.signal_cancel();
        let rx = self.tier2_done_rx.lock().ok().and_then(|mut g| g.take());
        let finished = match rx {
            Some(rx) => {
                let remain = deadline.saturating_duration_since(Instant::now());
                rx.recv_timeout(remain).is_ok()
            }
            None => true,
        };
        if finished {
            if let Ok(mut h) = self.tier2_handle.lock() {
                if let Some(handle) = h.take() {
                    let _ = handle.join();
                }
            }
        } else if let Ok(mut h) = self.tier2_handle.lock() {
            // Detach cleanly; partial `.migrating` files are cleaned up on next launch.
            let _ = h.take();
        }
        finished
    }
}

pub struct RetryGuard<'a> {
    flag: &'a AtomicBool,
}

impl Drop for RetryGuard<'_> {
    fn drop(&mut self) {
        self.flag.store(false, Ordering::SeqCst);
    }
}

/// Applies the Tier 1 retry transition safely:
/// - On `Err(_)` (including `LOCKED_BY_OTHER`), keeps `tier1_ready = false`, leaves
///   `models_active = false`, and never invokes `init_stores`.
/// - On `Ok(journal)`, reserves `models_active = true` (when models are pending)
///   BEFORE calling `init_stores()` and unlocking `tier1_ready = true`, closing the
///   L-1 race window. Returns `(unlocked, models_pending)`.
pub fn complete_tier1_retry_transition(
    coordinator: &MigrationCoordinator,
    result: &Result<MigrationJournal, String>,
    init_stores: impl FnOnce(),
) -> (bool, bool) {
    let Ok(journal) = result else {
        coordinator.set_tier1_state(false, false);
        coordinator.set_models_active(false);
        return (false, false);
    };
    let models_pending = !journal.models.is_terminal_ok();
    if models_pending {
        coordinator.reserve_models_active();
    }
    init_stores();
    coordinator.set_tier1_state(false, true);
    (true, models_pending)
}

/// Applies the Tier 1 outcome to the coordinator gate: ONLY `Ok(_)` may unlock storage.
/// On `Err(_)` (including `LOCKED_BY_OTHER`), `tier1_ready` stays `false`.
pub fn apply_tier1_result_to_gate<T>(
    coordinator: &MigrationCoordinator,
    result: &Result<T, String>,
) -> bool {
    if result.is_ok() {
        coordinator.set_tier1_state(false, true);
        true
    } else {
        coordinator.set_tier1_state(false, false);
        false
    }
}

/// Injectable disk-free-space check so low-disk behavior is deterministically unit-testable.
pub trait DiskSpaceProvider: Send + Sync {
    fn free_bytes(&self, path: &Path) -> Result<u64, String>;
}

pub struct SystemDiskSpaceProvider;

impl DiskSpaceProvider for SystemDiskSpaceProvider {
    fn free_bytes(&self, path: &Path) -> Result<u64, String> {
        #[cfg(target_os = "windows")]
        {
            win32_fs::free_disk_bytes(path)
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = path;
            Ok(u64::MAX)
        }
    }
}

#[cfg(target_os = "windows")]
mod win32_fs {
    use std::path::Path;

    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
    const INVALID_FILE_ATTRIBUTES: u32 = 0xFFFF_FFFF;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDiskFreeSpaceExW(
            lp_directory_name: *const u16,
            lp_free_bytes_available_to_caller: *mut u64,
            lp_total_number_of_bytes: *mut u64,
            lp_total_number_of_free_bytes: *mut u64,
        ) -> i32;
        fn GetFileAttributesW(lp_file_name: *const u16) -> u32;
        fn GetLastError() -> u32;
    }

    fn to_wide_null(path: &Path) -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        path.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    pub fn free_disk_bytes(path: &Path) -> Result<u64, String> {
        // Walk up to the nearest existing ancestor if destination directory doesn't exist yet.
        let mut probe = path;
        while !probe.exists() {
            match probe.parent() {
                Some(p) => probe = p,
                None => break,
            }
        }
        let wide = to_wide_null(probe);
        let mut avail: u64 = 0;
        let mut total: u64 = 0;
        let mut free: u64 = 0;
        let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut avail, &mut total, &mut free) };
        if ok == 0 {
            let err = unsafe { GetLastError() };
            return Err(format!("GetDiskFreeSpaceExW failed (OS error {})", err));
        }
        Ok(avail)
    }

    pub fn is_reparse_point(path: &Path) -> bool {
        let wide = to_wide_null(path);
        let attrs = unsafe { GetFileAttributesW(wide.as_ptr()) };
        if attrs == INVALID_FILE_ATTRIBUTES {
            return false;
        }
        (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0
    }
}

pub fn is_symlink_or_reparse_point(path: &Path) -> bool {
    if let Ok(meta) = fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            return true;
        }
    }
    #[cfg(target_os = "windows")]
    if win32_fs::is_reparse_point(path) {
        return true;
    }
    false
}

pub fn validate_single_segment_name(name: &str) -> Result<(), String> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed != name
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || trimmed.starts_with('.')
        || trimmed.contains(':')
        || trimmed.contains('\0')
    {
        return Err("Invalid filename rejected (path traversal or unsafe characters).".to_string());
    }
    Ok(())
}

pub fn journal_path(new_root: &Path) -> PathBuf {
    new_root
        .join(MIGRATION_DIR_NAME)
        .join(MIGRATION_JOURNAL_NAME)
}

pub fn legacy_root_from_new(new_root: &Path) -> Option<PathBuf> {
    new_root.parent().map(|p| p.join(LEGACY_APP_IDENTIFIER))
}

pub fn load_journal(new_root: &Path) -> Option<MigrationJournal> {
    let path = journal_path(new_root);
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str::<MigrationJournal>(&raw).ok()
}

pub fn save_journal(new_root: &Path, journal: &mut MigrationJournal) -> Result<(), String> {
    journal.updated_at_ms = now_epoch_ms();
    journal.recompute_overall();
    write_json_atomic(&journal_path(new_root), journal)
}

/// Tier 0 read-only detection: never writes, creates, or modifies any file.
pub fn tier0_needs_migration(
    legacy_root: &Path,
    new_root: &Path,
    creds: &dyn CredentialStore,
) -> (bool, bool, MigrationJournal) {
    let legacy_fs_exists =
        legacy_root.join("storage").is_dir() || legacy_root.join("models").is_dir();
    let legacy_cred_exists = creds.is_available()
        && ProviderId::ALL.iter().any(|p| {
            let legacy_target = format!("{}/{}", LEGACY_CREDENTIAL_SERVICE_PREFIX, p);
            matches!(creds.get_target(&legacy_target), Ok(Some(_)))
        });
    let has_legacy = legacy_fs_exists || legacy_cred_exists;

    if let Some(existing_journal) = load_journal(new_root) {
        if existing_journal.is_all_terminal() {
            return (false, has_legacy, existing_journal);
        }
        // Resume if incomplete / retryable (or stale `.migrating` exists).
        return (true, has_legacy, existing_journal);
    }

    if !has_legacy {
        let mut j = MigrationJournal::default();
        j.storage = MigrationItemStatus::NotNeeded;
        j.credentials = MigrationItemStatus::NotNeeded;
        j.models = MigrationItemStatus::NotNeeded;
        j.settings = MigrationItemStatus::NotNeeded;
        j.conversations = MigrationItemStatus::NotNeeded;
        j.profile = MigrationItemStatus::NotNeeded;
        j.overall = MigrationItemStatus::NotNeeded;
        return (false, false, j);
    }

    (true, true, MigrationJournal::default())
}

/// Removes orphaned `.migrating*` / `.profile-staging-*` temp artifacts without
/// touching live destination data or failing startup if an AV holds a lock.
pub fn cleanup_stale_migration_temps(new_root: &Path) {
    let storage_dir = new_root.join("storage");
    cleanup_entries_matching(&storage_dir, |name| {
        name.starts_with(".profile-staging-") || name.ends_with(".migrating")
    });
    let models_dir = new_root.join("models");
    cleanup_entries_matching(&models_dir, |name| name.ends_with(".migrating"));
    let streaming_dir = models_dir.join("streaming");
    if streaming_dir.is_dir() {
        if let Ok(entries) = fs::read_dir(&streaming_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() && !is_symlink_or_reparse_point(&p) {
                    cleanup_entries_matching(&p, |name| name.ends_with(".migrating"));
                }
            }
        }
    }
}

fn cleanup_entries_matching<F>(dir: &Path, predicate: F)
where
    F: Fn(&str) -> bool,
{
    if !dir.is_dir() || is_symlink_or_reparse_point(dir) {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !predicate(name_str) {
            continue;
        }
        let path = entry.path();
        if is_symlink_or_reparse_point(&path) {
            continue;
        }
        let res = if path.is_dir() {
            fs::remove_dir_all(&path)
        } else {
            fs::remove_file(&path)
        };
        if let Err(err) = res {
            tracing::warn!(
                path = %path.display(),
                error = %err,
                "Failed to remove stale migration temp artifact (will retry next launch)"
            );
        }
    }
}

pub fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(|e| format!("Failed to open file for hash: {}", e))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("Failed to read file for hash: {}", e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

struct CopyVerifyOutcome {
    bytes: u64,
    catalog_verified: bool,
}

fn copy_file_synced_verified<F>(
    src: &Path,
    dst_tmp: &Path,
    expected_catalog_sha256: Option<&str>,
    cancel_flag: Option<&AtomicBool>,
    mut on_chunk: F,
) -> Result<CopyVerifyOutcome, String>
where
    F: FnMut(u64),
{
    if is_symlink_or_reparse_point(src) {
        return Err("Refusing to migrate symlink or reparse point.".to_string());
    }
    let parent = dst_tmp
        .parent()
        .ok_or_else(|| "Invalid temp destination path.".to_string())?;
    fs::create_dir_all(parent).map_err(|e| format!("Failed to create destination dir: {}", e))?;

    let mut reader = File::open(src).map_err(|e| format!("Failed to open source file: {}", e))?;
    let mut writer =
        File::create(dst_tmp).map_err(|e| format!("Failed to create staging file: {}", e))?;

    let mut src_hasher = Sha256::new();
    let mut buf = vec![0u8; COPY_CHUNK_BYTES];
    let mut total: u64 = 0;

    let copy_res: Result<(), String> = (|| {
        loop {
            if let Some(flag) = cancel_flag {
                if flag.load(Ordering::SeqCst) {
                    return Err("CANCELLED".to_string());
                }
            }
            let n = reader
                .read(&mut buf)
                .map_err(|e| format!("Failed to read source file: {}", e))?;
            if n == 0 {
                break;
            }
            src_hasher.update(&buf[..n]);
            writer
                .write_all(&buf[..n])
                .map_err(|e| format!("Failed to write staging file: {}", e))?;
            total += n as u64;
            on_chunk(n as u64);
        }
        writer
            .sync_all()
            .map_err(|e| format!("Failed to sync staging file: {}", e))?;
        Ok(())
    })();

    drop(writer);
    drop(reader);

    if let Err(err) = copy_res {
        let _ = fs::remove_file(dst_tmp);
        return Err(err);
    }

    let src_hash = format!("{:x}", src_hasher.finalize());
    let dst_hash = sha256_file(dst_tmp).map_err(|e| {
        let _ = fs::remove_file(dst_tmp);
        e
    })?;

    if dst_hash != src_hash {
        let _ = fs::remove_file(dst_tmp);
        return Err(
            "Copy integrity mismatch (destination SHA-256 differs from source).".to_string(),
        );
    }

    let mut catalog_verified = false;
    if let Some(expected) = expected_catalog_sha256 {
        let trimmed = expected.trim();
        if !trimmed.is_empty() {
            if !dst_hash.eq_ignore_ascii_case(trimmed) {
                let _ = fs::remove_file(dst_tmp);
                return Err(
                    "Authoritative model SHA-256 verification failed (hash mismatch).".to_string(),
                );
            }
            catalog_verified = true;
        }
    }

    Ok(CopyVerifyOutcome {
        bytes: total,
        catalog_verified,
    })
}

fn migrate_json_file<T>(
    src: &Path,
    dst: &Path,
    corrupt_snapshot_dir: &Path,
    file_label: &str,
) -> (MigrationItemStatus, Option<String>)
where
    T: for<'de> Deserialize<'de>,
{
    if is_symlink_or_reparse_point(src) {
        return (
            MigrationItemStatus::Error,
            Some(format!(
                "Skipped symlink/reparse source for {}.",
                file_label
            )),
        );
    }

    let src_exists = src.is_file();
    let dst_exists = dst.is_file();

    if !src_exists {
        return if dst_exists {
            (MigrationItemStatus::SkippedExisting, None)
        } else {
            (MigrationItemStatus::NotFound, None)
        };
    }

    // Destination ALWAYS wins over journal state to prevent overwriting newer VeilCopilot data.
    if dst_exists {
        let same_hash = match (sha256_file(src), sha256_file(dst)) {
            (Ok(s), Ok(d)) => s == d,
            _ => false,
        };
        return if same_hash {
            (MigrationItemStatus::CompletedRecovered, None)
        } else {
            (
                MigrationItemStatus::ConflictSkipped,
                Some(format!(
                    "Existing VeilCopilot {} preserved (differs from legacy Nexora copy).",
                    file_label
                )),
            )
        };
    }

    let raw = match fs::read(src) {
        Ok(b) => b,
        Err(err) => {
            return (
                MigrationItemStatus::Error,
                Some(format!("Failed to read legacy {}: {}", file_label, err)),
            );
        }
    };

    if let Err(parse_err) = serde_json::from_slice::<T>(&raw) {
        // Preserve recoverable raw snapshot without overwriting destination or source.
        if fs::create_dir_all(corrupt_snapshot_dir).is_ok() {
            let snap_name = format!("{}.corrupt.{}.bak", file_label, now_epoch_ms());
            let snap_path = corrupt_snapshot_dir.join(snap_name);
            if let Ok(mut f) = File::create(&snap_path) {
                let _ = f.write_all(&raw);
                let _ = f.sync_all();
            }
        }
        return (
            MigrationItemStatus::SourceCorrupt,
            Some(format!(
                "Legacy {} was invalid JSON ({}); raw snapshot saved for recovery.",
                file_label, parse_err
            )),
        );
    }

    let tmp_path = dst.with_extension("json.migrating");
    if let Some(parent) = dst.parent() {
        if let Err(err) = fs::create_dir_all(parent) {
            return (
                MigrationItemStatus::Error,
                Some(format!("Failed to create storage directory: {}", err)),
            );
        }
    }

    let copy_res = copy_file_synced_verified(src, &tmp_path, None, None, |_| {});
    if let Err(err) = copy_res {
        return (
            MigrationItemStatus::Error,
            Some(format!("Failed to stage {}: {}", file_label, err)),
        );
    }

    if let Err(err) = fs::rename(&tmp_path, dst) {
        let _ = fs::remove_file(&tmp_path);
        return (
            MigrationItemStatus::Error,
            Some(format!("Failed to promote {}: {}", file_label, err)),
        );
    }

    (MigrationItemStatus::Copied, None)
}

fn collect_document_refs(
    record: &DocumentRecord,
    docs_refs: &mut Vec<String>,
    ext_refs: &mut Vec<String>,
) {
    if let Some(ref s) = record.stored_file_name {
        if !s.trim().is_empty() {
            docs_refs.push(s.clone());
        }
    }
    if let Some(ref s) = record.extracted_text_file {
        if !s.trim().is_empty() {
            ext_refs.push(s.clone());
        }
    }
    if let Some(ref s) = record.content_text_file {
        if !s.trim().is_empty() {
            ext_refs.push(s.clone());
        }
    }
}

fn dir_contains_any_file(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file() {
            return true;
        }
        if p.is_dir() && dir_contains_any_file(&p) {
            return true;
        }
    }
    false
}

fn verify_profile_doc_refs(profile_dir: &Path, data: &ProfileData) -> Result<(), String> {
    let mut docs_refs = Vec::new();
    let mut ext_refs = Vec::new();
    if let Some(ref r) = data.resume {
        collect_document_refs(r, &mut docs_refs, &mut ext_refs);
    }
    if let Some(ref jd) = data.job_description.document {
        collect_document_refs(jd, &mut docs_refs, &mut ext_refs);
    }
    for entry in &data.knowledge {
        if let Some(ref doc) = entry.document {
            collect_document_refs(doc, &mut docs_refs, &mut ext_refs);
        }
    }

    let docs_dir = profile_dir.join(DOCUMENTS_DIR_NAME);
    for name in docs_refs {
        validate_single_segment_name(&name)?;
        let p = docs_dir.join(&name);
        if is_symlink_or_reparse_point(&p) || !p.is_file() {
            return Err(format!(
                "Referenced profile document missing or unsafe: '{}'",
                name
            ));
        }
    }

    let ext_dir = profile_dir.join(EXTRACTED_DIR_NAME);
    for name in ext_refs {
        validate_single_segment_name(&name)?;
        let p = ext_dir.join(&name);
        if is_symlink_or_reparse_point(&p) || !p.is_file() {
            return Err(format!(
                "Referenced extracted text file missing or unsafe: '{}'",
                name
            ));
        }
    }

    Ok(())
}

fn copy_flat_dir_verified(src_dir: &Path, dst_dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dst_dir).map_err(|e| format!("Failed to create dir: {}", e))?;
    if !src_dir.exists() {
        return Ok(());
    }
    if is_symlink_or_reparse_point(src_dir) {
        return Err("Profile subdirectory is a symlink or reparse point.".to_string());
    }
    let entries = fs::read_dir(src_dir).map_err(|e| format!("Failed to read dir: {}", e))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("Failed to inspect dir entry: {}", e))?;
        let name = entry.file_name();
        let name_str = name
            .to_str()
            .ok_or_else(|| "Non-UTF-8 filename in profile directory.".to_string())?;
        validate_single_segment_name(name_str)?;
        let src_path = entry.path();
        if is_symlink_or_reparse_point(&src_path) {
            return Err(format!(
                "Refusing to migrate symlink/reparse point '{}'.",
                name_str
            ));
        }
        if !src_path.is_file() {
            return Err(format!(
                "Unexpected nested directory '{}' in profile folder.",
                name_str
            ));
        }
        let dst_path = dst_dir.join(name_str);
        copy_file_synced_verified(&src_path, &dst_path, None, None, |_| {})?;
    }
    Ok(())
}

/// Whole-directory atomic profile migration handling States A, B, C, and D.
fn migrate_profile_dir(
    legacy_storage: &Path,
    new_storage: &Path,
    corrupt_snapshot_dir: &Path,
) -> (MigrationItemStatus, Option<String>) {
    let src_profile = legacy_storage.join(PROFILE_DIR_NAME);
    let dst_profile = new_storage.join(PROFILE_DIR_NAME);
    let src_json = src_profile.join(PROFILE_FILE_NAME);
    let dst_json = dst_profile.join(PROFILE_FILE_NAME);

    if is_symlink_or_reparse_point(&src_profile) {
        return (
            MigrationItemStatus::Error,
            Some("Legacy profile directory is a symlink or reparse point; skipped.".to_string()),
        );
    }

    if !src_profile.is_dir() || !src_json.is_file() {
        return if dst_json.is_file() {
            (MigrationItemStatus::SkippedExisting, None)
        } else {
            (MigrationItemStatus::NotFound, None)
        };
    }

    let mut empty_shell_to_remove: Option<PathBuf> = None;

    // Handle existing destination states BEFORE staging/renaming.
    if dst_profile.exists() {
        if dst_json.is_file() {
            // State C: destination has profile.json — NEVER overwrite!
            let same_hash = match (sha256_file(&src_json), sha256_file(&dst_json)) {
                (Ok(s), Ok(d)) => s == d,
                _ => false,
            };
            return if same_hash {
                match fs::read_to_string(&dst_json)
                    .ok()
                    .and_then(|s| serde_json::from_str::<ProfileData>(&s).ok())
                {
                    Some(data) if verify_profile_doc_refs(&dst_profile, &data).is_ok() => {
                        (MigrationItemStatus::CompletedRecovered, None)
                    }
                    _ => (
                        MigrationItemStatus::PartialConflict,
                        Some("Destination profile.json matches legacy, but referenced documents are missing.".to_string()),
                    ),
                }
            } else {
                (
                    MigrationItemStatus::ConflictSkipped,
                    Some("Existing VeilCopilot profile preserved (differs from legacy Nexora profile).".to_string()),
                )
            };
        }

        if dir_contains_any_file(&dst_profile) {
            // State D: non-empty destination without profile.json — NEVER delete/overwrite!
            return (
                MigrationItemStatus::PartialConflict,
                Some("Destination profile folder contains files without profile.json; preserved for manual review.".to_string()),
            );
        }

        // State B: empty directory shell only. Do NOT remove it until staging succeeds!
        empty_shell_to_remove = Some(dst_profile.clone());
    }

    // Validate legacy profile.json BEFORE copying documents.
    let raw_json = match fs::read(&src_json) {
        Ok(b) => b,
        Err(err) => {
            return (
                MigrationItemStatus::Error,
                Some(format!("Failed to read legacy profile.json: {}", err)),
            );
        }
    };
    let parsed: ProfileData = match serde_json::from_slice(&raw_json) {
        Ok(p) => p,
        Err(parse_err) => {
            if fs::create_dir_all(corrupt_snapshot_dir).is_ok() {
                let snap = corrupt_snapshot_dir
                    .join(format!("profile.json.corrupt.{}.bak", now_epoch_ms()));
                if let Ok(mut f) = File::create(&snap) {
                    let _ = f.write_all(&raw_json);
                    let _ = f.sync_all();
                }
            }
            return (
                MigrationItemStatus::SourceCorrupt,
                Some(format!(
                    "Legacy profile.json was invalid JSON ({}); raw snapshot saved.",
                    parse_err
                )),
            );
        }
    };

    // Stage complete profile tree in sibling directory inside `storage/`.
    let staging = new_storage.join(format!(
        ".profile-staging-{}-{}",
        std::process::id(),
        now_epoch_ms()
    ));
    let stage_res: Result<(), (MigrationItemStatus, String)> = (|| {
        fs::create_dir_all(&staging).map_err(|e| {
            (
                MigrationItemStatus::Error,
                format!("Failed to create profile staging dir: {}", e),
            )
        })?;
        copy_flat_dir_verified(
            &src_profile.join(DOCUMENTS_DIR_NAME),
            &staging.join(DOCUMENTS_DIR_NAME),
        )
        .map_err(|e| (MigrationItemStatus::Error, e))?;
        copy_flat_dir_verified(
            &src_profile.join(EXTRACTED_DIR_NAME),
            &staging.join(EXTRACTED_DIR_NAME),
        )
        .map_err(|e| (MigrationItemStatus::Error, e))?;

        verify_profile_doc_refs(&staging, &parsed)
            .map_err(|e| (MigrationItemStatus::PartialSourceMissingDocs, e))?;

        copy_file_synced_verified(
            &src_json,
            &staging.join(PROFILE_FILE_NAME),
            None,
            None,
            |_| {},
        )
        .map_err(|e| (MigrationItemStatus::Error, e))?;

        let mut sentinel = File::create(staging.join(STAGING_SENTINEL_NAME)).map_err(|e| {
            (
                MigrationItemStatus::Error,
                format!("Failed to create staging sentinel: {}", e),
            )
        })?;
        sentinel
            .write_all(b"ok")
            .and_then(|_| sentinel.sync_all())
            .map_err(|e| {
                (
                    MigrationItemStatus::Error,
                    format!("Failed to sync staging sentinel: {}", e),
                )
            })?;
        Ok(())
    })();

    if let Err((status, msg)) = stage_res {
        let _ = fs::remove_dir_all(&staging);
        return (status, Some(msg));
    }

    // State B cleanup happens strictly AFTER staging & validation succeed.
    let mut moved_empty_aside: Option<PathBuf> = None;
    if let Some(empty_dir) = empty_shell_to_remove {
        if empty_dir.exists() && !dir_contains_any_file(&empty_dir) {
            let aside = new_storage.join(format!(".profile-empty-{}", now_epoch_ms()));
            if let Err(err) = fs::rename(&empty_dir, &aside) {
                let _ = fs::remove_dir_all(&staging);
                return (
                    MigrationItemStatus::Error,
                    Some(format!("Failed to move empty profile shell aside: {}", err)),
                );
            }
            moved_empty_aside = Some(aside);
        }
    }

    // State A: single same-volume atomic directory rename.
    if let Err(err) = fs::rename(&staging, &dst_profile) {
        let _ = fs::remove_dir_all(&staging);
        if let Some(aside) = moved_empty_aside {
            let _ = fs::rename(&aside, &dst_profile);
        }
        return (
            MigrationItemStatus::Error,
            Some(format!(
                "Failed to atomically promote profile directory: {}",
                err
            )),
        );
    }

    if let Some(aside) = moved_empty_aside {
        let _ = fs::remove_dir_all(&aside);
    }

    // Clean inert staging sentinel best-effort.
    let _ = fs::remove_file(dst_profile.join(STAGING_SENTINEL_NAME));
    (MigrationItemStatus::Copied, None)
}

fn migrate_corrupt_backups(legacy_storage: &Path, new_storage: &Path) -> u32 {
    if !legacy_storage.is_dir() || is_symlink_or_reparse_point(legacy_storage) {
        return 0;
    }
    let backup_dir = new_storage.join("legacy-backups");
    let mut copied: u32 = 0;
    let Ok(entries) = fs::read_dir(legacy_storage) else {
        return 0;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !name_str.contains(".corrupt.") || !name_str.ends_with(".bak") {
            continue;
        }
        let src = entry.path();
        if !src.is_file() || is_symlink_or_reparse_point(&src) {
            continue;
        }
        let dst = backup_dir.join(name_str);
        if dst.exists() {
            continue;
        }
        if copy_file_synced_verified(&src, &dst, None, None, |_| {}).is_ok() {
            copied += 1;
        }
    }
    copied
}

/// Migrates all 15 `ProviderId` credentials strictly in memory using `SecretString`.
/// NEVER logs secret values or secret lengths. NEVER deletes legacy entries.
pub fn migrate_credentials_with_prefixes(
    creds: &dyn CredentialStore,
    legacy_prefix: &str,
    new_prefix: &str,
    journal: &mut MigrationJournal,
) {
    if !creds.is_available() {
        journal.credentials = MigrationItemStatus::Error;
        journal.push_warning(
            "Windows Credential Manager is unavailable; credentials could not be migrated."
                .to_string(),
        );
        return;
    }

    let mut any_error = false;
    let mut any_copied = false;
    let mut any_existing = false;

    for provider in ProviderId::ALL {
        let key = provider.to_string();
        let legacy_target = format!("{}/{}", legacy_prefix, key);
        let new_target = format!("{}/{}", new_prefix, key);

        // Read existing destination first so newer VeilCopilot keys are NEVER overwritten.
        let existing_new = match creds.get_target(&new_target) {
            Ok(v) => v,
            Err(err) => {
                any_error = true;
                journal
                    .credential_statuses
                    .insert(key, MigrationItemStatus::Error);
                journal.push_warning(format!(
                    "Failed checking destination credential for {}: {}",
                    provider, err
                ));
                continue;
            }
        };

        let legacy_val = match creds.get_target(&legacy_target) {
            Ok(v) => v,
            Err(err) => {
                if existing_new.is_some() {
                    any_existing = true;
                    journal
                        .credential_statuses
                        .insert(key, MigrationItemStatus::SkippedExisting);
                } else {
                    any_error = true;
                    journal
                        .credential_statuses
                        .insert(key, MigrationItemStatus::Error);
                    journal.push_warning(format!(
                        "Failed reading legacy credential for {}: {}",
                        provider, err
                    ));
                }
                continue;
            }
        };

        match (existing_new, legacy_val) {
            (Some(new_sec), Some(old_sec)) => {
                let same = new_sec.expose().as_bytes() == old_sec.expose().as_bytes();
                drop(new_sec);
                drop(old_sec);
                if same {
                    any_copied = true;
                    journal
                        .credential_statuses
                        .insert(key, MigrationItemStatus::CopiedRecovered);
                } else {
                    any_existing = true;
                    journal
                        .credential_statuses
                        .insert(key, MigrationItemStatus::SkippedExisting);
                }
            }
            (Some(new_sec), None) => {
                drop(new_sec);
                any_existing = true;
                journal
                    .credential_statuses
                    .insert(key, MigrationItemStatus::SkippedExisting);
            }
            (None, None) => {
                journal
                    .credential_statuses
                    .insert(key, MigrationItemStatus::NotFound);
            }
            (None, Some(old_sec)) => {
                if let Err(err) = creds.set_target(&new_target, old_sec.expose()) {
                    drop(old_sec);
                    any_error = true;
                    journal
                        .credential_statuses
                        .insert(key, MigrationItemStatus::Error);
                    journal.push_warning(format!(
                        "Failed writing migrated credential for {}: {}",
                        provider, err
                    ));
                    continue;
                }

                // Mandatory read-back verification before marking copied.
                let verified = match creds.get_target(&new_target) {
                    Ok(Some(read_back)) => {
                        let ok = read_back.expose().as_bytes() == old_sec.expose().as_bytes();
                        drop(read_back);
                        ok
                    }
                    _ => false,
                };
                drop(old_sec);

                if verified {
                    any_copied = true;
                    journal
                        .credential_statuses
                        .insert(key, MigrationItemStatus::Copied);
                } else {
                    // Roll back only the newly written bad target; legacy remains untouched.
                    let _ = creds.delete_target(&new_target);
                    any_error = true;
                    journal
                        .credential_statuses
                        .insert(key, MigrationItemStatus::VerificationFailed);
                    journal.push_warning(format!(
                        "Credential read-back verification failed for {}; rolled back new entry.",
                        provider
                    ));
                }
            }
        }
    }

    journal.credentials = if any_error {
        MigrationItemStatus::PartialFailure
    } else if any_copied {
        MigrationItemStatus::Completed
    } else if any_existing {
        MigrationItemStatus::SkippedExisting
    } else {
        MigrationItemStatus::NotNeeded
    };
}

/// Runs Tier 1 migration (storage, atomic profile, backups, and all 15 credentials)
/// on the caller's worker thread while holding `Local\VeilCopilot.Migration.v1`.
pub fn run_tier1_migration(
    legacy_root: &Path,
    new_root: &Path,
    creds: &dyn CredentialStore,
    mutex_name: &str,
    coordinator: &MigrationCoordinator,
) -> Result<MigrationJournal, String> {
    let _mutex = match NamedMutexGuard::try_acquire(mutex_name)? {
        Some(g) => g,
        None => {
            coordinator.set_locked_by_other(true);
            return Err(
                "LOCKED_BY_OTHER: Another VeilCopilot instance is running migration.".to_string(),
            );
        }
    };
    coordinator.set_locked_by_other(false);

    cleanup_stale_migration_temps(new_root);

    let mut journal = load_journal(new_root).unwrap_or_default();
    journal.storage = MigrationItemStatus::InProgress;
    journal.credentials = MigrationItemStatus::InProgress;
    let _ = save_journal(new_root, &mut journal);
    coordinator.set_journal(journal.clone());

    let legacy_storage = legacy_root.join("storage");
    let new_storage = new_root.join("storage");
    let corrupt_dir = new_storage.join("legacy-corrupt-snapshots");

    // 1. settings.json
    let (settings_st, settings_warn) = migrate_json_file::<AppSettings>(
        &legacy_storage.join(SETTINGS_FILE_NAME),
        &new_storage.join(SETTINGS_FILE_NAME),
        &corrupt_dir,
        SETTINGS_FILE_NAME,
    );
    journal.settings = settings_st;
    if let Some(w) = settings_warn {
        journal.push_warning(w);
    }
    let _ = save_journal(new_root, &mut journal);

    // 2. conversations.json
    let (conv_st, conv_warn) = migrate_json_file::<ConversationsMigrationSchema>(
        &legacy_storage.join(CONVERSATIONS_FILE_NAME),
        &new_storage.join(CONVERSATIONS_FILE_NAME),
        &corrupt_dir,
        CONVERSATIONS_FILE_NAME,
    );
    journal.conversations = conv_st;
    if let Some(w) = conv_warn {
        journal.push_warning(w);
    }
    let _ = save_journal(new_root, &mut journal);

    // 3. Atomic whole-directory profile/
    let (prof_st, prof_warn) = migrate_profile_dir(&legacy_storage, &new_storage, &corrupt_dir);
    journal.profile = prof_st;
    if let Some(w) = prof_warn {
        journal.push_warning(w);
    }

    // 4. Optional legacy corruption backups
    journal.backups_copied = migrate_corrupt_backups(&legacy_storage, &new_storage);

    let storage_states = [journal.settings, journal.conversations, journal.profile];
    journal.storage = if storage_states.iter().any(|s| {
        matches!(
            s,
            MigrationItemStatus::Error
                | MigrationItemStatus::Failed
                | MigrationItemStatus::PartialFailure
        )
    }) {
        MigrationItemStatus::PartialFailure
    } else if storage_states.iter().any(|s| {
        matches!(
            s,
            MigrationItemStatus::PartialConflict | MigrationItemStatus::PartialSourceMissingDocs
        )
    }) {
        MigrationItemStatus::PartialConflict
    } else if storage_states
        .iter()
        .any(|s| *s == MigrationItemStatus::SourceCorrupt)
    {
        MigrationItemStatus::SourceCorrupt
    } else if storage_states
        .iter()
        .any(|s| *s == MigrationItemStatus::ConflictSkipped)
    {
        MigrationItemStatus::ConflictSkipped
    } else if storage_states.iter().all(|s| {
        matches!(
            s,
            MigrationItemStatus::NotFound | MigrationItemStatus::NotNeeded
        )
    }) {
        MigrationItemStatus::NotNeeded
    } else {
        MigrationItemStatus::Completed
    };
    let _ = save_journal(new_root, &mut journal);

    // 5. All 15 provider credentials
    migrate_credentials_with_prefixes(
        creds,
        LEGACY_CREDENTIAL_SERVICE_PREFIX,
        CREDENTIAL_SERVICE_PREFIX,
        &mut journal,
    );

    // Check if any Tier 2 models need migration without clearing deferred/partial status.
    let pending_models = discover_legacy_model_files(legacy_root, new_root);
    if pending_models.is_empty() && !journal.models.needs_attention() {
        journal.models = MigrationItemStatus::NotNeeded;
    } else if !journal.models.is_terminal_ok()
        && !matches!(
            journal.models,
            MigrationItemStatus::DeferredLowDisk
                | MigrationItemStatus::PartialFailure
                | MigrationItemStatus::VerificationFailed
        )
    {
        journal.models = MigrationItemStatus::NotStarted;
    }

    let _ = save_journal(new_root, &mut journal);
    coordinator.set_journal(journal.clone());
    Ok(journal)
}

#[derive(Debug, Clone)]
pub struct ModelMigrationEntry {
    /// Logical model id (e.g. `"base"`, `"hinglish-swift-q5_1"`, `"zipformer-en-2023-06-26"`).
    pub model_id: String,
    /// Relative key under `models/` for journal tracking.
    pub rel_key: String,
    pub src: PathBuf,
    pub dst: PathBuf,
    pub expected_sha256: Option<String>,
    pub bytes: u64,
}

/// Discovers eligible Whisper and Sherpa-ONNX model files (skipping `*.part` and symlinks).
pub fn discover_legacy_model_files(
    legacy_root: &Path,
    new_root: &Path,
) -> Vec<ModelMigrationEntry> {
    let legacy_models = legacy_root.join("models");
    let new_models = new_root.join("models");
    let mut out = Vec::new();
    if !legacy_models.is_dir() || is_symlink_or_reparse_point(&legacy_models) {
        return out;
    }

    // Whisper GGML models
    let whisper_mgr = ModelManager::new(legacy_models.clone());
    for name in whisper_mgr.list_available_models() {
        if let Some(info) = whisper_mgr.model_info(&name) {
            let filename = info.filename();
            if filename.ends_with(".part") {
                continue;
            }
            let src = legacy_models.join(&filename);
            if !src.is_file() || is_symlink_or_reparse_point(&src) {
                continue;
            }
            let bytes = fs::metadata(&src).map(|m| m.len()).unwrap_or(0);
            if bytes == 0 {
                continue;
            }
            let expected = if info.checksum.trim().is_empty() {
                None
            } else {
                Some(info.checksum.clone())
            };
            out.push(ModelMigrationEntry {
                model_id: name,
                rel_key: filename.clone(),
                src,
                dst: new_models.join(&filename),
                expected_sha256: expected,
                bytes,
            });
        }
    }

    // Sherpa-ONNX streaming models
    let streaming_mgr = StreamingModelManager::new(legacy_models.clone());
    for item in streaming_mgr.list_catalog() {
        let Some(spec) = StreamingModelManager::spec(&item.id) else {
            continue;
        };
        let src_dir = legacy_models.join("streaming").join(&spec.id);
        let dst_dir = new_models.join("streaming").join(&spec.id);
        if !src_dir.is_dir() || is_symlink_or_reparse_point(&src_dir) {
            continue;
        }
        for file_spec in spec.files {
            if file_spec.filename.ends_with(".part") {
                continue;
            }
            let src = src_dir.join(&file_spec.filename);
            if !src.is_file() || is_symlink_or_reparse_point(&src) {
                continue;
            }
            let bytes = fs::metadata(&src).map(|m| m.len()).unwrap_or(0);
            if bytes == 0 {
                continue;
            }
            let expected = if file_spec.sha256.trim().is_empty() {
                None
            } else {
                Some(file_spec.sha256.clone())
            };
            out.push(ModelMigrationEntry {
                model_id: spec.id.clone(),
                rel_key: format!("streaming/{}/{}", spec.id, file_spec.filename),
                src,
                dst: dst_dir.join(&file_spec.filename),
                expected_sha256: expected,
                bytes,
            });
        }
    }

    out
}

/// Runs Tier 2 background model migration with disk-space preflight, chunked copy,
/// SHA-256 verification, cancellation, and durable per-file journal updates.
pub fn run_tier2_model_migration(
    legacy_root: &Path,
    new_root: &Path,
    disk: &dyn DiskSpaceProvider,
    mutex_name: &str,
    coordinator: &MigrationCoordinator,
) -> Result<MigrationJournal, String> {
    let _mutex = match NamedMutexGuard::try_acquire(mutex_name)? {
        Some(g) => g,
        None => {
            coordinator.set_models_active(false);
            coordinator.set_locked_by_other(true);
            return Err("LOCKED_BY_OTHER: Another migration worker holds the lock.".to_string());
        }
    };
    coordinator.set_locked_by_other(false);

    struct ModelsActiveGuard<'a>(&'a MigrationCoordinator);
    impl Drop for ModelsActiveGuard<'_> {
        fn drop(&mut self) {
            self.0.set_models_active(false);
        }
    }
    let _active_guard = ModelsActiveGuard(coordinator);

    cleanup_stale_migration_temps(new_root);

    let mut journal = load_journal(new_root).unwrap_or_default();
    let entries = discover_legacy_model_files(legacy_root, new_root);
    if entries.is_empty() {
        journal.models = MigrationItemStatus::NotNeeded;
        let _ = save_journal(new_root, &mut journal);
        coordinator.set_journal(journal.clone());
        return Ok(journal);
    }

    // Separate already-present valid destination files from files needing copy.
    let mut to_copy = Vec::new();
    let mut total_bytes_needed: u64 = 0;
    for entry in entries {
        if entry.dst.is_file() && !is_symlink_or_reparse_point(&entry.dst) {
            let dst_len = fs::metadata(&entry.dst).map(|m| m.len()).unwrap_or(0);
            if dst_len > 0 {
                let catalog_ok = match &entry.expected_sha256 {
                    Some(exp) => sha256_file(&entry.dst)
                        .map(|h| h.eq_ignore_ascii_case(exp))
                        .unwrap_or(false),
                    None => true,
                };
                if catalog_ok {
                    journal.model_statuses.insert(
                        entry.rel_key,
                        ModelFileStatus {
                            status: MigrationItemStatus::SkippedExisting,
                            bytes: dst_len,
                            hash_verified_against_catalog: entry.expected_sha256.is_some(),
                            copy_integrity_verified: false,
                        },
                    );
                    continue;
                }
            }
        }
        total_bytes_needed = total_bytes_needed.saturating_add(entry.bytes);
        to_copy.push(entry);
    }

    if to_copy.is_empty() {
        journal.models = MigrationItemStatus::Completed;
        let _ = save_journal(new_root, &mut journal);
        coordinator.set_journal(journal.clone());
        return Ok(journal);
    }

    // Disk-space preflight with 256 MB safety margin.
    let required = total_bytes_needed.saturating_add(LOW_DISK_SAFETY_MARGIN_BYTES);
    match disk.free_bytes(new_root) {
        Ok(free) if free < required => {
            journal.models = MigrationItemStatus::DeferredLowDisk;
            journal.push_warning(format!(
                "Insufficient disk space to copy legacy models (need ~{} MB free including safety margin).",
                required / (1024 * 1024)
            ));
            let _ = save_journal(new_root, &mut journal);
            coordinator.set_journal(journal.clone());
            return Ok(journal);
        }
        Err(err) => {
            journal.models = MigrationItemStatus::DeferredLowDisk;
            journal.push_warning(format!(
                "Could not verify free disk space for model migration: {}",
                err
            ));
            let _ = save_journal(new_root, &mut journal);
            coordinator.set_journal(journal.clone());
            return Ok(journal);
        }
        Ok(_) => {}
    }

    let active_ids: HashSet<String> = to_copy.iter().map(|e| e.model_id.clone()).collect();
    coordinator.set_active_model_ids(active_ids);
    coordinator.set_models_active(true);
    coordinator.set_model_progress(0, total_bytes_needed);
    journal.models = MigrationItemStatus::InProgress;
    let _ = save_journal(new_root, &mut journal);
    coordinator.set_journal(journal.clone());

    let cancel = coordinator.cancel_flag();
    let mut done_bytes: u64 = 0;
    let mut any_error = false;
    let mut cancelled = false;

    for entry in to_copy {
        if cancel.load(Ordering::SeqCst) {
            cancelled = true;
            break;
        }
        let tmp_path = entry.dst.with_file_name(format!(
            "{}.migrating",
            entry
                .dst
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("model.bin")
        ));
        let copy_res = copy_file_synced_verified(
            &entry.src,
            &tmp_path,
            entry.expected_sha256.as_deref(),
            Some(&cancel),
            |chunk| {
                done_bytes = done_bytes.saturating_add(chunk);
                coordinator.set_model_progress(done_bytes, total_bytes_needed);
            },
        );
        match copy_res {
            Ok(outcome) => {
                if let Err(err) = fs::rename(&tmp_path, &entry.dst) {
                    let _ = fs::remove_file(&tmp_path);
                    any_error = true;
                    journal.model_statuses.insert(
                        entry.rel_key.clone(),
                        ModelFileStatus {
                            status: MigrationItemStatus::Error,
                            bytes: entry.bytes,
                            hash_verified_against_catalog: false,
                            copy_integrity_verified: false,
                        },
                    );
                    journal.push_warning(format!(
                        "Failed to finalize migrated model '{}': {}",
                        entry.rel_key, err
                    ));
                } else {
                    journal.model_statuses.insert(
                        entry.rel_key,
                        ModelFileStatus {
                            status: if outcome.catalog_verified {
                                MigrationItemStatus::CopiedVerified
                            } else {
                                MigrationItemStatus::Copied
                            },
                            bytes: outcome.bytes,
                            hash_verified_against_catalog: outcome.catalog_verified,
                            copy_integrity_verified: true,
                        },
                    );
                }
            }
            Err(err) if err == "CANCELLED" => {
                cancelled = true;
                break;
            }
            Err(err) => {
                any_error = true;
                let st = if err.contains("SHA-256") || err.contains("hash") {
                    MigrationItemStatus::VerificationFailed
                } else {
                    MigrationItemStatus::Error
                };
                journal.model_statuses.insert(
                    entry.rel_key.clone(),
                    ModelFileStatus {
                        status: st,
                        bytes: entry.bytes,
                        hash_verified_against_catalog: false,
                        copy_integrity_verified: false,
                    },
                );
                journal.push_warning(format!(
                    "Failed migrating model '{}': {}",
                    entry.rel_key, err
                ));
            }
        }
        let _ = save_journal(new_root, &mut journal);
        coordinator.set_journal(journal.clone());
    }

    coordinator.set_models_active(false);
    journal.models = if cancelled {
        MigrationItemStatus::InProgress
    } else if any_error {
        MigrationItemStatus::PartialFailure
    } else {
        MigrationItemStatus::Completed
    };
    let _ = save_journal(new_root, &mut journal);
    coordinator.set_journal(journal.clone());
    Ok(journal)
}

/// Spawns Tier 2 background model migration with `SignalOnDrop` bounded shutdown wiring.
/// Reserves `models_active = true` BEFORE spawning so downloads/init cannot slip into
/// the startup gap between Tier 1 completion and Tier 2 thread acquisition.
pub fn spawn_tier2_worker<F>(
    legacy_root: PathBuf,
    new_root: PathBuf,
    coordinator: Arc<MigrationCoordinator>,
    on_update: F,
) where
    F: Fn(&MigrationRuntimeStatus) + Send + Sync + 'static,
{
    if !coordinator.is_models_active() {
        coordinator.reserve_models_active();
    }
    let (done_tx, done_rx) = mpsc::sync_channel::<()>(1);
    let coord_worker = Arc::clone(&coordinator);
    let on_update = Arc::new(on_update);
    let cb = Arc::clone(&on_update);

    let spawn_res = std::thread::Builder::new()
        .name("veilcopilot-migration-tier2".to_string())
        .spawn(move || {
            let _signal = SignalOnDrop::new(done_tx);
            let disk = SystemDiskSpaceProvider;
            let _ = run_tier2_model_migration(
                &legacy_root,
                &new_root,
                &disk,
                MIGRATION_MUTEX_NAME,
                &coord_worker,
            );
            coord_worker.set_models_active(false);
            cb(&coord_worker.snapshot());
        });

    match spawn_res {
        Ok(handle) => coordinator.register_tier2_worker(done_rx, handle),
        Err(err) => {
            coordinator.set_models_active(false);
            tracing::warn!(error = %err, "Failed to spawn Tier 2 model migration thread");
        }
    }
}
