use crate::intelligence::ProviderId;
use crate::storage::{
    AppSettings, ConversationsSnapshot, CredentialStatus, SettingsLoadResult, StorageState,
    StoredConversation, StoredMessage,
};
use tauri::{AppHandle, Emitter, State};

/// Stores or updates a provider API key in Windows Credential Manager.
/// Never returns or logs the secret.
#[tauri::command]
pub fn set_provider_api_key_command(
    state: State<'_, StorageState>,
    provider: ProviderId,
    api_key: String,
) -> Result<CredentialStatus, String> {
    let creds = state.credentials();
    creds
        .set_api_key(provider, &api_key)
        .map_err(|e| e.to_string())?;
    tracing::info!(provider = %provider, "Stored provider API key in Windows Credential Manager");
    Ok(creds.status(provider))
}

#[tauri::command]
pub fn delete_provider_api_key_command(
    state: State<'_, StorageState>,
    provider: ProviderId,
) -> Result<CredentialStatus, String> {
    let creds = state.credentials();
    let deleted = creds.delete_api_key(provider).map_err(|e| e.to_string())?;
    tracing::info!(provider = %provider, deleted, "Deleted provider API key from credential store");
    Ok(creds.status(provider))
}

/// Returns credential availability metadata only — never returns the raw API key.
#[tauri::command]
pub fn get_provider_credential_status_command(
    state: State<'_, StorageState>,
    provider: ProviderId,
) -> Result<CredentialStatus, String> {
    Ok(state.credentials().status(provider))
}

#[tauri::command]
pub fn list_provider_credential_statuses_command(
    state: State<'_, StorageState>,
) -> Result<Vec<CredentialStatus>, String> {
    let creds = state.credentials();
    Ok(vec![
        creds.status(ProviderId::FreeLlmApi),
        creds.status(ProviderId::OpenAi),
        creds.status(ProviderId::Groq),
        creds.status(ProviderId::OpenRouter),
        creds.status(ProviderId::Ollama),
        creds.status(ProviderId::Gemini),
        creds.status(ProviderId::Anthropic),
        creds.status(ProviderId::DeepSeek),
        creds.status(ProviderId::Mistral),
        creds.status(ProviderId::XAi),
        creds.status(ProviderId::Together),
        creds.status(ProviderId::Cerebras),
        creds.status(ProviderId::Fireworks),
        creds.status(ProviderId::Perplexity),
        creds.status(ProviderId::OpenAiCompatible),
    ])
}

#[tauri::command]
pub fn load_app_settings_command(
    state: State<'_, StorageState>,
) -> Result<SettingsLoadResult, String> {
    state.stores()?.settings.load()
}

#[tauri::command]
pub fn save_app_settings_command(
    state: State<'_, StorageState>,
    settings: AppSettings,
) -> Result<AppSettings, String> {
    state.stores()?.settings.save(settings)
}

#[tauri::command]
pub fn set_live_transparency_command(
    app: AppHandle,
    state: State<'_, StorageState>,
    transparency: f64,
) -> Result<u8, String> {
    let clamped = if transparency.is_finite() {
        transparency.round().clamp(0.0, 100.0) as u8
    } else {
        crate::storage::settings::DEFAULT_LIVE_TRANSPARENCY
    };
    let saved = state.stores()?.settings.update_live_transparency(clamped)?;
    let _ = app.emit(
        "live-transparency-updated",
        serde_json::json!({ "transparency": saved.live_transparency }),
    );
    Ok(saved.live_transparency)
}

#[tauri::command]
pub fn load_conversations_command(
    state: State<'_, StorageState>,
) -> Result<ConversationsSnapshot, String> {
    state.stores()?.conversations.load()
}

#[tauri::command]
pub fn create_conversation_command(
    state: State<'_, StorageState>,
    title: Option<String>,
) -> Result<StoredConversation, String> {
    state.stores()?.conversations.create_conversation(title)
}

#[tauri::command]
pub fn rename_conversation_command(
    state: State<'_, StorageState>,
    conversation_id: String,
    title: String,
) -> Result<StoredConversation, String> {
    state
        .stores()?
        .conversations
        .rename_conversation(&conversation_id, title)
}

#[tauri::command]
pub fn delete_conversation_command(
    state: State<'_, StorageState>,
    conversation_id: String,
) -> Result<ConversationsSnapshot, String> {
    state
        .stores()?
        .conversations
        .delete_conversation(&conversation_id)
}

#[tauri::command]
pub fn set_active_conversation_command(
    state: State<'_, StorageState>,
    conversation_id: String,
) -> Result<(), String> {
    state
        .stores()?
        .conversations
        .set_active_conversation(&conversation_id)
}

#[tauri::command]
pub fn save_conversation_messages_command(
    state: State<'_, StorageState>,
    conversation_id: String,
    title: Option<String>,
    messages: Vec<StoredMessage>,
) -> Result<StoredConversation, String> {
    state
        .stores()?
        .conversations
        .save_conversation_messages(&conversation_id, title, messages)
}

#[tauri::command]
pub fn clear_conversation_messages_command(
    state: State<'_, StorageState>,
    conversation_id: String,
) -> Result<StoredConversation, String> {
    state
        .stores()?
        .conversations
        .clear_conversation_messages(&conversation_id)
}
