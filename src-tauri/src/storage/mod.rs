pub mod conversations;
pub mod credentials;
pub mod document_parser;
pub mod files;
pub mod manager;
pub mod migration;
pub mod profile;
pub mod settings;

#[cfg(test)]
mod migration_tests;
#[cfg(test)]
mod profile_tests;
#[cfg(test)]
mod tests;

pub use conversations::{ConversationsSnapshot, StoredConversation, StoredMessage};
pub use credentials::CredentialStatus;
pub use manager::{StorageState, default_storage_dir};
pub use migration::MigrationRuntimeStatus;
pub use settings::{AppSettings, SettingsLoadResult};
