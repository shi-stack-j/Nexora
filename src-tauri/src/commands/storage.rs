use crate::intelligence::ProviderId;
use crate::storage::{
    AppSettings, ConversationsSnapshot, CredentialStatus, MigrationRuntimeStatus,
    SettingsLoadResult, StorageState, StoredConversation, StoredMessage, migration,
};
use tauri::{AppHandle, Emitter, Manager, State};

/// Returns current migration status (never contains secret values or secret lengths).
#[tauri::command]
pub fn get_migration_status_command(
    state: State<'_, StorageState>,
) -> Result<MigrationRuntimeStatus, String> {
    Ok(state.migration().snapshot())
}

/// Safely retries incomplete, deferred, or failed Nexora -> VeilCopilot migration stages.
/// Idempotent and protected by the Win32 migration mutex.
#[tauri::command]
pub async fn retry_migration_command(
    app: AppHandle,
    state: State<'_, StorageState>,
) -> Result<MigrationRuntimeStatus, String> {
    let coordinator = state.migration();
    // Atomic single-retry reservation (HIGH-3): prevents duplicate clicks from
    // launching overlapping retries or overwriting `tier2_done_rx` / `tier2_handle`.
    let Some(_retry_guard) = coordinator.try_begin_retry() else {
        return Ok(coordinator.snapshot());
    };
    if coordinator.is_models_active() {
        return Ok(coordinator.snapshot());
    }
    let (legacy_opt, new_opt) = coordinator.roots();
    let (Some(legacy_root), Some(new_root)) = (legacy_opt, new_opt) else {
        return Ok(coordinator.snapshot());
    };

    coordinator.reset_cancel();
    let creds = state.credentials();
    let coord_t1 = std::sync::Arc::clone(&coordinator);
    let legacy_t1 = legacy_root.clone();
    let new_t1 = new_root.clone();

    let tier1_res = tauri::async_runtime::spawn_blocking(move || {
        coord_t1.set_tier1_state(true, false);
        migration::run_tier1_migration(
            &legacy_t1,
            &new_t1,
            creds.as_ref(),
            migration::MIGRATION_MUTEX_NAME,
            &coord_t1,
        )
    })
    .await
    .map_err(|e| {
        coordinator.set_tier1_state(false, false);
        format!("Migration retry task failed: {}", e)
    })?;

    let (unlocked, models_pending) =
        migration::complete_tier1_retry_transition(&coordinator, &tier1_res, || {
            // MEDIUM-1: Initialize stores BEFORE unlocking `tier1_ready = true`.
            let storage_state = app.state::<StorageState>();
            if let Ok(models_dir) = crate::commands::transcription::default_models_dir(&app) {
                let _ = app
                    .state::<crate::commands::transcription::AppState>()
                    .ensure_model_manager(models_dir);
            }
            if let Ok(storage_dir) = crate::storage::default_storage_dir(&app) {
                let _ = storage_state.ensure_initialized(storage_dir);
            }
        });

    if unlocked {
        let snap = coordinator.snapshot();
        let _ = app.emit("migration-tier1-ready", &snap);
        let _ = app.emit("migration-status-updated", &snap);

        if models_pending {
            // L-1: `models_active` was already reserved once above BEFORE unlocking Tier 1.
            let app_t2 = app.clone();
            migration::spawn_tier2_worker(
                legacy_root,
                new_root,
                std::sync::Arc::clone(&coordinator),
                move |snap| {
                    let _ = app_t2.emit("migration-status-updated", snap);
                },
            );
        }
    } else {
        // HIGH-1: Keep `tier1_ready = false` when Tier 1 failed or is LOCKED_BY_OTHER.
        let _ = app.emit("migration-status-updated", coordinator.snapshot());
    }

    Ok(coordinator.snapshot())
}

/// Stores or updates a provider API key in Windows Credential Manager.
/// Never returns or logs the secret.
#[tauri::command]
pub fn set_provider_api_key_command(
    state: State<'_, StorageState>,
    provider: ProviderId,
    api_key: String,
) -> Result<CredentialStatus, String> {
    state.ensure_tier1_ready()?;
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
    state.ensure_tier1_ready()?;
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
    state.ensure_tier1_ready()?;
    Ok(state.credentials().status(provider))
}

#[tauri::command]
pub fn list_provider_credential_statuses_command(
    state: State<'_, StorageState>,
) -> Result<Vec<CredentialStatus>, String> {
    state.ensure_tier1_ready()?;
    let creds = state.credentials();
    Ok(ProviderId::ALL.iter().map(|p| creds.status(*p)).collect())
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
