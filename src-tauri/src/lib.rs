mod audio;
mod commands;
mod intelligence;
mod storage;
mod transcription;
mod windows;

use commands::transcription::{AppState, default_models_dir};
use intelligence::IntelligenceState;
use storage::{StorageState, default_storage_dir};
use tauri::Manager;
use tracing;
use tracing_subscriber;
use windows::overlays::is_overlay_label;
use windows::{WindowsState, setup_system_tray};

pub fn run() {
    tauri::Builder::default()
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
        .setup(|app| {
            // Initialize logging
            tracing_subscriber::fmt()
                .with_env_filter(tracing_subscriber::EnvFilter::from_env("RUST_LOG"))
                .try_init()
                .ok();

            let app_handle = app.handle();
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

            let win_state = app_handle.state::<WindowsState>();
            match setup_system_tray(app_handle) {
                Ok(()) => win_state.set_tray_available(true),
                Err(err) => {
                    win_state.set_tray_available(false);
                    tracing::warn!("Failed to initialize system tray: {}", err);
                }
            }

            let loaded_settings = app_handle
                .state::<StorageState>()
                .stores()
                .ok()
                .and_then(|stores| stores.settings.load().ok())
                .map(|res| res.settings)
                .unwrap_or_default();
            {
                let tx_state = app_handle.state::<AppState>();
                let restored_kind =
                    commands::transcription::parse_engine_kind(&loaded_settings.asr_engine);
                if let Some(kind) = restored_kind {
                    if let Ok(mut active) = tx_state.active_engine.lock() {
                        *active = kind;
                    }
                }
                if restored_kind
                    == Some(transcription::streaming_asr::AsrEngineKind::SherpaOnnxStreaming)
                {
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
            win_state.apply_startup_preferences(app_handle, &loaded_settings);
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
        .expect("error while building tauri application")
        .run(|app_handle, event| {
            if matches!(
                event,
                tauri::RunEvent::ExitRequested { .. } | tauri::RunEvent::Exit
            ) {
                let win_state = app_handle.state::<WindowsState>();
                windows::overlays::restore_taskbar_on_exit(app_handle);
                win_state.shutdown();
                let llm_state = app_handle.state::<IntelligenceState>();
                llm_state.cancel_all_requests();
                let state = app_handle.state::<AppState>();
                state.shutdown_for_exit();
            }
        });
}
