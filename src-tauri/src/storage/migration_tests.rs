use super::conversations::CONVERSATIONS_FILE_NAME;
use super::credentials::{
    CREDENTIAL_SERVICE_PREFIX, CredentialError, CredentialStore, LEGACY_CREDENTIAL_SERVICE_PREFIX,
    SecretString,
};
use super::document_parser::{DocumentFileType, ExtractionStatus};
use super::migration::{
    DiskSpaceProvider, LOW_DISK_SAFETY_MARGIN_BYTES, MigrationCoordinator, MigrationItemStatus,
    cleanup_stale_migration_temps, discover_legacy_model_files, journal_path, load_journal,
    migrate_credentials_with_prefixes, run_tier1_migration, run_tier2_model_migration,
    save_journal, sha256_file, tier0_needs_migration, validate_single_segment_name,
};
use super::profile::{
    DOCUMENTS_DIR_NAME, DocumentRecord, DocumentSource, EXTRACTED_DIR_NAME, PROFILE_DIR_NAME,
    PROFILE_FILE_NAME, ProfileData,
};
use super::settings::{AppSettings, SETTINGS_FILE_NAME};
use crate::intelligence::ProviderId;
use crate::transcription::model_manager::{HINGLISH_SWIFT_FILENAME, HINGLISH_SWIFT_SHA256};
use crate::windows::single_instance::{NamedMutexGuard, SignalOnDrop};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempPair {
    base: PathBuf,
    legacy: PathBuf,
    new_root: PathBuf,
}

impl TempPair {
    fn new(label: &str) -> Self {
        let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!(
            "vc-mig-test-{}-{}-{}",
            label,
            std::process::id(),
            seq
        ));
        let _ = fs::remove_dir_all(&base);
        let legacy = base.join("com.aidesktop.copilot");
        let new_root = base.join("app.veilcopilot.desktop");
        fs::create_dir_all(&base).unwrap();
        Self {
            base,
            legacy,
            new_root,
        }
    }
}

impl Drop for TempPair {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn unique_mutex(label: &str) -> String {
    let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
    format!(
        "Local\\VeilCopilot.MigTest.{}.{}.{}",
        label,
        std::process::id(),
        seq
    )
}

#[derive(Default)]
struct MockCredStore {
    entries: Mutex<HashMap<String, String>>,
    fail_write_for: Mutex<Option<String>>,
    corrupt_readback_for: Mutex<Option<String>>,
    available: AtomicBool,
}

impl MockCredStore {
    fn new() -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
            fail_write_for: Mutex::new(None),
            corrupt_readback_for: Mutex::new(None),
            available: AtomicBool::new(true),
        }
    }

    fn seed(&self, target: &str, val: &str) {
        self.entries
            .lock()
            .unwrap()
            .insert(target.to_string(), val.to_string());
    }

    fn get_raw(&self, target: &str) -> Option<String> {
        self.entries.lock().unwrap().get(target).cloned()
    }
}

impl CredentialStore for MockCredStore {
    fn backend_name(&self) -> &'static str {
        "MockCredStore"
    }

    fn is_available(&self) -> bool {
        self.available.load(Ordering::SeqCst)
    }

    fn set_target(&self, target: &str, secret: &str) -> Result<(), CredentialError> {
        if let Some(ref fail) = *self.fail_write_for.lock().unwrap() {
            if target.ends_with(fail) {
                return Err(CredentialError::OsError {
                    code: Some(5),
                    message: "Simulated access denied".to_string(),
                });
            }
        }
        let stored = if let Some(ref bad) = *self.corrupt_readback_for.lock().unwrap() {
            if target.ends_with(bad) {
                "CORRUPTED_VALUE".to_string()
            } else {
                secret.to_string()
            }
        } else {
            secret.to_string()
        };
        self.entries
            .lock()
            .unwrap()
            .insert(target.to_string(), stored);
        Ok(())
    }

    fn get_target(&self, target: &str) -> Result<Option<SecretString>, CredentialError> {
        Ok(self
            .entries
            .lock()
            .unwrap()
            .get(target)
            .cloned()
            .map(SecretString::new))
    }

    fn delete_target(&self, target: &str) -> Result<bool, CredentialError> {
        Ok(self.entries.lock().unwrap().remove(target).is_some())
    }
}

struct MockDisk(u64);

impl DiskSpaceProvider for MockDisk {
    fn free_bytes(&self, _path: &Path) -> Result<u64, String> {
        Ok(self.0)
    }
}

fn seed_valid_profile(root: &Path, include_doc_file: bool) {
    let p_dir = root.join("storage").join(PROFILE_DIR_NAME);
    let d_dir = p_dir.join(DOCUMENTS_DIR_NAME);
    let e_dir = p_dir.join(EXTRACTED_DIR_NAME);
    fs::create_dir_all(&d_dir).unwrap();
    fs::create_dir_all(&e_dir).unwrap();

    if include_doc_file {
        fs::write(d_dir.join("resume-1.txt"), b"Alice Resume Content").unwrap();
    }
    fs::write(e_dir.join("resume-1.extracted.txt"), b"Alice Extracted").unwrap();

    let mut data = ProfileData::default();
    data.background.full_name = "Alice Example".to_string();
    data.resume = Some(DocumentRecord {
        id: "res-1".to_string(),
        original_file_name: "resume.txt".to_string(),
        stored_file_name: Some("resume-1.txt".to_string()),
        file_type: Some(DocumentFileType::Txt),
        file_size_bytes: 20,
        source: DocumentSource::Upload,
        extraction_status: ExtractionStatus::Succeeded,
        extraction_error: None,
        extracted_text_file: Some("resume-1.extracted.txt".to_string()),
        content_text_file: None,
        char_count: 15,
        uploaded_at_ms: 1,
        updated_at_ms: 1,
    });
    fs::write(
        p_dir.join(PROFILE_FILE_NAME),
        serde_json::to_vec_pretty(&data).unwrap(),
    )
    .unwrap();
}

#[test]
fn test_fresh_install_no_legacy_data() {
    let tmp = TempPair::new("fresh");
    let creds = MockCredStore::new();
    let (needs, has_legacy, journal) = tier0_needs_migration(&tmp.legacy, &tmp.new_root, &creds);
    assert!(!needs);
    assert!(!has_legacy);
    assert_eq!(journal.overall, MigrationItemStatus::NotNeeded);
}

#[test]
fn test_tier1_full_migration_and_idempotency() {
    let tmp = TempPair::new("tier1-full");
    let legacy_storage = tmp.legacy.join("storage");
    fs::create_dir_all(&legacy_storage).unwrap();

    let mut settings = AppSettings::default();
    settings.openai_model = "gpt-test-model".to_string();
    fs::write(
        legacy_storage.join(SETTINGS_FILE_NAME),
        serde_json::to_vec_pretty(&settings).unwrap(),
    )
    .unwrap();
    fs::write(
        legacy_storage.join(CONVERSATIONS_FILE_NAME),
        br#"{"version":1,"active_conversation_id":"c1","conversations":[{"id":"c1","title":"Test","created_at_ms":1,"updated_at_ms":1,"messages":[]}]}"#,
    )
    .unwrap();
    seed_valid_profile(&tmp.legacy, true);
    fs::write(
        legacy_storage.join("settings.json.corrupt.123.bak"),
        b"{bad",
    )
    .unwrap();

    let creds = MockCredStore::new();
    for p in ProviderId::ALL {
        creds.seed(
            &format!("{}/{}", LEGACY_CREDENTIAL_SERVICE_PREFIX, p),
            &format!("SECRET_KEY_FOR_{}_9999", p),
        );
    }

    let coord = MigrationCoordinator::new();
    let mtx = unique_mutex("tier1-full");
    let j1 = run_tier1_migration(&tmp.legacy, &tmp.new_root, &creds, &mtx, &coord).unwrap();
    assert_eq!(j1.settings, MigrationItemStatus::Copied);
    assert_eq!(j1.conversations, MigrationItemStatus::Copied);
    assert_eq!(j1.profile, MigrationItemStatus::Copied);
    assert_eq!(j1.credentials, MigrationItemStatus::Completed);
    assert_eq!(j1.backups_copied, 1);

    // Every single one of the 15 providers migrated AND legacy retained!
    for p in ProviderId::ALL {
        let old_k = format!("{}/{}", LEGACY_CREDENTIAL_SERVICE_PREFIX, p);
        let new_k = format!("{}/{}", CREDENTIAL_SERVICE_PREFIX, p);
        let expected = format!("SECRET_KEY_FOR_{}_9999", p);
        assert_eq!(creds.get_raw(&old_k).as_deref(), Some(expected.as_str()));
        assert_eq!(creds.get_raw(&new_k).as_deref(), Some(expected.as_str()));
    }

    // Security check: journal contains ZERO secret values or key lengths.
    let raw_journal = fs::read_to_string(journal_path(&tmp.new_root)).unwrap();
    assert!(!raw_journal.contains("SECRET_KEY_FOR_"));
    assert!(!raw_journal.contains("9999"));

    // Legacy source remains intact.
    assert!(legacy_storage.join(SETTINGS_FILE_NAME).is_file());
    assert!(
        legacy_storage
            .join(PROFILE_DIR_NAME)
            .join(DOCUMENTS_DIR_NAME)
            .join("resume-1.txt")
            .is_file()
    );

    // Idempotent second run recovers without overwriting.
    let j2 = run_tier1_migration(&tmp.legacy, &tmp.new_root, &creds, &mtx, &coord).unwrap();
    assert_eq!(j2.settings, MigrationItemStatus::CompletedRecovered);
    assert_eq!(j2.conversations, MigrationItemStatus::CompletedRecovered);
    assert_eq!(j2.profile, MigrationItemStatus::CompletedRecovered);
    assert_eq!(j2.credentials, MigrationItemStatus::Completed);
}

#[test]
fn test_corrupt_json_creates_recoverable_snapshot() {
    let tmp = TempPair::new("corrupt");
    let legacy_storage = tmp.legacy.join("storage");
    fs::create_dir_all(&legacy_storage).unwrap();
    fs::write(legacy_storage.join(SETTINGS_FILE_NAME), b"{ not valid json").unwrap();
    fs::write(
        legacy_storage.join(CONVERSATIONS_FILE_NAME),
        br#"{"version":1,"active_conversation_id":"c1","conversations":[{"id":"c1","title":"Test","created_at_ms":1,"updated_at_ms":1,"messages":[]}]}"#,
    )
    .unwrap();

    let creds = MockCredStore::new();
    let coord = MigrationCoordinator::new();
    let j = run_tier1_migration(
        &tmp.legacy,
        &tmp.new_root,
        &creds,
        &unique_mutex("corrupt"),
        &coord,
    )
    .unwrap();

    assert_eq!(j.settings, MigrationItemStatus::SourceCorrupt);
    assert_eq!(j.conversations, MigrationItemStatus::Copied);
    assert!(
        !tmp.new_root
            .join("storage")
            .join(SETTINGS_FILE_NAME)
            .exists()
    );
    let snap_dir = tmp
        .new_root
        .join("storage")
        .join("legacy-corrupt-snapshots");
    assert!(snap_dir.is_dir());
    let count = fs::read_dir(snap_dir).unwrap().count();
    assert_eq!(count, 1);
}

#[test]
fn test_missing_profile_document_blocks_broken_promotion() {
    let tmp = TempPair::new("missing-doc");
    seed_valid_profile(&tmp.legacy, false);

    let creds = MockCredStore::new();
    let coord = MigrationCoordinator::new();
    let j = run_tier1_migration(
        &tmp.legacy,
        &tmp.new_root,
        &creds,
        &unique_mutex("missing-doc"),
        &coord,
    )
    .unwrap();

    assert_eq!(j.profile, MigrationItemStatus::PartialSourceMissingDocs);
    assert!(!tmp.new_root.join("storage").join(PROFILE_DIR_NAME).exists());
}

#[test]
fn test_path_traversal_validation() {
    assert!(validate_single_segment_name("resume.pdf").is_ok());
    assert!(validate_single_segment_name("../escape.txt").is_err());
    assert!(validate_single_segment_name("sub/file.txt").is_err());
    assert!(validate_single_segment_name("sub\\file.txt").is_err());
    assert!(validate_single_segment_name(".hidden").is_err());
    assert!(validate_single_segment_name("C:evil.txt").is_err());
    assert!(validate_single_segment_name("").is_err());
}

#[test]
fn test_existing_destination_and_conflicting_profile_never_overwritten() {
    let tmp = TempPair::new("conflict");
    let legacy_storage = tmp.legacy.join("storage");
    let new_storage = tmp.new_root.join("storage");
    fs::create_dir_all(&legacy_storage).unwrap();
    fs::create_dir_all(&new_storage).unwrap();

    let mut old_s = AppSettings::default();
    old_s.openai_model = "legacy-model".to_string();
    fs::write(
        legacy_storage.join(SETTINGS_FILE_NAME),
        serde_json::to_vec_pretty(&old_s).unwrap(),
    )
    .unwrap();

    let mut new_s = AppSettings::default();
    new_s.openai_model = "veilcopilot-newer-model".to_string();
    fs::write(
        new_storage.join(SETTINGS_FILE_NAME),
        serde_json::to_vec_pretty(&new_s).unwrap(),
    )
    .unwrap();

    seed_valid_profile(&tmp.legacy, true);
    let new_prof = new_storage.join(PROFILE_DIR_NAME);
    fs::create_dir_all(&new_prof).unwrap();
    let mut new_pd = ProfileData::default();
    new_pd.background.full_name = "Newer User".to_string();
    fs::write(
        new_prof.join(PROFILE_FILE_NAME),
        serde_json::to_vec_pretty(&new_pd).unwrap(),
    )
    .unwrap();

    let creds = MockCredStore::new();
    let coord = MigrationCoordinator::new();
    let j = run_tier1_migration(
        &tmp.legacy,
        &tmp.new_root,
        &creds,
        &unique_mutex("conflict"),
        &coord,
    )
    .unwrap();

    assert_eq!(j.settings, MigrationItemStatus::ConflictSkipped);
    assert_eq!(j.profile, MigrationItemStatus::ConflictSkipped);

    let after_s: AppSettings =
        serde_json::from_slice(&fs::read(new_storage.join(SETTINGS_FILE_NAME)).unwrap()).unwrap();
    assert_eq!(after_s.openai_model, "veilcopilot-newer-model");
    let after_p: ProfileData =
        serde_json::from_slice(&fs::read(new_prof.join(PROFILE_FILE_NAME)).unwrap()).unwrap();
    assert_eq!(after_p.background.full_name, "Newer User");
}

#[test]
fn test_partial_conflict_profile_dir_without_json_preserved() {
    let tmp = TempPair::new("partial-conflict");
    seed_valid_profile(&tmp.legacy, true);
    let new_docs = tmp
        .new_root
        .join("storage")
        .join(PROFILE_DIR_NAME)
        .join(DOCUMENTS_DIR_NAME);
    fs::create_dir_all(&new_docs).unwrap();
    fs::write(new_docs.join("existing.txt"), b"keep me").unwrap();

    let creds = MockCredStore::new();
    let coord = MigrationCoordinator::new();
    let j = run_tier1_migration(
        &tmp.legacy,
        &tmp.new_root,
        &creds,
        &unique_mutex("partial-conflict"),
        &coord,
    )
    .unwrap();

    assert_eq!(j.profile, MigrationItemStatus::PartialConflict);
    assert_eq!(fs::read(new_docs.join("existing.txt")).unwrap(), b"keep me");
}

#[test]
fn test_interrupted_staging_cleanup_and_crash_between_promote_and_journal() {
    let tmp = TempPair::new("crash-recover");
    let legacy_storage = tmp.legacy.join("storage");
    let new_storage = tmp.new_root.join("storage");
    fs::create_dir_all(&legacy_storage).unwrap();
    fs::create_dir_all(&new_storage).unwrap();

    let settings_bytes = serde_json::to_vec_pretty(&AppSettings::default()).unwrap();
    fs::write(legacy_storage.join(SETTINGS_FILE_NAME), &settings_bytes).unwrap();
    // Simulate crash right AFTER settings.json promote BEFORE journal update!
    fs::write(new_storage.join(SETTINGS_FILE_NAME), &settings_bytes).unwrap();
    let stale_stage = new_storage.join(".profile-staging-999-1");
    fs::create_dir_all(&stale_stage).unwrap();
    fs::write(stale_stage.join("partial.bin"), b"junk").unwrap();

    let mut stale_journal = super::migration::MigrationJournal::default();
    stale_journal.storage = MigrationItemStatus::InProgress;
    save_journal(&tmp.new_root, &mut stale_journal).unwrap();

    let creds = MockCredStore::new();
    let coord = MigrationCoordinator::new();
    let j = run_tier1_migration(
        &tmp.legacy,
        &tmp.new_root,
        &creds,
        &unique_mutex("crash-recover"),
        &coord,
    )
    .unwrap();

    assert!(!stale_stage.exists());
    assert_eq!(j.settings, MigrationItemStatus::CompletedRecovered);
    assert_eq!(
        load_journal(&tmp.new_root).unwrap().settings,
        MigrationItemStatus::CompletedRecovered
    );
}

#[test]
fn test_credential_existing_preserved_and_readback_failure_rolled_back() {
    let creds = MockCredStore::new();
    let old_openai = format!("{}/openai", LEGACY_CREDENTIAL_SERVICE_PREFIX);
    let new_openai = format!("{}/openai", CREDENTIAL_SERVICE_PREFIX);
    let old_groq = format!("{}/groq", LEGACY_CREDENTIAL_SERVICE_PREFIX);
    let new_groq = format!("{}/groq", CREDENTIAL_SERVICE_PREFIX);
    let old_custom = format!("{}/custom", LEGACY_CREDENTIAL_SERVICE_PREFIX);
    let new_custom = format!("{}/custom", CREDENTIAL_SERVICE_PREFIX);

    creds.seed(&old_openai, "OLD_OPENAI");
    creds.seed(&new_openai, "NEW_OPENAI_KEEP");
    creds.seed(&old_groq, "OLD_GROQ");
    creds.seed(&old_custom, "OLD_CUSTOM");
    *creds.corrupt_readback_for.lock().unwrap() = Some("groq".to_string());

    let mut journal = super::migration::MigrationJournal::default();
    migrate_credentials_with_prefixes(
        &creds,
        LEGACY_CREDENTIAL_SERVICE_PREFIX,
        CREDENTIAL_SERVICE_PREFIX,
        &mut journal,
    );

    assert_eq!(
        journal.credential_statuses.get("openai").copied(),
        Some(MigrationItemStatus::SkippedExisting)
    );
    assert_eq!(
        creds.get_raw(&new_openai).as_deref(),
        Some("NEW_OPENAI_KEEP")
    );
    assert_eq!(
        journal.credential_statuses.get("groq").copied(),
        Some(MigrationItemStatus::VerificationFailed)
    );
    // Bad target rolled back; legacy untouched!
    assert_eq!(creds.get_raw(&new_groq), None);
    assert_eq!(creds.get_raw(&old_groq).as_deref(), Some("OLD_GROQ"));
    // 15th `custom` provider migrated & verified!
    assert_eq!(
        journal.credential_statuses.get("custom").copied(),
        Some(MigrationItemStatus::Copied)
    );
    assert_eq!(creds.get_raw(&new_custom).as_deref(), Some("OLD_CUSTOM"));
    assert_eq!(journal.credentials, MigrationItemStatus::PartialFailure);
}

#[test]
fn test_model_migration_skip_part_hash_mismatch_missing_hash_and_low_disk() {
    let tmp = TempPair::new("models");
    let legacy_models = tmp.legacy.join("models");
    fs::create_dir_all(&legacy_models).unwrap();

    // Base model (no pinned hash) + partial `.part` file + mismatched pinned hinglish file.
    fs::write(
        legacy_models.join("ggml-base.bin"),
        b"fake-whisper-base-bytes",
    )
    .unwrap();
    fs::write(legacy_models.join("ggml-small.bin.part"), b"partial").unwrap();
    fs::write(
        legacy_models.join(HINGLISH_SWIFT_FILENAME),
        b"wrong-hash-bytes",
    )
    .unwrap();

    let discovered = discover_legacy_model_files(&tmp.legacy, &tmp.new_root);
    assert_eq!(discovered.len(), 2); // `.part` skipped!
    assert!(discovered.iter().all(|e| !e.rel_key.ends_with(".part")));

    let coord = MigrationCoordinator::new();
    let mtx = unique_mutex("models");

    // 1. Low disk space defers cleanly without copying.
    let j_low = run_tier2_model_migration(
        &tmp.legacy,
        &tmp.new_root,
        &MockDisk(LOW_DISK_SAFETY_MARGIN_BYTES / 2),
        &mtx,
        &coord,
    )
    .unwrap();
    assert_eq!(j_low.models, MigrationItemStatus::DeferredLowDisk);
    assert!(!tmp.new_root.join("models").join("ggml-base.bin").exists());

    // 2. Enough space: base copies (catalog_verified=false!), hinglish fails SHA-256 mismatch!
    let j_ok = run_tier2_model_migration(
        &tmp.legacy,
        &tmp.new_root,
        &MockDisk(LOW_DISK_SAFETY_MARGIN_BYTES + 1024 * 1024),
        &mtx,
        &coord,
    )
    .unwrap();
    assert_eq!(j_ok.models, MigrationItemStatus::PartialFailure);

    let base_st = j_ok.model_statuses.get("ggml-base.bin").unwrap();
    assert_eq!(base_st.status, MigrationItemStatus::Copied);
    assert!(!base_st.hash_verified_against_catalog);
    assert!(base_st.copy_integrity_verified);
    assert_eq!(
        sha256_file(&legacy_models.join("ggml-base.bin")).unwrap(),
        sha256_file(&tmp.new_root.join("models").join("ggml-base.bin")).unwrap()
    );

    let hinglish_st = j_ok.model_statuses.get(HINGLISH_SWIFT_FILENAME).unwrap();
    assert_eq!(hinglish_st.status, MigrationItemStatus::VerificationFailed);
    assert!(
        !tmp.new_root
            .join("models")
            .join(HINGLISH_SWIFT_FILENAME)
            .exists()
    );
    // Ensure wrong-hash constant is actually pinned in catalog.
    assert!(!HINGLISH_SWIFT_SHA256.is_empty());
}

#[test]
fn test_tier2_cancellation_and_bounded_shutdown() {
    let tmp = TempPair::new("cancel");
    let legacy_models = tmp.legacy.join("models");
    fs::create_dir_all(&legacy_models).unwrap();
    fs::write(legacy_models.join("ggml-base.bin"), b"some-bytes").unwrap();

    let coord = Arc::new(MigrationCoordinator::new());
    coord.signal_cancel();
    let j = run_tier2_model_migration(
        &tmp.legacy,
        &tmp.new_root,
        &MockDisk(LOW_DISK_SAFETY_MARGIN_BYTES + 1024 * 1024),
        &unique_mutex("cancel"),
        &coord,
    )
    .unwrap();
    assert_eq!(j.models, MigrationItemStatus::InProgress);
    assert!(!tmp.new_root.join("models").join("ggml-base.bin").exists());

    // Bounded shutdown returns promptly when worker signals via SignalOnDrop (even on panic).
    let (tx, rx) = mpsc::sync_channel::<()>(1);
    let h = std::thread::spawn(move || {
        let _sig = SignalOnDrop::new(tx);
        panic!("simulated worker panic");
    });
    coord.register_tier2_worker(rx, h);
    let start = Instant::now();
    assert!(coord.wait_for_tier2_shutdown(Instant::now() + Duration::from_secs(2)));
    assert!(start.elapsed() < Duration::from_secs(1));
}

#[test]
fn test_migration_mutex_contention_returns_locked_by_other() {
    let tmp = TempPair::new("mtx-busy");
    let mtx = unique_mutex("mtx-busy");
    let guard = NamedMutexGuard::try_acquire(&mtx)
        .unwrap()
        .expect("should hold lock");

    let mtx_clone = mtx.clone();
    let legacy = tmp.legacy.clone();
    let new_root = tmp.new_root.clone();
    let res = std::thread::spawn(move || {
        let creds = MockCredStore::new();
        let coord = MigrationCoordinator::new();
        let r = run_tier1_migration(&legacy, &new_root, &creds, &mtx_clone, &coord);
        (r, coord.snapshot().locked_by_other)
    })
    .join()
    .unwrap();

    assert!(res.0.is_err());
    assert!(res.1);
    drop(guard);
}

#[test]
fn test_stale_temp_cleanup_preserves_live_files() {
    let tmp = TempPair::new("stale-clean");
    let models = tmp.new_root.join("models");
    fs::create_dir_all(&models).unwrap();
    fs::write(models.join("ggml-base.bin"), b"live").unwrap();
    fs::write(models.join("ggml-small.bin.migrating"), b"stale").unwrap();

    cleanup_stale_migration_temps(&tmp.new_root);
    assert!(models.join("ggml-base.bin").is_file());
    assert!(!models.join("ggml-small.bin.migrating").exists());
}

#[cfg(target_os = "windows")]
#[test]
fn test_reparse_point_or_symlink_detection_helper() {
    let tmp = TempPair::new("symlink");
    let real_file = tmp.base.join("real.txt");
    fs::write(&real_file, b"ok").unwrap();
    assert!(!super::migration::is_symlink_or_reparse_point(&real_file));
}

#[test]
fn test_prevented_exit_does_not_trigger_shutdown_coordinator() {
    // Mirrors `lib.rs` policy: only `RunEvent::Exit` invokes irreversible cleanup once.
    let focus_alive = AtomicBool::new(true);
    let tier2_cancel = AtomicBool::new(false);
    let cleanup_count = AtomicU64::new(0);
    let exit_started = AtomicBool::new(false);

    let on_event = |is_exit: bool| {
        if is_exit
            && exit_started
                .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
        {
            focus_alive.store(false, Ordering::SeqCst);
            tier2_cancel.store(true, Ordering::SeqCst);
            cleanup_count.fetch_add(1, Ordering::SeqCst);
        }
    };

    // Prevented ExitRequested 3x -> zero shutdown side effects.
    on_event(false);
    on_event(false);
    on_event(false);
    assert!(focus_alive.load(Ordering::SeqCst));
    assert!(!tier2_cancel.load(Ordering::SeqCst));
    assert_eq!(cleanup_count.load(Ordering::SeqCst), 0);

    // Accepted Exit + duplicate Exit -> runs exactly once.
    on_event(true);
    on_event(true);
    assert!(!focus_alive.load(Ordering::SeqCst));
    assert!(tier2_cancel.load(Ordering::SeqCst));
    assert_eq!(cleanup_count.load(Ordering::SeqCst), 1);
}

#[test]
fn test_high1_tier1_gate_stays_locked_on_locked_by_other() {
    let tmp = TempPair::new("high1-lock");
    let mtx = unique_mutex("high1-lock");
    // Hold the Win32 mutex on the current thread; a DIFFERENT thread must observe
    // WAIT_TIMEOUT (Win32 mutexes are recursive on the same owning thread).
    let guard = NamedMutexGuard::try_acquire(&mtx)
        .unwrap()
        .expect("should hold lock");

    let mtx_t = mtx.clone();
    let legacy_t = tmp.legacy.clone();
    let new_t = tmp.new_root.clone();
    let (res_err, unlocked, ready, locked) = std::thread::spawn(move || {
        let creds = MockCredStore::new();
        let coord = MigrationCoordinator::new();
        coord.set_tier1_state(true, false);

        let res = run_tier1_migration(&legacy_t, &new_t, &creds, &mtx_t, &coord);
        let unlocked = super::migration::apply_tier1_result_to_gate(&coord, &res);
        (
            res.is_err(),
            unlocked,
            coord.is_tier1_ready(),
            coord.snapshot().locked_by_other,
        )
    })
    .join()
    .unwrap();

    assert!(res_err, "second thread must fail with LOCKED_BY_OTHER");
    assert!(!unlocked, "failed/locked Tier 1 must never unlock gate");
    assert!(!ready);
    assert!(locked);

    drop(guard);
}

#[test]
fn test_storage_state_stores_enforces_tier1_migration_gate() {
    let tmp = TempPair::new("stores-gate");
    let storage_dir = tmp.new_root.join("storage");
    let creds = Arc::new(MockCredStore::new());
    let state = super::manager::StorageState::with_dir_and_credentials(storage_dir, creds);

    state.migration().set_tier1_state(true, false);
    let err = state
        .stores()
        .err()
        .expect("stores() must fail while Tier 1 active");
    assert!(err.contains("MIGRATION_IN_PROGRESS"));
    assert!(state.ensure_tier1_ready().is_err());

    state.migration().set_tier1_state(false, true);
    assert!(state.ensure_tier1_ready().is_ok());
    assert!(state.stores().is_ok());
}

#[test]
fn test_high3_concurrent_try_begin_retry_allows_only_one_and_releases_on_panic() {
    let coord = Arc::new(MigrationCoordinator::new());
    let barrier = Arc::new(std::sync::Barrier::new(6));
    let winners = Arc::new(AtomicU64::new(0));
    let losers = Arc::new(AtomicU64::new(0));

    let mut handles = Vec::new();
    for _ in 0..6 {
        let c = Arc::clone(&coord);
        let b = Arc::clone(&barrier);
        let w = Arc::clone(&winners);
        let l = Arc::clone(&losers);
        handles.push(std::thread::spawn(move || {
            b.wait();
            if let Some(_g) = c.try_begin_retry() {
                w.fetch_add(1, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(60));
            } else {
                l.fetch_add(1, Ordering::SeqCst);
            }
        }));
    }
    for h in handles {
        h.join().unwrap();
    }
    assert_eq!(winners.load(Ordering::SeqCst), 1);
    assert_eq!(losers.load(Ordering::SeqCst), 5);

    // Guard must also release cleanly on panic unwind.
    let coord_p = Arc::clone(&coord);
    let _ = std::thread::spawn(move || {
        let _g = coord_p.try_begin_retry().expect("should acquire retry");
        panic!("simulated retry panic");
    })
    .join();
    assert!(coord.try_begin_retry().is_some());
}

#[test]
fn test_credential_write_failure_isolates_provider() {
    let creds = MockCredStore::new();
    for p in ProviderId::ALL {
        creds.seed(
            &format!("{}/{}", LEGACY_CREDENTIAL_SERVICE_PREFIX, p),
            &format!("KEY_{}", p),
        );
    }
    *creds.fail_write_for.lock().unwrap() = Some("anthropic".to_string());

    let mut journal = super::migration::MigrationJournal::default();
    migrate_credentials_with_prefixes(
        &creds,
        LEGACY_CREDENTIAL_SERVICE_PREFIX,
        CREDENTIAL_SERVICE_PREFIX,
        &mut journal,
    );

    assert_eq!(journal.credentials, MigrationItemStatus::PartialFailure);
    assert_eq!(
        journal.credential_statuses.get("anthropic").copied(),
        Some(MigrationItemStatus::Error)
    );
    assert_eq!(
        creds.get_raw(&format!("{}/anthropic", CREDENTIAL_SERVICE_PREFIX)),
        None
    );
    assert_eq!(
        creds
            .get_raw(&format!("{}/anthropic", LEGACY_CREDENTIAL_SERVICE_PREFIX))
            .as_deref(),
        Some("KEY_anthropic")
    );
    for p in ProviderId::ALL {
        if p == ProviderId::Anthropic {
            continue;
        }
        assert_eq!(
            journal.credential_statuses.get(&p.to_string()).copied(),
            Some(MigrationItemStatus::Copied)
        );
    }
}

#[test]
fn test_sherpa_four_file_streaming_model_migration_and_stale_cleanup() {
    use crate::transcription::streaming_models::{
        DEFAULT_STREAMING_MODEL_ID, StreamingModelManager,
    };

    let tmp = TempPair::new("sherpa-4");
    let spec = StreamingModelManager::spec(DEFAULT_STREAMING_MODEL_ID).unwrap();
    let legacy_dir = tmp.legacy.join("models").join("streaming").join(&spec.id);
    let new_dir = tmp.new_root.join("models").join("streaming").join(&spec.id);
    fs::create_dir_all(&legacy_dir).unwrap();
    fs::create_dir_all(&new_dir).unwrap();
    fs::write(new_dir.join("old.onnx.migrating"), b"stale").unwrap();

    // Seed all 4 files (3 .onnx files with mismatched bytes -> VerificationFailed, tokens.txt -> Copied unpinned).
    for f in &spec.files {
        fs::write(legacy_dir.join(&f.filename), b"test-stream-bytes").unwrap();
    }

    let discovered = discover_legacy_model_files(&tmp.legacy, &tmp.new_root);
    let streaming_entries: Vec<_> = discovered
        .iter()
        .filter(|e| e.model_id == spec.id)
        .collect();
    assert_eq!(
        streaming_entries.len(),
        4,
        "must discover all 4 Sherpa-ONNX model files"
    );

    let coord = MigrationCoordinator::new();
    let j = run_tier2_model_migration(
        &tmp.legacy,
        &tmp.new_root,
        &MockDisk(LOW_DISK_SAFETY_MARGIN_BYTES + 1024 * 1024),
        &unique_mutex("sherpa-4"),
        &coord,
    )
    .unwrap();

    assert!(!new_dir.join("old.onnx.migrating").exists());
    for f in &spec.files {
        let key = format!("streaming/{}/{}", spec.id, f.filename);
        let st = j
            .model_statuses
            .get(&key)
            .expect("status recorded for each Sherpa file");
        if f.sha256.trim().is_empty() {
            // tokens.txt: no pinned hash -> copied with copy_integrity_verified = true
            assert_eq!(st.status, MigrationItemStatus::Copied);
            assert!(!st.hash_verified_against_catalog);
            assert!(st.copy_integrity_verified);
        } else {
            // .onnx with pinned hash -> dummy bytes must be rejected by SHA-256 check!
            assert_eq!(st.status, MigrationItemStatus::VerificationFailed);
            assert!(!st.hash_verified_against_catalog);
        }
    }
}

#[test]
fn test_medium5_profile_empty_shell_and_deferred_low_disk_preserved() {
    let tmp = TempPair::new("state-b");
    let new_profile = tmp.new_root.join("storage").join(PROFILE_DIR_NAME);
    fs::create_dir_all(new_profile.join(DOCUMENTS_DIR_NAME)).unwrap();

    // Missing doc in legacy MUST fail staging and leave empty destination shell untouched!
    seed_valid_profile(&tmp.legacy, false);
    let creds = MockCredStore::new();
    let coord = MigrationCoordinator::new();
    let mtx = unique_mutex("state-b");
    let j_fail = run_tier1_migration(&tmp.legacy, &tmp.new_root, &creds, &mtx, &coord).unwrap();
    assert_eq!(
        j_fail.profile,
        MigrationItemStatus::PartialSourceMissingDocs
    );
    assert!(
        new_profile.is_dir(),
        "empty shell must not be removed before staging succeeds"
    );

    // Seed DeferredLowDisk and verify Tier 1 retry preserves it (MEDIUM-6).
    let mut j_def = load_journal(&tmp.new_root).unwrap();
    j_def.models = MigrationItemStatus::DeferredLowDisk;
    save_journal(&tmp.new_root, &mut j_def).unwrap();
    fs::create_dir_all(tmp.legacy.join("models")).unwrap();
    fs::write(tmp.legacy.join("models").join("ggml-base.bin"), b"bytes").unwrap();

    // Now supply missing resume file -> State B replaces empty shell atomically!
    fs::write(
        tmp.legacy
            .join("storage")
            .join(PROFILE_DIR_NAME)
            .join(DOCUMENTS_DIR_NAME)
            .join("resume-1.txt"),
        b"Alice Resume Content",
    )
    .unwrap();
    let j_ok = run_tier1_migration(&tmp.legacy, &tmp.new_root, &creds, &mtx, &coord).unwrap();
    assert_eq!(j_ok.profile, MigrationItemStatus::Copied);
    assert!(new_profile.join(PROFILE_FILE_NAME).is_file());
    assert!(
        new_profile
            .join(DOCUMENTS_DIR_NAME)
            .join("resume-1.txt")
            .is_file()
    );
    assert_eq!(
        j_ok.models,
        MigrationItemStatus::DeferredLowDisk,
        "MEDIUM-6: Tier 1 retry must preserve DeferredLowDisk until Tier 2 preflight"
    );
}

#[cfg(target_os = "windows")]
#[test]
fn test_windows_junction_reparse_point_rejected() {
    let tmp = TempPair::new("junction");
    let real_target = tmp.base.join("real-target");
    fs::create_dir_all(&real_target).unwrap();
    let junction_path = tmp.base.join("junction-link");

    let status = std::process::Command::new("cmd")
        .args([
            "/C",
            "mklink",
            "/J",
            &junction_path.display().to_string(),
            &real_target.display().to_string(),
        ])
        .status();

    if matches!(status, Ok(s) if s.success()) {
        assert!(
            super::migration::is_symlink_or_reparse_point(&junction_path),
            "NTFS junction must be detected as reparse point"
        );
        // Clean junction without deleting target contents.
        let _ = fs::remove_dir(&junction_path);
        assert!(real_target.is_dir());
    }
}

#[test]
fn test_high2_whisper_guard_blocks_while_migrating_or_reserved() {
    let tmp = TempPair::new("whisper-guard");
    let storage = super::manager::StorageState::with_dir_and_credentials(
        tmp.new_root.join("storage"),
        Arc::new(MockCredStore::new()),
    );

    // Reserved (`models_active = true`, `active_model_ids` empty) -> fail closed!
    storage.migration().reserve_models_active();
    assert!(
        crate::commands::transcription::check_whisper_model_not_migrating(&storage, "base")
            .is_err()
    );

    // Specific model active -> blocks that model only.
    let mut set = std::collections::HashSet::new();
    set.insert("hinglish-swift-q5_1".to_string());
    storage.migration().set_active_model_ids(set);
    assert!(
        crate::commands::transcription::check_whisper_model_not_migrating(
            &storage,
            "hinglish-swift-q5_1"
        )
        .is_err()
    );
    assert!(
        crate::commands::transcription::check_whisper_model_not_migrating(&storage, "base").is_ok()
    );

    // Inactive -> allowed.
    storage.migration().set_models_active(false);
    assert!(
        crate::commands::transcription::check_whisper_model_not_migrating(
            &storage,
            "hinglish-swift-q5_1"
        )
        .is_ok()
    );
}

#[test]
fn test_l1_retry_reserves_models_active_before_unlocking_tier1() {
    let tmp = TempPair::new("l1-retry-order");
    let storage = super::manager::StorageState::with_dir_and_credentials(
        tmp.new_root.join("storage"),
        Arc::new(MockCredStore::new()),
    );
    let coord = storage.migration();

    // 1. Failure (e.g., LOCKED_BY_OTHER): gate stays locked, models not reserved, init skipped.
    coord.set_tier1_state(true, false);
    let init_called_on_err = AtomicBool::new(false);
    let err_res: Result<super::migration::MigrationJournal, String> =
        Err("LOCKED_BY_OTHER".to_string());
    let (unlocked_err, pending_err) =
        super::migration::complete_tier1_retry_transition(&coord, &err_res, || {
            init_called_on_err.store(true, Ordering::SeqCst);
        });
    assert!(!unlocked_err);
    assert!(!pending_err);
    assert!(!init_called_on_err.load(Ordering::SeqCst));
    assert!(!coord.is_tier1_ready());
    assert!(!coord.is_models_active());

    // 2. Success with pending models: `models_active` MUST be reserved BEFORE `init_stores`
    //    and BEFORE `tier1_ready` unlocks, blocking competing model operations.
    let mut j_pending = super::migration::MigrationJournal::default();
    j_pending.models = MigrationItemStatus::DeferredLowDisk;
    let observed_during_init = AtomicBool::new(false);
    let tier1_still_locked = AtomicBool::new(false);
    let competing_blocked = AtomicBool::new(false);
    let (unlocked_ok, pending_ok) =
        super::migration::complete_tier1_retry_transition(&coord, &Ok(j_pending), || {
            observed_during_init.store(coord.is_models_active(), Ordering::SeqCst);
            tier1_still_locked.store(!coord.is_tier1_ready(), Ordering::SeqCst);
            competing_blocked.store(
                crate::commands::transcription::check_whisper_model_not_migrating(&storage, "base")
                    .is_err(),
                Ordering::SeqCst,
            );
        });
    assert!(unlocked_ok);
    assert!(pending_ok);
    assert!(observed_during_init.load(Ordering::SeqCst));
    assert!(tier1_still_locked.load(Ordering::SeqCst));
    assert!(competing_blocked.load(Ordering::SeqCst));
    assert!(coord.is_tier1_ready());
    assert!(coord.is_models_active());

    // 3. Success with terminal models: unlocks cleanly without reserving Tier 2.
    coord.set_models_active(false);
    coord.set_tier1_state(true, false);
    let mut j_done = super::migration::MigrationJournal::default();
    j_done.models = MigrationItemStatus::Completed;
    let (unlocked_done, pending_done) =
        super::migration::complete_tier1_retry_transition(&coord, &Ok(j_done), || {});
    assert!(unlocked_done);
    assert!(!pending_done);
    assert!(coord.is_tier1_ready());
    assert!(!coord.is_models_active());
}
