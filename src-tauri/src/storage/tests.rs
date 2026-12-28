use super::conversations::{ConversationStore, StoredMessage};
use super::credentials::{
    CredentialError, CredentialStore, SecretString, credential_target_name, validate_api_key,
};
use super::manager::StorageState;
use super::settings::{AppSettings, SettingsStore};
use crate::intelligence::ProviderId;
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

static TEST_DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(label: &str) -> Self {
        let id = TEST_DIR_COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "ai-desktop-copilot-storage-test-{}-{}-{}",
            label,
            std::process::id(),
            id
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> PathBuf {
        self.0.clone()
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct MockCredentialStore {
    available: bool,
    entries: Mutex<HashMap<String, String>>,
}

impl MockCredentialStore {
    fn new(available: bool) -> Self {
        Self {
            available,
            entries: Mutex::new(HashMap::new()),
        }
    }
}

impl CredentialStore for MockCredentialStore {
    fn backend_name(&self) -> &'static str {
        "Mock Credential Store"
    }

    fn is_available(&self) -> bool {
        self.available
    }

    fn set_target(&self, target: &str, secret: &str) -> Result<(), CredentialError> {
        if !self.available {
            return Err(CredentialError::Unavailable("mock unavailable".to_string()));
        }
        self.entries
            .lock()
            .unwrap()
            .insert(target.to_string(), secret.to_string());
        Ok(())
    }

    fn get_target(&self, target: &str) -> Result<Option<SecretString>, CredentialError> {
        if !self.available {
            return Err(CredentialError::Unavailable("mock unavailable".to_string()));
        }
        Ok(self
            .entries
            .lock()
            .unwrap()
            .get(target)
            .cloned()
            .map(SecretString::new))
    }

    fn delete_target(&self, target: &str) -> Result<bool, CredentialError> {
        if !self.available {
            return Err(CredentialError::Unavailable("mock unavailable".to_string()));
        }
        Ok(self.entries.lock().unwrap().remove(target).is_some())
    }
}

fn msg(id: &str, sender: &str, text: &str, ts: &str) -> StoredMessage {
    StoredMessage {
        id: id.to_string(),
        sender: sender.to_string(),
        text: text.to_string(),
        timestamp: ts.to_string(),
        created_at_ms: 1700000000000,
        model: Some("auto".to_string()),
        routed_via: None,
        interrupted: false,
    }
}

#[test]
fn test_settings_persistence_and_no_secret_fields() {
    let dir = TempDirGuard::new("settings");
    let store = SettingsStore::new(dir.path());

    // Missing file yields defaults cleanly.
    let initial = store.load().unwrap();
    assert!(!initial.recovered_from_corruption);
    assert_eq!(initial.settings.provider, ProviderId::FreeLlmApi);
    assert_eq!(initial.settings.theme, "dark");
    assert_eq!(initial.settings.live_transparency, 50);

    let mut updated = AppSettings::default();
    updated.freellmapi_base_url = "  https://gw.example/v1  ".to_string();
    updated.freellmapi_model = "gemini-2.5-flash".to_string();
    updated.theme = "light".to_string();
    updated.density = "compact".to_string();
    updated.live_transparency = 75;
    updated.language = "Hindi".to_string();
    updated.whisper_model = "small".to_string();
    updated.selected_mic = Some("Headset Mic".to_string());
    updated.selected_system_device = Some("Speakers".to_string());

    let saved = store.save(updated).unwrap();
    assert_eq!(saved.freellmapi_base_url, "https://gw.example/v1");
    assert_eq!(saved.live_transparency, 75);

    // Reopen from disk to prove persistence.
    let reopened = SettingsStore::new(dir.path()).load().unwrap();
    assert!(!reopened.recovered_from_corruption);
    assert_eq!(reopened.settings, saved);

    // Ensure settings.json never contains any api_key field.
    let raw = fs::read_to_string(store.path()).unwrap();
    assert!(!raw.contains("api_key"));
    assert!(!raw.contains("freellmapiKey"));
}

#[test]
fn test_live_transparency_clamping_invalid_values_and_targeted_update() {
    let dir = TempDirGuard::new("settings-transparency");
    let store = SettingsStore::new(dir.path());

    // Values > 100 clamp to 100.
    fs::write(
        store.path(),
        r#"{"live_transparency": 250,"theme":"light"}"#,
    )
    .unwrap();
    let over = store.load().unwrap();
    assert!(!over.recovered_from_corruption);
    assert_eq!(over.settings.live_transparency, 100);
    assert_eq!(over.settings.theme, "light");

    // Negative values clamp to 0.
    fs::write(store.path(), r#"{"live_transparency": -25}"#).unwrap();
    let under = store.load().unwrap();
    assert!(!under.recovered_from_corruption);
    assert_eq!(under.settings.live_transparency, 0);

    // Floats round and clamp safely.
    fs::write(store.path(), r#"{"live_transparency": 62.6}"#).unwrap();
    let floated = store.load().unwrap();
    assert_eq!(floated.settings.live_transparency, 63);

    // Wrong JSON type falls back to default (50) without corrupting the file.
    fs::write(
        store.path(),
        r#"{"live_transparency": "not-a-number","theme":"light"}"#,
    )
    .unwrap();
    let invalid = store.load().unwrap();
    assert!(!invalid.recovered_from_corruption);
    assert_eq!(invalid.settings.live_transparency, 50);
    assert_eq!(invalid.settings.theme, "light");

    // Targeted update persists 0 and 100 without overwriting unrelated fields.
    let updated_min = store.update_live_transparency(0).unwrap();
    assert_eq!(updated_min.live_transparency, 0);
    assert_eq!(updated_min.theme, "light");

    let updated_max = store.update_live_transparency(180).unwrap();
    assert_eq!(updated_max.live_transparency, 100);
    assert_eq!(updated_max.theme, "light");

    let reopened = SettingsStore::new(dir.path()).load().unwrap();
    assert_eq!(reopened.settings.live_transparency, 100);
    assert_eq!(reopened.settings.theme, "light");
}

#[test]
fn test_corrupted_settings_recovers_and_creates_backup() {
    let dir = TempDirGuard::new("settings-corrupt");
    let store = SettingsStore::new(dir.path());
    fs::write(store.path(), "{not valid json").unwrap();

    let recovered = store.load().unwrap();
    assert!(recovered.recovered_from_corruption);
    assert!(recovered.warning.is_some());
    assert_eq!(recovered.settings, AppSettings::default());

    let files: Vec<String> = fs::read_dir(dir.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    assert!(
        files
            .iter()
            .any(|n| n.contains(".corrupt.") && n.ends_with(".bak"))
    );
    assert!(store.path().exists());
}

#[test]
fn test_conversation_persistence_ordering_rename_delete_and_active() {
    let dir = TempDirGuard::new("conversations");
    let store = ConversationStore::new(dir.path());

    let snap = store.load().unwrap();
    assert_eq!(snap.conversations.len(), 1);
    let first_id = snap.active_conversation_id.clone();

    let conv2 = store
        .create_conversation(Some("Project Sync".to_string()))
        .unwrap();
    let messages = vec![
        msg("m1", "user", "First question", "10:00"),
        msg("m2", "assistant", "First answer", "10:01"),
        msg("m3", "user", "Follow-up", "10:02"),
    ];
    store
        .save_conversation_messages(&conv2.id, None, messages.clone())
        .unwrap();

    let renamed = store
        .rename_conversation(&conv2.id, "  Renamed Sync  ".to_string())
        .unwrap();
    assert_eq!(renamed.title, "Renamed Sync");

    store.set_active_conversation(&conv2.id).unwrap();

    // Reload from a fresh store instance to simulate app restart.
    let reloaded = ConversationStore::new(dir.path()).load().unwrap();
    assert_eq!(reloaded.active_conversation_id, conv2.id);
    assert_eq!(reloaded.conversations.len(), 2);

    let restored = reloaded
        .conversations
        .iter()
        .find(|c| c.id == conv2.id)
        .unwrap();
    assert_eq!(restored.title, "Renamed Sync");
    assert_eq!(restored.messages.len(), 3);
    assert_eq!(restored.messages[0].text, "First question");
    assert_eq!(restored.messages[1].sender, "assistant");
    assert_eq!(restored.messages[2].text, "Follow-up");

    // Delete active conversation falls back to remaining conversation.
    let after_del = store.delete_conversation(&conv2.id).unwrap();
    assert_eq!(after_del.conversations.len(), 1);
    assert_eq!(after_del.active_conversation_id, first_id);

    // Deleting the last conversation creates a fresh fallback conversation.
    let after_last = store.delete_conversation(&first_id).unwrap();
    assert_eq!(after_last.conversations.len(), 1);
    assert_ne!(after_last.active_conversation_id, first_id);
}

#[test]
fn test_corrupted_conversations_recovery_and_interrupted_message() {
    let dir = TempDirGuard::new("conv-corrupt");
    let store = ConversationStore::new(dir.path());
    fs::write(store.path(), "truncated [json").unwrap();

    let recovered = store.load().unwrap();
    assert!(recovered.recovered_from_corruption);
    assert!(recovered.warning.is_some());
    assert_eq!(recovered.conversations.len(), 1);

    // Verify interrupted partial messages persist cleanly without corrupting the store.
    let id = recovered.active_conversation_id;
    let mut partial = msg("p1", "assistant", "Partial response", "10:05");
    partial.interrupted = true;
    store
        .save_conversation_messages(
            &id,
            Some("Interrupted".to_string()),
            vec![msg("u1", "user", "Explain DPAPI", "10:04"), partial],
        )
        .unwrap();

    let after = store.load().unwrap();
    assert!(!after.recovered_from_corruption);
    assert_eq!(after.conversations[0].messages.len(), 2);
    assert!(after.conversations[0].messages[1].interrupted);
}

#[test]
fn test_credential_store_lifecycle_redaction_and_unavailable() {
    let creds = Arc::new(MockCredentialStore::new(true));
    let dir = TempDirGuard::new("creds");
    let state = StorageState::with_dir_and_credentials(dir.path(), creds.clone());

    assert!(!state.credentials().status(ProviderId::FreeLlmApi).has_key);

    // Set key, verify status reports availability without exposing secret.
    state
        .credentials()
        .set_api_key(ProviderId::FreeLlmApi, "freellmapi-super-secret-xyz")
        .unwrap();
    let status = state.credentials().status(ProviderId::FreeLlmApi);
    assert!(status.available);
    assert!(status.has_key);
    let status_json = serde_json::to_string(&status).unwrap();
    assert!(!status_json.contains("freellmapi-super-secret-xyz"));

    // SecretString Debug output must never leak plaintext.
    let fetched = state
        .credentials()
        .get_api_key(ProviderId::FreeLlmApi)
        .unwrap()
        .unwrap();
    let debug = format!("{:?}", fetched);
    assert_eq!(debug, "[REDACTED]");
    assert_eq!(fetched.expose(), "freellmapi-super-secret-xyz");

    // Update overwrites cleanly.
    state
        .credentials()
        .set_api_key(ProviderId::FreeLlmApi, "freellmapi-rotated-999")
        .unwrap();
    assert_eq!(
        state
            .credentials()
            .get_api_key(ProviderId::FreeLlmApi)
            .unwrap()
            .unwrap()
            .expose(),
        "freellmapi-rotated-999"
    );

    // Delete removes cleanly.
    assert!(
        state
            .credentials()
            .delete_api_key(ProviderId::FreeLlmApi)
            .unwrap()
    );
    assert!(
        !state
            .credentials()
            .has_api_key(ProviderId::FreeLlmApi)
            .unwrap()
    );
    assert!(
        !state
            .credentials()
            .delete_api_key(ProviderId::FreeLlmApi)
            .unwrap()
    );

    // Invalid keys rejected.
    assert!(validate_api_key("   ").is_err());
    assert!(validate_api_key("bad\nkey").is_err());
    assert!(validate_api_key(&"x".repeat(3000)).is_err());
    assert_eq!(
        credential_target_name(ProviderId::FreeLlmApi),
        "app.veilcopilot.desktop/provider/freellmapi"
    );

    // Unavailable credential store fails explicitly without plaintext fallback.
    let unavailable = MockCredentialStore::new(false);
    let status_unavail = unavailable.status(ProviderId::FreeLlmApi);
    assert!(!status_unavail.available);
    assert!(!status_unavail.has_key);
    assert!(matches!(
        unavailable.set_api_key(ProviderId::FreeLlmApi, "valid-key"),
        Err(CredentialError::Unavailable(_))
    ));
}

#[cfg(target_os = "windows")]
#[test]
#[ignore = "Writes/deletes a temporary entry in the live Windows Credential Manager"]
fn test_live_windows_credential_manager_roundtrip() {
    use super::credentials::WindowsCredentialStore;

    let store = WindowsCredentialStore::new();
    let target = format!(
        "com.aidesktop.copilot/test-roundtrip-{}",
        std::process::id()
    );
    let _ = store.delete_target(&target);

    store
        .set_target(&target, "test-secret-roundtrip-value")
        .unwrap();
    let read = store.get_target(&target).unwrap().unwrap();
    assert_eq!(read.expose(), "test-secret-roundtrip-value");
    drop(read);

    assert!(store.delete_target(&target).unwrap());
    assert!(store.get_target(&target).unwrap().is_none());
}
