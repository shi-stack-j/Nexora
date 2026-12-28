use crate::intelligence::resilience::{
    ProviderHealthSnapshot, RetryPolicy, execute_with_retry, validate_request_capabilities,
};
use crate::intelligence::types::ChatRole;
use crate::intelligence::{
    CompletionRequest, CompletionResponse, ConnectionTestResult, ContextMode, IntelligenceState,
    ProfileContextBuilder, ProviderConfig, ProviderId, ProviderInfo,
};
use crate::storage::StorageState;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{Emitter, State};

pub const LLM_STREAM_EVENT: &str = "llm-stream-event";

/// Resolves an omitted API key from Windows Credential Manager inside Rust
/// so stored secrets never have to be sent back to the frontend.
fn resolve_provider_api_key(
    storage: &StorageState,
    config: &mut ProviderConfig,
) -> Result<(), String> {
    let has_inline = config
        .api_key
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| !s.is_empty());
    if has_inline {
        return Ok(());
    }
    if config.provider.requires_api_key() {
        storage.ensure_tier1_ready()?;
        if let Some(secret) = storage
            .credentials()
            .get_api_key(config.provider)
            .map_err(|e| e.to_string())?
        {
            config.api_key = Some(secret.into_string());
        }
    } else {
        // Never attach credentials to keyless local providers such as Ollama.
        config.api_key = None;
    }
    Ok(())
}

/// Injects assembled profile & context data into `request.system_prompt`
/// for both streaming and non-streaming requests without modifying saved
/// conversation history or logging any personal content.
pub fn apply_profile_context(
    storage: &StorageState,
    request: &mut CompletionRequest,
) -> (bool, usize) {
    if request.use_profile_context == Some(false) {
        return (false, 0);
    }
    let Ok(stores) = storage.stores() else {
        return (false, 0);
    };
    let query_hint = request
        .messages
        .iter()
        .rev()
        .find(|m| m.role == ChatRole::User)
        .map(|m| m.content.as_str())
        .unwrap_or("");
    let mode = ContextMode::from_optional_str(request.context_mode.as_deref());
    let Ok(built) = ProfileContextBuilder::build_for_store(&stores.profile, query_hint, mode)
    else {
        return (false, 0);
    };

    if let Some(profile_sys) = built.system_context {
        let merged = match request.system_prompt.as_deref().map(str::trim) {
            Some(existing) if !existing.is_empty() => format!("{}\n\n{}", profile_sys, existing),
            _ => profile_sys,
        };
        request.system_prompt = Some(merged);
        (true, built.estimated_chars)
    } else {
        (false, 0)
    }
}

fn parse_retry_after_hint(msg: &str) -> Option<Duration> {
    let idx = msg.find("Retry after ")?;
    let rest = &msg[idx + "Retry after ".len()..];
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits
        .parse::<u64>()
        .ok()
        .map(|s| Duration::from_secs(s.min(60)))
}

#[tauri::command]
pub fn get_llm_providers_command() -> Vec<ProviderInfo> {
    IntelligenceState::supported_providers()
}

#[tauri::command]
pub fn get_provider_health_command(
    state: State<'_, IntelligenceState>,
    provider: Option<ProviderId>,
) -> Vec<ProviderHealthSnapshot> {
    match provider {
        Some(id) => vec![state.health().snapshot(id)],
        None => IntelligenceState::supported_providers()
            .into_iter()
            .filter(|p| p.implemented)
            .map(|p| state.health().snapshot(p.id))
            .collect(),
    }
}

#[tauri::command]
pub fn reset_provider_health_command(
    state: State<'_, IntelligenceState>,
    provider: Option<ProviderId>,
) -> Vec<ProviderHealthSnapshot> {
    state.health().reset(provider);
    get_provider_health_command(state, None)
}

#[tauri::command]
pub async fn test_llm_connection_command(
    state: State<'_, IntelligenceState>,
    storage: State<'_, StorageState>,
    mut config: ProviderConfig,
) -> Result<ConnectionTestResult, String> {
    let provider = state
        .provider_for(config.provider)
        .map_err(|e| e.to_string())?;
    resolve_provider_api_key(&storage, &mut config)?;
    let (request_id, mut cancel_token, _guard) =
        state.register_request(None).map_err(|e| e.to_string())?;

    tracing::info!(request_id = %request_id, provider = %config.provider, "Testing LLM connection");
    let started = Instant::now();
    // Connection tests are safe to retry once on transient network/5xx blips.
    let retry_policy = RetryPolicy {
        max_retries: 1,
        ..RetryPolicy::default()
    };
    let op_token = cancel_token.clone();
    let result = execute_with_retry(retry_policy, &mut cancel_token, |_| {
        let p = Arc::clone(&provider);
        let cfg = config.clone();
        let tok = op_token.clone();
        async move {
            p.test_connection(&cfg, tok).await.map_err(|e| {
                let ra = parse_retry_after_hint(&e.to_string());
                (e, ra)
            })
        }
    })
    .await;

    match &result {
        Ok(res) => state
            .health()
            .record_success(config.provider, res.latency_ms),
        Err(err) => {
            let _ = started.elapsed();
            state.health().record_failure(config.provider, err);
        }
    }
    result.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn send_llm_completion_command(
    state: State<'_, IntelligenceState>,
    storage: State<'_, StorageState>,
    mut config: ProviderConfig,
    mut request: CompletionRequest,
) -> Result<CompletionResponse, String> {
    let provider = state
        .provider_for(config.provider)
        .map_err(|e| e.to_string())?;
    if let Some(info) = IntelligenceState::provider_info(config.provider) {
        validate_request_capabilities(&info, &request).map_err(|e| e.to_string())?;
    }
    resolve_provider_api_key(&storage, &mut config)?;
    let (ctx_applied, ctx_chars) = apply_profile_context(&storage, &mut request);
    let (request_id, mut cancel_token, _guard) = state
        .register_request(request.request_id.as_deref())
        .map_err(|e| e.to_string())?;
    request.request_id = Some(request_id.clone());

    tracing::info!(
        request_id = %request_id,
        provider = %config.provider,
        profile_context_applied = ctx_applied,
        profile_context_chars = ctx_chars,
        "Sending LLM completion"
    );
    let started = Instant::now();
    let op_token = cancel_token.clone();
    let result = execute_with_retry(RetryPolicy::default(), &mut cancel_token, |_| {
        let p = Arc::clone(&provider);
        let cfg = config.clone();
        let req = request.clone();
        let tok = op_token.clone();
        async move {
            p.complete(&cfg, &req, tok).await.map_err(|e| {
                let ra = parse_retry_after_hint(&e.to_string());
                (e, ra)
            })
        }
    })
    .await;

    match &result {
        Ok(_) => state
            .health()
            .record_success(config.provider, started.elapsed().as_millis() as u64),
        Err(err) => state.health().record_failure(config.provider, err),
    }
    result.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn start_llm_stream_command(
    app: tauri::AppHandle,
    state: State<'_, IntelligenceState>,
    storage: State<'_, StorageState>,
    mut config: ProviderConfig,
    mut request: CompletionRequest,
) -> Result<String, String> {
    let provider = state
        .provider_for(config.provider)
        .map_err(|e| e.to_string())?;
    if let Some(info) = IntelligenceState::provider_info(config.provider) {
        validate_request_capabilities(&info, &request).map_err(|e| e.to_string())?;
    }
    resolve_provider_api_key(&storage, &mut config)?;
    let (ctx_applied, ctx_chars) = apply_profile_context(&storage, &mut request);
    // Validate early so invalid configs fail synchronously without spawning a task.
    config
        .validate(config.provider.requires_api_key())
        .map_err(|e| e.to_string())?;
    let _ = request.build_messages().map_err(|e| e.to_string())?;

    let (request_id, cancel_token, guard) = state
        .register_request(request.request_id.as_deref())
        .map_err(|e| e.to_string())?;
    request.request_id = Some(request_id.clone());

    let return_id = request_id.clone();
    let app_clone = app.clone();
    let terminal_sent = Arc::new(Mutex::new(false));
    let terminal_clone = Arc::clone(&terminal_sent);
    // Central terminal-event deduplication guard across all 14 providers:
    // ensures at most one `completed`, `cancelled`, or `error` event fires per stream.
    let on_event = Arc::new(
        move |payload: crate::intelligence::types::StreamEventPayload| {
            let is_terminal =
                matches!(payload.status.as_str(), "completed" | "cancelled" | "error");
            if let Ok(mut sent) = terminal_clone.lock() {
                if *sent {
                    return;
                }
                if is_terminal {
                    *sent = true;
                }
            }
            let _ = app_clone.emit(LLM_STREAM_EVENT, &payload);
        },
    );

    tracing::info!(
        request_id = %request_id,
        provider = %config.provider,
        profile_context_applied = ctx_applied,
        profile_context_chars = ctx_chars,
        "Starting LLM stream"
    );

    let health = state.health().clone();
    let provider_id = config.provider;
    let started = Instant::now();
    tauri::async_runtime::spawn(async move {
        let _keep_alive = guard;
        // Never auto-retry streaming after start to avoid duplicated tokens or charges.
        match provider
            .stream_complete(&config, &request, cancel_token, on_event)
            .await
        {
            Ok(_) => {
                health.record_success(provider_id, started.elapsed().as_millis() as u64);
            }
            Err(err) => {
                health.record_failure(provider_id, &err);
            }
        }
    });

    Ok(return_id)
}

#[tauri::command]
pub fn cancel_llm_request_command(
    state: State<'_, IntelligenceState>,
    request_id: String,
) -> Result<bool, String> {
    let cancelled = state
        .cancel_request(&request_id)
        .map_err(|e| e.to_string())?;
    tracing::info!(request_id = %request_id, cancelled, "Cancelled LLM request");
    Ok(cancelled)
}
