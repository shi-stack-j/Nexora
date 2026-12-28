mod audio;
mod commands;
mod intelligence;
mod storage;
mod transcription;
mod windows;

use commands::transcription::{AppState, default_models_dir};
use intelligence::IntelligenceState;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use storage::{StorageState, default_storage_dir, migration};
use tauri::{Emitter, Manager};
use tracing;
use tracing_subscriber;
use windows::overlays::is_overlay_label;
use windows::tray::show_and_focus_main_window;
use windows::{
    APP_INSTANCE_MUTEX_NAME, FOCUS_REQUEST_EVENT_NAME, FocusCoordinator, InstanceAcquireOutcome,
    WindowsState, acquire_app_instance, setup_system_tray,
};

fn initialize_dirs_and_unlock_gate(app_handle: &tauri::AppHandle) -> storage::AppSettings {
    match default_models_dir(app_handle) {
        Ok(dir) => {
            let state = app_handle.state::<AppState>();
            if let Err(err) = state.ensure_model_manager(dir) {
                tracing::error!("Failed to initialize Whisper model manager: {}", err);
            }
        }
        Err(err) => {
            tracing::error!("Failed to resolve Whisper models directory: {}", err);
        }
    }
    match default_storage_dir(app_handle) {
        Ok(dir) => {
            let storage = app_handle.state::<StorageState>();
            if let Err(err) = storage.ensure_initialized(dir) {
                tracing::error!("Failed to initialize persistent storage: {}", err);
            }
        }
        Err(err) => {
            tracing::error!("Failed to resolve persistent storage directory: {}", err);
        }
    }

    // MEDIUM-1: Unlock Tier 1 gate ONLY AFTER storage & model dirs are initialized.
    let storage = app_handle.state::<StorageState>();
    storage.migration().set_tier1_state(false, true);

    let loaded_settings = storage
        .stores()
        .ok()
        .and_then(|stores| stores.settings.load().ok())
        .map(|res| res.settings)
        .unwrap_or_default();
    {
        let tx_state = app_handle.state::<AppState>();
        let restored_kind = commands::transcription::parse_engine_kind(&loaded_settings.asr_engine);
        if let Some(kind) = restored_kind {
            if let Ok(mut active) = tx_state.active_engine.lock() {
                *active = kind;
            }
        }
        if restored_kind == Some(transcription::streaming_asr::AsrEngineKind::SherpaOnnxStreaming) {
            let lang = if loaded_settings.streaming_model
                == transcription::streaming_models::HINDI_STREAMING_MODEL_ID
            {
                "hi"
            } else {
                "en"
            };
            tx_state.set_active_language(Some(lang.to_string()));
        } else {
            tx_state.set_active_language(Some(loaded_settings.language.clone()));
        }
    }
    loaded_settings
}

fn finalize_startup_after_tier1(app_handle: &tauri::AppHandle, on_main_thread_already: bool) {
    let loaded_settings = initialize_dirs_and_unlock_gate(app_handle);
    if on_main_thread_already {
        let win_state = app_handle.state::<WindowsState>();
        win_state.apply_startup_preferences(app_handle, &loaded_settings);
    } else {
        // MEDIUM-1: Marshal window/shortcut/privacy startup preferences onto the main UI thread.
        let ui_app = app_handle.clone();
        let _ = app_handle.run_on_main_thread(move || {
            let win_state = ui_app.state::<WindowsState>();
            win_state.apply_startup_preferences(&ui_app, &loaded_settings);
        });
    }
}

pub fn run() {
    // 1. Race-free single-instance acquisition on the main OS thread (`!Send + !Sync`).
    let single_instance_guard =
        match acquire_app_instance(APP_INSTANCE_MUTEX_NAME, FOCUS_REQUEST_EVENT_NAME) {
            InstanceAcquireOutcome::Primary(guard) => guard,
            InstanceAcquireOutcome::SecondarySignaled {
                focus_signaled,
                error,
            } => {
                if !focus_signaled {
                    if let Some(err) = error {
                        eprintln!("Secondary instance launch: {}", err);
                    }
                }
                return;
            }
            InstanceAcquireOutcome::Error(err) => {
                eprintln!("Single-instance mutex error: {}", err);
                return;
            }
        };

    let focus_event = single_instance_guard.focus_event();
    let shutdown_event = single_instance_guard.shutdown_event();
    let focus_coordinator = Arc::new(std::sync::Mutex::new(FocusCoordinator::new()));
    let focus_for_setup = Arc::clone(&focus_coordinator);
    let focus_for_exit = Arc::clone(&focus_coordinator);
    let exit_cleanup_started = Arc::new(AtomicBool::new(false));
    let exit_flag = Arc::clone(&exit_cleanup_started);

    let app = tauri::Builder::default()
        .manage(AppState::new())
        .manage(IntelligenceState::new())
        .manage(StorageState::new())
        .manage(WindowsState::new())
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let win_state = window.state::<WindowsState>();
                if !win_state.is_explicit_quit()
                    && (is_overlay_label(window.label()) || win_state.should_hide_on_close())
                {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .setup(move |app| {
            // Initialize logging
            tracing_subscriber::fmt()
                .with_env_filter(tracing_subscriber::EnvFilter::from_env("RUST_LOG"))
                .try_init()
                .ok();

            let app_handle = app.handle().clone();

            // 2. Start zero-polling Win32 focus listener (uses existing `show_and_focus_main_window`).
            if let (Some(fev), Some(sev)) = (focus_event.clone(), shutdown_event.clone()) {
                let focus_app = app_handle.clone();
                let focus_coord_cb = Arc::clone(&focus_for_setup);
                if let Ok(mut coord) = focus_for_setup.lock() {
                    if let Err(err) = coord.start_listener(fev, sev, move || {
                        let ui_app = focus_app.clone();
                        let ui_coord = Arc::clone(&focus_coord_cb);
                        let _ = focus_app.run_on_main_thread(move || {
                            let should_focus = ui_coord
                                .lock()
                                .map(|c| c.take_pending_focus_if_ready())
                                .unwrap_or(false);
                            if should_focus {
                                show_and_focus_main_window(&ui_app);
                            }
                        });
                    }) {
                        tracing::warn!(error = %err, "Failed to start single-instance focus listener");
                    }
                }
            }

            let win_state = app_handle.state::<WindowsState>();
            match setup_system_tray(&app_handle) {
                Ok(()) => win_state.set_tray_available(true),
                Err(err) => {
                    win_state.set_tray_available(false);
                    tracing::warn!("Failed to initialize system tray: {}", err);
                }
            }

            // 3. Tier 0 read-only migration gate (never writes or overwrites defaults).
            let new_root_opt = app_handle.path().app_local_data_dir().ok();
            let legacy_root_opt = new_root_opt
                .as_deref()
                .and_then(migration::legacy_root_from_new);

            let storage_state = app_handle.state::<StorageState>();
            let mig_coord = storage_state.migration();

            let needs_migration = match (legacy_root_opt.clone(), new_root_opt.clone()) {
                (Some(legacy_root), Some(new_root)) => {
                    mig_coord.configure_roots(legacy_root.clone(), new_root.clone());
                    let creds = storage_state.credentials();
                    let (needs, has_legacy, journal) =
                        migration::tier0_needs_migration(&legacy_root, &new_root, creds.as_ref());
                    mig_coord.set_has_legacy_data(has_legacy);
                    mig_coord.set_journal(journal);
                    needs
                }
                _ => false,
            };

            if !needs_migration {
                finalize_startup_after_tier1(&app_handle, true);
            } else if let (Some(legacy_root), Some(new_root)) = (legacy_root_opt, new_root_opt) {
                // Keep storage IPC commands gated until Tier 1 succeeds.
                mig_coord.set_tier1_state(true, false);
                let (t1_tx, t1_rx) = mpsc::sync_channel::<()>(1);
                let app_t1 = app_handle.clone();
                let coord_t1 = Arc::clone(&mig_coord);
                let creds_t1 = storage_state.credentials();
                let legacy_t1 = legacy_root.clone();
                let new_t1 = new_root.clone();

                let spawn_res = std::thread::Builder::new()
                    .name("veilcopilot-migration-tier1".to_string())
                    .spawn(move || {
                        let _signal = windows::single_instance::SignalOnDrop::new(t1_tx);
                        let tier1_res = migration::run_tier1_migration(
                            &legacy_t1,
                            &new_t1,
                            creds_t1.as_ref(),
                            migration::MIGRATION_MUTEX_NAME,
                            &coord_t1,
                        );
                        if tier1_res.is_ok() {
                            // HIGH-2: Reserve `models_active` if models need migration before unlocking Tier 1.
                            let models_pending = tier1_res
                                .as_ref()
                                .map(|j| !j.models.is_terminal_ok())
                                .unwrap_or(false);
                            if models_pending {
                                coord_t1.reserve_models_active();
                            }
                            // MEDIUM-1: Initialize dirs & unlock gate only AFTER stores are ready.
                            finalize_startup_after_tier1(&app_t1, false);
                            let snap = coord_t1.snapshot();
                            let _ = app_t1.emit("migration-tier1-ready", &snap);
                            let _ = app_t1.emit("migration-status-updated", &snap);

                            if models_pending {
                                // Spawn Tier 2 background model migration after Tier 1 completes.
                                let app_t2 = app_t1.clone();
                                migration::spawn_tier2_worker(
                                    legacy_t1,
                                    new_t1,
                                    Arc::clone(&coord_t1),
                                    move |t2_snap| {
                                        let _ = app_t2.emit("migration-status-updated", t2_snap);
                                    },
                                );
                            }
                        } else {
                            // HIGH-1: NEVER unlock storage gate on LOCKED_BY_OTHER or Tier 1 failure!
                            migration::apply_tier1_result_to_gate(&coord_t1, &tier1_res);
                            let snap = coord_t1.snapshot();
                            let _ = app_t1.emit("migration-status-updated", &snap);
                        }
                    });

                if spawn_res.is_ok() {
                    // Brief bounded wait so tiny SSD migrations feel seamless without freezing UI.
                    let _ = t1_rx.recv_timeout(Duration::from_millis(250));
                } else {
                    // HIGH-1: Keep gate locked if worker thread failed to spawn.
                    mig_coord.set_tier1_state(false, false);
                }
            }

            // 4. Mark `"main"` ready and consume any focus request queued during startup.
            let should_focus_now = focus_for_setup
                .lock()
                .map(|c| c.mark_main_ready())
                .unwrap_or(false);
            if should_focus_now {
                show_and_focus_main_window(&app_handle);
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::app::get_app_status,
            commands::audio::list_audio_devices_command,
            commands::audio::start_microphone_command,
            commands::audio::stop_microphone_command,
            commands::audio::start_system_audio_command,
            commands::audio::stop_system_audio_command,
            commands::audio::get_audio_capture_status_command,
            commands::audio::get_mic_samples_count_command,
            commands::audio::get_selected_mic_device_command,
            commands::transcription::list_models_command,
            commands::transcription::list_model_catalog_command,
            commands::transcription::init_model_manager_command,
            commands::transcription::get_model_status_command,
            commands::transcription::download_model_command,
            commands::transcription::cancel_model_download_command,
            commands::transcription::start_transcription_command,
            commands::transcription::transcribe_command,
            commands::transcription::stop_transcription_command,
            commands::transcription::start_transcription_pipeline_command,
            commands::transcription::stop_transcription_pipeline_command,
            commands::transcription::get_transcript_command,
            commands::transcription::get_pipeline_diagnostics_command,
            commands::transcription::set_transcription_language_command,
            commands::transcription::set_transcription_prompt_command,
            commands::transcription::list_streaming_models_command,
            commands::transcription::get_streaming_model_status_command,
            commands::transcription::download_streaming_model_command,
            commands::transcription::cancel_streaming_model_download_command,
            commands::transcription::init_streaming_asr_command,
            commands::transcription::unload_streaming_asr_command,
            commands::transcription::set_asr_engine_command,
            commands::transcription::start_complete_session_command,
            commands::transcription::stop_complete_session_command,
            commands::intelligence::get_llm_providers_command,
            commands::intelligence::get_provider_health_command,
            commands::intelligence::reset_provider_health_command,
            commands::intelligence::test_llm_connection_command,
            commands::intelligence::send_llm_completion_command,
            commands::intelligence::start_llm_stream_command,
            commands::intelligence::cancel_llm_request_command,
            commands::storage::get_migration_status_command,
            commands::storage::retry_migration_command,
            commands::storage::set_provider_api_key_command,
            commands::storage::delete_provider_api_key_command,
            commands::storage::get_provider_credential_status_command,
            commands::storage::list_provider_credential_statuses_command,
            commands::storage::load_app_settings_command,
            commands::storage::save_app_settings_command,
            commands::storage::set_live_transparency_command,
            commands::storage::load_conversations_command,
            commands::storage::create_conversation_command,
            commands::storage::rename_conversation_command,
            commands::storage::delete_conversation_command,
            commands::storage::set_active_conversation_command,
            commands::storage::save_conversation_messages_command,
            commands::storage::clear_conversation_messages_command,
            commands::profile::load_profile_command,
            commands::profile::set_profile_enabled_command,
            commands::profile::save_personal_background_command,
            commands::profile::upload_resume_command,
            commands::profile::save_resume_text_command,
            commands::profile::delete_resume_command,
            commands::profile::save_job_description_meta_command,
            commands::profile::upload_job_description_command,
            commands::profile::save_job_description_text_command,
            commands::profile::delete_job_description_command,
            commands::profile::save_custom_instructions_command,
            commands::profile::add_knowledge_entry_command,
            commands::profile::upload_knowledge_document_command,
            commands::profile::update_knowledge_entry_command,
            commands::profile::delete_knowledge_entry_command,
            commands::profile::preview_profile_context_command,
            commands::windows::get_window_status_command,
            commands::windows::set_screen_privacy_command,
            commands::windows::set_always_on_top_command,
            commands::windows::set_close_to_tray_command,
            commands::windows::update_global_shortcuts_command,
            commands::windows::open_widget_window_command,
            commands::windows::hide_widget_window_command,
            commands::windows::toggle_widget_window_command,
            commands::windows::open_live_panel_command,
            commands::windows::hide_live_panel_command,
            commands::windows::toggle_live_panel_command,
            commands::windows::focus_main_window_command,
            commands::windows::start_window_drag_command,
            commands::windows::get_window_outer_position_command,
            commands::windows::set_window_outer_position_command,
            commands::windows::minimize_current_window_command,
            commands::windows::set_session_timer_command,
            commands::windows::get_overlay_session_state_command,
            commands::windows::toggle_session_capture_command,
            commands::windows::toggle_mic_capture_command,
            commands::windows::toggle_system_audio_capture_command,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application");

    // 5. Use `run_return` so `SingleInstanceGuard` drops deterministically on `main` thread
    //    AFTER irreversible `RunEvent::Exit` cleanup completes (never on `ExitRequested`).
    let exit_code = app.run_return(move |app_handle, event| {
        if matches!(event, tauri::RunEvent::Exit) {
            if exit_flag
                .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
            {
                return;
            }

            let deadline = Instant::now() + Duration::from_secs(2);
            let mig_coord = app_handle.state::<StorageState>().migration();

            // Signal BOTH shutdown workers in parallel immediately.
            if let Ok(coord) = focus_for_exit.lock() {
                coord.signal_shutdown();
            }
            mig_coord.signal_cancel();

            // Existing cleanup runs while workers wind down.
            let win_state = app_handle.state::<WindowsState>();
            windows::overlays::restore_taskbar_on_exit(app_handle);
            win_state.shutdown();
            let llm_state = app_handle.state::<IntelligenceState>();
            llm_state.cancel_all_requests();
            let state = app_handle.state::<AppState>();
            state.shutdown_for_exit();

            // Bounded channel waits sharing one 2-second deadline (no unbounded `join()`).
            // MEDIUM-1: Extract wait handles under lock and drop the mutex BEFORE blocking!
            let (focus_rx, focus_handle) = focus_for_exit
                .lock()
                .map(|c| c.take_shutdown_wait_handles())
                .unwrap_or((None, None));
            let remain = deadline.saturating_duration_since(Instant::now());
            let _ = FocusCoordinator::wait_handles_bounded(focus_rx, focus_handle, remain);
            let _ = mig_coord.wait_for_tier2_shutdown(deadline);
        }
    });

    drop(single_instance_guard);
    if exit_code != 0 {
        std::process::exit(exit_code);
    }
}
