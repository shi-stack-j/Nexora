use super::conversations::ConversationStore;
use super::credentials::{CredentialStore, WindowsCredentialStore};
use super::migration::{MIGRATION_IN_PROGRESS_ERR, MigrationCoordinator};
use super::profile::ProfileStore;
use super::settings::SettingsStore;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tauri::Manager;

pub fn default_storage_dir(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let base = app
        .path()
        .app_local_data_dir()
        .map_err(|e| format!("Failed to resolve application data directory: {}", e))?;
    Ok(base.join("storage"))
}

pub struct StorageStores {
    pub settings: SettingsStore,
    pub conversations: ConversationStore,
    pub profile: ProfileStore,
}

pub struct StorageState {
    stores: Mutex<Option<Arc<StorageStores>>>,
    credentials: Arc<dyn CredentialStore>,
    migration: Arc<MigrationCoordinator>,
}

impl Default for StorageState {
    fn default() -> Self {
        Self::new()
    }
}

impl StorageState {
    pub fn new() -> Self {
        Self {
            stores: Mutex::new(None),
            credentials: Arc::new(WindowsCredentialStore::new()),
            migration: Arc::new(MigrationCoordinator::new()),
        }
    }

    #[cfg(test)]
    pub fn with_dir_and_credentials(
        storage_dir: PathBuf,
        credentials: Arc<dyn CredentialStore>,
    ) -> Self {
        let stores = Arc::new(StorageStores {
            settings: SettingsStore::new(storage_dir.clone()),
            conversations: ConversationStore::new(storage_dir.clone()),
            profile: ProfileStore::new(storage_dir),
        });
        Self {
            stores: Mutex::new(Some(stores)),
            credentials,
            migration: Arc::new(MigrationCoordinator::new()),
        }
    }

    pub fn migration(&self) -> Arc<MigrationCoordinator> {
        Arc::clone(&self.migration)
    }

    pub fn ensure_tier1_ready(&self) -> Result<(), String> {
        if !self.migration.is_tier1_ready() {
            return Err(MIGRATION_IN_PROGRESS_ERR.to_string());
        }
        Ok(())
    }

    pub fn ensure_initialized(&self, storage_dir: PathBuf) -> Result<(), String> {
        let mut guard = self
            .stores
            .lock()
            .map_err(|_| "Storage state lock poisoned.".to_string())?;
        if guard.is_none() {
            std::fs::create_dir_all(&storage_dir).map_err(|e| {
                format!(
                    "Failed to create storage directory '{}': {}",
                    storage_dir.display(),
                    e
                )
            })?;
            *guard = Some(Arc::new(StorageStores {
                settings: SettingsStore::new(storage_dir.clone()),
                conversations: ConversationStore::new(storage_dir.clone()),
                profile: ProfileStore::new(storage_dir),
            }));
        }
        Ok(())
    }

    pub fn stores(&self) -> Result<Arc<StorageStores>, String> {
        self.ensure_tier1_ready()?;
        let guard = self
            .stores
            .lock()
            .map_err(|_| "Storage state lock poisoned.".to_string())?;
        guard
            .as_ref()
            .cloned()
            .ok_or_else(|| "Persistent storage is not initialized yet.".to_string())
    }

    pub fn credentials(&self) -> Arc<dyn CredentialStore> {
        Arc::clone(&self.credentials)
    }
}
