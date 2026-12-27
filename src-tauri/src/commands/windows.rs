use crate::audio::manager::AudioManager;
use crate::commands::transcription::{
    AppState, PipelinePhase, StartSessionOptions, ensure_selected_engine_ready,
    start_complete_transcription_session, start_pipeline_for_app,
    stop_complete_transcription_session,
};
use crate::storage::StorageState;
use crate::windows::overlays::{
    LIVE_WINDOW_LABEL, WIDGET_WINDOW_LABEL, apply_privacy_to_all_windows, hide_overlay_window,
    show_or_create_live_panel, show_or_create_widget, toggle_live_panel, toggle_widget_window,
};
use crate::windows::tray::show_and_focus_main_window;
use crate::windows::{
    OverlaySessionState, ScreenPrivacyStatus, ShortcutBindings, ShortcutRegistrationStatus,
    WindowRuntimeStatus, WindowsState,
};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};

const OVERLAY_SESSION_EVENT: &str = "overlay-session-state";

fn emit_overlay_state(app: &AppHandle, state: &WindowsState) {
    let _ = app.emit(OVERLAY_SESSION_EVENT, state.overlay_session_state(app));
}

#[tauri::command]
pub fn get_window_status_command(
    window: WebviewWindow,
    state: State<'_, WindowsState>,
    storage: State<'_, StorageState>,
) -> Result<WindowRuntimeStatus, String> {
    let requested = storage
        .stores()
        .ok()
        .and_then(|s| s.settings.load().ok())
        .map(|res| res.settings.exclude_from_capture)
        .unwrap_or(false);
    Ok(state.runtime_status(&window, requested))
}

#[tauri::command]
pub fn set_screen_privacy_command(
    app: AppHandle,
    state: State<'_, WindowsState>,
    storage: State<'_, StorageState>,
    enabled: bool,
) -> Result<ScreenPrivacyStatus, String> {
    // Persist preference separately from the verified native applied status.
    if let Ok(stores) = storage.stores() {
        let mut settings = stores.settings.load()?.settings;
        settings.exclude_from_capture = enabled;
        stores.settings.save(settings)?;
    }

    state.set_privacy_requested(enabled);
    // Apply display affinity across main, floating widget, and live assistance windows.
    let status = apply_privacy_to_all_windows(&app, enabled);
    state.set_privacy_status(status.clone());
    emit_overlay_state(&app, &state);
    Ok(status)
}

#[tauri::command]
pub fn set_always_on_top_command(
    window: WebviewWindow,
    storage: State<'_, StorageState>,
    enabled: bool,
) -> Result<bool, String> {
    window
        .set_always_on_top(enabled)
        .map_err(|e| format!("Failed to update always-on-top window state: {}", e))?;

    let applied = window.is_always_on_top().unwrap_or(enabled);
    if let Ok(stores) = storage.stores() {
        let mut settings = stores.settings.load()?.settings;
        settings.always_on_top = applied;
        stores.settings.save(settings)?;
    }
    Ok(applied)
}

#[tauri::command]
pub fn set_close_to_tray_command(
    app: AppHandle,
    state: State<'_, WindowsState>,
    storage: State<'_, StorageState>,
    enabled: bool,
) -> Result<bool, String> {
    if enabled && !state.tray_available() {
        return Err(
            "System tray is unavailable; close-to-tray cannot be enabled safely.".to_string(),
        );
    }
    state.set_close_to_tray(enabled);
    if let Ok(stores) = storage.stores() {
        let mut settings = stores.settings.load()?.settings;
        settings.close_to_tray = enabled;
        stores.settings.save(settings)?;
    }
    emit_overlay_state(&app, &state);
    Ok(enabled)
}

#[tauri::command]
pub fn update_global_shortcuts_command(
    app: AppHandle,
    state: State<'_, WindowsState>,
    storage: State<'_, StorageState>,
    bindings: ShortcutBindings,
) -> Result<Vec<ShortcutRegistrationStatus>, String> {
    let statuses = state.apply_shortcuts(&app, &bindings)?;

    // Save normalized validated bindings even if an individual OS registration conflicted,
    // so the UI keeps the user's configuration and displays the conflict status honestly.
    let norm = |action_key: &str, fallback: &str| -> String {
        statuses
            .iter()
            .find(|s| s.action == action_key)
            .map(|s| s.shortcut.clone())
            .unwrap_or_else(|| fallback.to_string())
    };
    if let Ok(stores) = storage.stores() {
        let mut settings = stores.settings.load()?.settings;
        settings.shortcut_toggle_window = norm("toggle_window", &bindings.toggle_window);
        settings.shortcut_open_assistant = norm("open_assistant", &bindings.open_assistant);
        settings.shortcut_open_transcription =
            norm("open_transcription", &bindings.open_transcription);
        stores.settings.save(settings)?;
    }

    Ok(statuses)
}

// NOTE: All commands that create WebviewWindows MUST be `async fn` on Windows
// so WebviewWindowBuilder::build() never deadlocks the WebView2 main thread.
#[tauri::command]
pub async fn open_widget_window_command(
    app: AppHandle,
    state: State<'_, WindowsState>,
) -> Result<(), String> {
    show_or_create_widget(&app, &state)?;
    emit_overlay_state(&app, &state);
    Ok(())
}

#[tauri::command]
pub fn hide_widget_window_command(app: AppHandle, state: State<'_, WindowsState>) -> bool {
    let hidden = hide_overlay_window(&app, WIDGET_WINDOW_LABEL);
    emit_overlay_state(&app, &state);
    hidden
}

#[tauri::command]
pub async fn toggle_widget_window_command(
    app: AppHandle,
    state: State<'_, WindowsState>,
) -> Result<bool, String> {
    let visible = toggle_widget_window(&app, &state)?;
    emit_overlay_state(&app, &state);
    Ok(visible)
}

#[tauri::command]
pub async fn open_live_panel_command(
    app: AppHandle,
    state: State<'_, WindowsState>,
) -> Result<(), String> {
    show_or_create_live_panel(&app, &state)?;
    emit_overlay_state(&app, &state);
    Ok(())
}

#[tauri::command]
pub fn hide_live_panel_command(app: AppHandle, state: State<'_, WindowsState>) -> bool {
    let hidden = hide_overlay_window(&app, LIVE_WINDOW_LABEL);
    emit_overlay_state(&app, &state);
    hidden
}

#[tauri::command]
pub async fn toggle_live_panel_command(
    app: AppHandle,
    state: State<'_, WindowsState>,
) -> Result<bool, String> {
    let visible = toggle_live_panel(&app, &state)?;
    emit_overlay_state(&app, &state);
    Ok(visible)
}

async fn flush_and_stop_pipeline(app: &AppHandle, tx_state: &AppState) {
    if tx_state.pipeline_phase() == PipelinePhase::Running {
        let _ = app.emit(
            "transcription-status",
            serde_json::json!({ "state": "finalizing" }),
        );
        let tx_handle = app.clone();
        let _ = tauri::async_runtime::spawn_blocking(move || {
            let s = tx_handle.state::<AppState>();
            let _ = s.stop_pipeline_workers();
        })
        .await;
        let segments_total = tx_state
            .whisper_segments_emitted
            .load(std::sync::atomic::Ordering::Relaxed);
        let _ = app.emit(
            "transcription-status",
            serde_json::json!({ "state": "stopped", "segments_total": segments_total }),
        );
        let _ = app.emit(
            "transcription-finalized",
            serde_json::json!({ "segments_total": segments_total, "ok": true }),
        );
    }
}

async fn ensure_pipeline_active_after_source_start(
    app: &AppHandle,
    tx_state: &AppState,
    storage: &StorageState,
) {
    if tx_state.pipeline_phase() == PipelinePhase::Running {
        return;
    }
    match ensure_selected_engine_ready(app, tx_state, storage, None, None, None).await {
        Ok((_, _, resolved_lang)) => {
            if let Err(err) = start_pipeline_for_app(app, tx_state, Some(resolved_lang)) {
                tracing::warn!(error = %err, "Could not auto-start live transcription pipeline");
                let _ = app.emit(
                    "transcription-error",
                    serde_json::json!({ "source": "pipeline", "error": err }),
                );
                let _ = app.emit(
                    "transcription-status",
                    serde_json::json!({ "state": "error" }),
                );
            }
        }
        Err(err) => {
            tracing::warn!(error = %err, "Could not auto-initialize transcription engine");
            let _ = app.emit(
                "transcription-error",
                serde_json::json!({ "source": "engine", "error": err }),
            );
            let _ = app.emit(
                "transcription-status",
                serde_json::json!({ "state": "error" }),
            );
        }
    }
}

fn configured_audio_device(storage: &StorageState, is_mic: bool) -> Option<String> {
    storage
        .stores()
        .ok()
        .and_then(|s| s.settings.load().ok())
        .and_then(|res| {
            let raw = if is_mic {
                res.settings.selected_mic
            } else {
                res.settings.selected_system_device
            };
            let trimmed = raw?.trim().to_string();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed)
            }
        })
}

#[tauri::command]
pub async fn toggle_session_capture_command(
    app: AppHandle,
    state: State<'_, WindowsState>,
    tx_state: State<'_, AppState>,
    storage: State<'_, StorageState>,
) -> Result<OverlaySessionState, String> {
    let status = AudioManager::get_status();
    let pipeline_running = tx_state.pipeline_phase() == PipelinePhase::Running;
    if status.mic_active || status.system_audio_active || pipeline_running {
        stop_complete_transcription_session(&app, &tx_state, &state, true).await
    } else {
        start_complete_transcription_session(
            &app,
            &tx_state,
            &state,
            &storage,
            StartSessionOptions {
                engine: None,
                model_id: None,
                language: None,
                start_audio: true,
            },
        )
        .await
    }
}

#[tauri::command]
pub async fn toggle_mic_capture_command(
    app: AppHandle,
    state: State<'_, WindowsState>,
    tx_state: State<'_, AppState>,
    storage: State<'_, StorageState>,
) -> Result<OverlaySessionState, String> {
    let status = AudioManager::get_status();
    if status.mic_active {
        if !status.system_audio_active {
            // Turning off the last active source cleanly flushes trailing speech.
            flush_and_stop_pipeline(&app, &tx_state).await;
            AudioManager::stop_microphone()?;
            AudioManager::clear_all_pcm_sinks();
            state.set_session_active(false);
        } else {
            // Keep system audio and the live transcription pipeline running uninterrupted.
            AudioManager::stop_microphone()?;
        }
    } else {
        let device = configured_audio_device(&storage, true);
        if let Err(err) = AudioManager::start_microphone(device.clone()) {
            // Fall back to system default only if a saved device name is no longer present.
            if device.is_some() && err.contains("not found") {
                AudioManager::start_microphone(None)?;
            } else {
                return Err(err);
            }
        }
        state.set_session_active(true);
        ensure_pipeline_active_after_source_start(&app, &tx_state, &storage).await;
    }
    let snapshot = state.overlay_session_state(&app);
    emit_overlay_state(&app, &state);
    Ok(snapshot)
}

#[tauri::command]
pub async fn toggle_system_audio_capture_command(
    app: AppHandle,
    state: State<'_, WindowsState>,
    tx_state: State<'_, AppState>,
    storage: State<'_, StorageState>,
) -> Result<OverlaySessionState, String> {
    let status = AudioManager::get_status();
    if status.system_audio_active {
        if !status.mic_active {
            // Turning off the last active source cleanly flushes trailing speech.
            flush_and_stop_pipeline(&app, &tx_state).await;
            AudioManager::stop_system_audio()?;
            AudioManager::clear_all_pcm_sinks();
            state.set_session_active(false);
        } else {
            // Keep microphone capture and the live transcription pipeline running uninterrupted.
            AudioManager::stop_system_audio()?;
        }
    } else {
        let device = configured_audio_device(&storage, false);
        if let Err(err) = AudioManager::start_system_audio(device.clone()) {
            if device.is_some() && err.contains("not found") {
                AudioManager::start_system_audio(None)?;
            } else {
                return Err(err);
            }
        }
        state.set_session_active(true);
        ensure_pipeline_active_after_source_start(&app, &tx_state, &storage).await;
    }
    let snapshot = state.overlay_session_state(&app);
    emit_overlay_state(&app, &state);
    Ok(snapshot)
}

#[tauri::command]
pub fn get_window_outer_position_command(window: WebviewWindow) -> Result<(i32, i32, f64), String> {
    let pos = window
        .outer_position()
        .map_err(|e| format!("Failed to read window position: {}", e))?;
    let scale = window.scale_factor().unwrap_or(1.0);
    Ok((pos.x, pos.y, scale))
}

#[tauri::command]
pub fn set_window_outer_position_command(
    window: WebviewWindow,
    x: i32,
    y: i32,
) -> Result<(), String> {
    window
        .set_position(tauri::PhysicalPosition::new(x, y))
        .map_err(|e| format!("Failed to move window: {}", e))
}

#[tauri::command]
pub fn focus_main_window_command(app: AppHandle) {
    show_and_focus_main_window(&app);
}

#[tauri::command]
pub fn start_window_drag_command(window: WebviewWindow) -> Result<(), String> {
    window
        .start_dragging()
        .map_err(|e| format!("Failed to drag window: {}", e))
}

#[tauri::command]
pub fn minimize_current_window_command(window: WebviewWindow) -> Result<(), String> {
    window
        .minimize()
        .map_err(|e| format!("Failed to minimize window: {}", e))
}

#[tauri::command]
pub fn set_session_timer_command(
    app: AppHandle,
    state: State<'_, WindowsState>,
    active: bool,
) -> u64 {
    let ts = state.set_session_active(active);
    emit_overlay_state(&app, &state);
    ts
}

#[tauri::command]
pub fn get_overlay_session_state_command(
    app: AppHandle,
    state: State<'_, WindowsState>,
) -> OverlaySessionState {
    state.overlay_session_state(&app)
}
