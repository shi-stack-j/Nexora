use super::files::{backup_corrupted_file, now_epoch_ms, write_json_atomic};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

pub const CONVERSATIONS_SCHEMA_VERSION: u32 = 1;
pub const CONVERSATIONS_FILE_NAME: &str = "conversations.json";
const MAX_TITLE_LEN: usize = 80;

static ID_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredMessage {
    pub id: String,
    /// "user" | "assistant" | "notice"
    pub sender: String,
    pub text: String,
    pub timestamp: String,
    #[serde(default)]
    pub created_at_ms: u64,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub routed_via: Option<String>,
    #[serde(default)]
    pub interrupted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredConversation {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub created_at_ms: u64,
    #[serde(default)]
    pub updated_at_ms: u64,
    #[serde(default)]
    pub messages: Vec<StoredMessage>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ConversationsFile {
    #[serde(default = "default_version")]
    version: u32,
    #[serde(default)]
    active_conversation_id: Option<String>,
    #[serde(default)]
    conversations: Vec<StoredConversation>,
}

fn default_version() -> u32 {
    CONVERSATIONS_SCHEMA_VERSION
}

impl Default for ConversationsFile {
    fn default() -> Self {
        let initial = new_conversation(Some("Current session".to_string()));
        Self {
            version: CONVERSATIONS_SCHEMA_VERSION,
            active_conversation_id: Some(initial.id.clone()),
            conversations: vec![initial],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConversationsSnapshot {
    pub version: u32,
    pub active_conversation_id: String,
    pub conversations: Vec<StoredConversation>,
    pub recovered_from_corruption: bool,
    pub warning: Option<String>,
}

fn generate_conversation_id() -> String {
    let seq = ID_COUNTER.fetch_add(1, Ordering::SeqCst);
    format!("session-{}-{}", now_epoch_ms(), seq)
}

fn clean_title(title: Option<String>, fallback: &str) -> String {
    let raw = title.unwrap_or_default();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed.chars().take(MAX_TITLE_LEN).collect()
    }
}

fn new_conversation(title: Option<String>) -> StoredConversation {
    let now = now_epoch_ms();
    StoredConversation {
        id: generate_conversation_id(),
        title: clean_title(title, "New session"),
        created_at: String::new(),
        created_at_ms: now,
        updated_at_ms: now,
        messages: Vec::new(),
    }
}

fn sanitize_messages(messages: Vec<StoredMessage>) -> Vec<StoredMessage> {
    let now = now_epoch_ms();
    messages
        .into_iter()
        .filter(|m| !m.id.trim().is_empty())
        .map(|mut m| {
            if !matches!(m.sender.as_str(), "user" | "assistant" | "notice") {
                m.sender = "notice".to_string();
            }
            if m.created_at_ms == 0 {
                m.created_at_ms = now;
            }
            m
        })
        .collect()
}

pub struct ConversationStore {
    path: PathBuf,
    lock: Mutex<()>,
}

impl ConversationStore {
    pub fn new(storage_dir: PathBuf) -> Self {
        Self {
            path: storage_dir.join(CONVERSATIONS_FILE_NAME),
            lock: Mutex::new(()),
        }
    }

    pub fn path(&self) -> &PathBuf {
        &self.path
    }

    fn read_unlocked(&self) -> (ConversationsFile, bool, Option<String>) {
        if !self.path.exists() {
            let initial = ConversationsFile::default();
            return (initial, false, None);
        }

        let content = match fs::read_to_string(&self.path) {
            Ok(c) => c,
            Err(err) => {
                let msg = format!(
                    "Failed to read conversations file ({}). Starting fresh.",
                    err
                );
                tracing::warn!(error = %err, "Failed to read conversations.json");
                return (ConversationsFile::default(), true, Some(msg));
            }
        };

        match serde_json::from_str::<ConversationsFile>(&content) {
            Ok(mut parsed) => {
                parsed.version = CONVERSATIONS_SCHEMA_VERSION;
                if parsed.conversations.is_empty() {
                    let initial = new_conversation(Some("Current session".to_string()));
                    parsed.active_conversation_id = Some(initial.id.clone());
                    parsed.conversations.push(initial);
                } else {
                    for conv in &mut parsed.conversations {
                        conv.title = clean_title(Some(conv.title.clone()), "Untitled session");
                        conv.messages = sanitize_messages(std::mem::take(&mut conv.messages));
                    }
                    let valid_active = parsed
                        .active_conversation_id
                        .as_ref()
                        .is_some_and(|id| parsed.conversations.iter().any(|c| &c.id == id));
                    if !valid_active {
                        parsed.active_conversation_id =
                            parsed.conversations.first().map(|c| c.id.clone());
                    }
                }
                (parsed, false, None)
            }
            Err(err) => {
                let backup = backup_corrupted_file(&self.path);
                let fresh = ConversationsFile::default();
                let _ = write_json_atomic(&self.path, &fresh);
                let warning = match backup {
                    Some(bak) => format!(
                        "Conversation history was corrupted ({}) and backed up to {}. Started fresh.",
                        err,
                        bak.file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("backup file")
                    ),
                    None => format!(
                        "Conversation history was corrupted ({}). Started fresh.",
                        err
                    ),
                };
                tracing::warn!(warning = %warning, "Recovered corrupted conversations.json");
                (fresh, true, Some(warning))
            }
        }
    }

    fn snapshot_from(
        file: ConversationsFile,
        recovered: bool,
        warning: Option<String>,
    ) -> ConversationsSnapshot {
        let active_id = file
            .active_conversation_id
            .or_else(|| file.conversations.first().map(|c| c.id.clone()))
            .unwrap_or_default();
        ConversationsSnapshot {
            version: CONVERSATIONS_SCHEMA_VERSION,
            active_conversation_id: active_id,
            conversations: file.conversations,
            recovered_from_corruption: recovered,
            warning,
        }
    }

    pub fn load(&self) -> Result<ConversationsSnapshot, String> {
        let _guard = self
            .lock
            .lock()
            .map_err(|_| "Conversation store lock poisoned.".to_string())?;
        let (file, recovered, warning) = self.read_unlocked();
        if !self.path.exists() {
            write_json_atomic(&self.path, &file)?;
        }
        Ok(Self::snapshot_from(file, recovered, warning))
    }

    pub fn create_conversation(&self, title: Option<String>) -> Result<StoredConversation, String> {
        let _guard = self
            .lock
            .lock()
            .map_err(|_| "Conversation store lock poisoned.".to_string())?;
        let (mut file, _, _) = self.read_unlocked();
        let conv = new_conversation(title);
        file.active_conversation_id = Some(conv.id.clone());
        file.conversations.insert(0, conv.clone());
        write_json_atomic(&self.path, &file)?;
        Ok(conv)
    }

    pub fn rename_conversation(
        &self,
        conversation_id: &str,
        title: String,
    ) -> Result<StoredConversation, String> {
        let trimmed = title.trim();
        if trimmed.is_empty() {
            return Err("Conversation title must not be empty.".to_string());
        }
        let _guard = self
            .lock
            .lock()
            .map_err(|_| "Conversation store lock poisoned.".to_string())?;
        let (mut file, _, _) = self.read_unlocked();
        let conv = file
            .conversations
            .iter_mut()
            .find(|c| c.id == conversation_id)
            .ok_or_else(|| format!("Conversation '{}' not found.", conversation_id))?;
        conv.title = clean_title(Some(trimmed.to_string()), "Untitled session");
        conv.updated_at_ms = now_epoch_ms();
        let updated = conv.clone();
        write_json_atomic(&self.path, &file)?;
        Ok(updated)
    }

    pub fn delete_conversation(
        &self,
        conversation_id: &str,
    ) -> Result<ConversationsSnapshot, String> {
        let _guard = self
            .lock
            .lock()
            .map_err(|_| "Conversation store lock poisoned.".to_string())?;
        let (mut file, recovered, warning) = self.read_unlocked();
        file.conversations.retain(|c| c.id != conversation_id);
        if file.conversations.is_empty() {
            let fallback = new_conversation(Some("Current session".to_string()));
            file.active_conversation_id = Some(fallback.id.clone());
            file.conversations.push(fallback);
        } else if file.active_conversation_id.as_deref() == Some(conversation_id) {
            file.active_conversation_id = file.conversations.first().map(|c| c.id.clone());
        }
        write_json_atomic(&self.path, &file)?;
        Ok(Self::snapshot_from(file, recovered, warning))
    }

    pub fn set_active_conversation(&self, conversation_id: &str) -> Result<(), String> {
        let _guard = self
            .lock
            .lock()
            .map_err(|_| "Conversation store lock poisoned.".to_string())?;
        let (mut file, _, _) = self.read_unlocked();
        if !file.conversations.iter().any(|c| c.id == conversation_id) {
            return Err(format!("Conversation '{}' not found.", conversation_id));
        }
        file.active_conversation_id = Some(conversation_id.to_string());
        write_json_atomic(&self.path, &file)?;
        Ok(())
    }

    pub fn save_conversation_messages(
        &self,
        conversation_id: &str,
        title: Option<String>,
        messages: Vec<StoredMessage>,
    ) -> Result<StoredConversation, String> {
        let _guard = self
            .lock
            .lock()
            .map_err(|_| "Conversation store lock poisoned.".to_string())?;
        let (mut file, _, _) = self.read_unlocked();
        let clean_msgs = sanitize_messages(messages);
        let now = now_epoch_ms();

        let updated = if let Some(conv) = file
            .conversations
            .iter_mut()
            .find(|c| c.id == conversation_id)
        {
            if let Some(new_title) = title {
                let t = new_title.trim();
                if !t.is_empty() {
                    conv.title = clean_title(Some(t.to_string()), &conv.title);
                }
            }
            conv.messages = clean_msgs;
            conv.updated_at_ms = now;
            conv.clone()
        } else {
            let conv = StoredConversation {
                id: conversation_id.to_string(),
                title: clean_title(title, "New session"),
                created_at: String::new(),
                created_at_ms: now,
                updated_at_ms: now,
                messages: clean_msgs,
            };
            file.conversations.insert(0, conv.clone());
            file.active_conversation_id = Some(conv.id.clone());
            conv
        };

        write_json_atomic(&self.path, &file)?;
        Ok(updated)
    }

    pub fn clear_conversation_messages(
        &self,
        conversation_id: &str,
    ) -> Result<StoredConversation, String> {
        self.save_conversation_messages(
            conversation_id,
            Some("New session".to_string()),
            Vec::new(),
        )
    }
}
