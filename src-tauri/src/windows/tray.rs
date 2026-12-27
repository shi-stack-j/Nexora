use super::overlays::{
    apply_privacy_if_requested, show_or_create_live_panel, toggle_widget_window,
};
use crate::audio::manager::AudioManager;
use crate::windows::state::WindowsState;
use serde::Serialize;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager};

pub const NAVIGATE_EVENT: &str = "app-navigate";

#[derive(Debug, Clone, Serialize)]
pub struct NavigatePayload {
    pub target: String,
}

pub fn show_and_focus_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        let win_state = app.state::<WindowsState>();
        apply_privacy_if_requested(&window, &win_state);
    }
}

pub fn toggle_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let visible = window.is_visible().unwrap_or(false);
        let minimized = window.is_minimized().unwrap_or(false);
        if visible && !minimized {
            let _ = window.hide();
        } else {
            let _ = window.unminimize();
            let _ = window.show();
            let _ = window.set_focus();
            let win_state = app.state::<WindowsState>();
            apply_privacy_if_requested(&window, &win_state);
        }
    }
}

pub fn navigate_main_window(app: &AppHandle, target: &str) {
    show_and_focus_main_window(app);
    let _ = app.emit(
        NAVIGATE_EVENT,
        NavigatePayload {
            target: target.to_string(),
        },
    );
}

fn toggle_audio_from_tray(app: &AppHandle) {
    let win_state = app.state::<WindowsState>();
    let status = AudioManager::get_status();
    if status.mic_active || status.system_audio_active {
        if let Err(err) = AudioManager::stop_all() {
            tracing::warn!(error = %err, "Tray failed to stop audio capture");
        }
        win_state.set_session_active(false);
    } else {
        let mut any_started = false;
        match AudioManager::start_microphone(None) {
            Ok(_) => any_started = true,
            Err(err) => tracing::warn!(error = %err, "Tray failed to start microphone capture"),
        }
        match AudioManager::start_system_audio(None) {
            Ok(_) => any_started = true,
            Err(err) => tracing::warn!(error = %err, "Tray failed to start system audio capture"),
        }
        win_state.set_session_active(any_started);
    }
    let _ = app.emit(
        "overlay-session-state",
        win_state.overlay_session_state(app),
    );
}

pub fn setup_system_tray(app: &AppHandle) -> Result<(), String> {
    let show_item = MenuItem::with_id(app, "tray-show", "Show Application", true, None::<&str>)
        .map_err(|e| format!("Failed to create tray item: {}", e))?;
    let widget_item = MenuItem::with_id(
        app,
        "tray-widget",
        "Toggle Floating Widget",
        true,
        None::<&str>,
    )
    .map_err(|e| format!("Failed to create tray item: {}", e))?;
    let live_item = MenuItem::with_id(app, "tray-live", "Open Live Assistance", true, None::<&str>)
        .map_err(|e| format!("Failed to create tray item: {}", e))?;
    let assistant_item =
        MenuItem::with_id(app, "tray-assistant", "Open Assistant", true, None::<&str>)
            .map_err(|e| format!("Failed to create tray item: {}", e))?;
    let transcription_item = MenuItem::with_id(
        app,
        "tray-transcription",
        "Open Transcription",
        true,
        None::<&str>,
    )
    .map_err(|e| format!("Failed to create tray item: {}", e))?;
    let sep1 = PredefinedMenuItem::separator(app)
        .map_err(|e| format!("Failed to create tray separator: {}", e))?;
    let audio_item = MenuItem::with_id(
        app,
        "tray-audio-toggle",
        "Start / Stop Audio Capture",
        true,
        None::<&str>,
    )
    .map_err(|e| format!("Failed to create tray item: {}", e))?;
    let sep2 = PredefinedMenuItem::separator(app)
        .map_err(|e| format!("Failed to create tray separator: {}", e))?;
    let quit_item = MenuItem::with_id(app, "tray-quit", "Quit Application", true, None::<&str>)
        .map_err(|e| format!("Failed to create tray item: {}", e))?;

    let menu = Menu::with_items(
        app,
        &[
            &show_item,
            &widget_item,
            &live_item,
            &assistant_item,
            &transcription_item,
            &sep1,
            &audio_item,
            &sep2,
            &quit_item,
        ],
    )
    .map_err(|e| format!("Failed to build tray menu: {}", e))?;

    let mut builder = TrayIconBuilder::with_id("main-tray")
        .menu(&menu)
        .tooltip("VeilCopilot")
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "tray-show" => show_and_focus_main_window(app),
            "tray-widget" => {
                // Spawn off the Win32 menu callback thread so WebView2 window creation never deadlocks.
                let app_handle = app.clone();
                tauri::async_runtime::spawn(async move {
                    let win_state = app_handle.state::<WindowsState>();
                    if let Err(err) = toggle_widget_window(&app_handle, &win_state) {
                        tracing::warn!(error = %err, "Failed to toggle floating widget from tray");
                    }
                    let _ = app_handle.emit(
                        "overlay-session-state",
                        win_state.overlay_session_state(&app_handle),
                    );
                });
            }
            "tray-live" => {
                let app_handle = app.clone();
                tauri::async_runtime::spawn(async move {
                    let win_state = app_handle.state::<WindowsState>();
                    if let Err(err) = show_or_create_live_panel(&app_handle, &win_state) {
                        tracing::warn!(error = %err, "Failed to open live assistance from tray");
                    }
                    let _ = app_handle.emit(
                        "overlay-session-state",
                        win_state.overlay_session_state(&app_handle),
                    );
                });
            }
            "tray-assistant" => navigate_main_window(app, "assistant"),
            "tray-transcription" => navigate_main_window(app, "transcription"),
            "tray-audio-toggle" => toggle_audio_from_tray(app),
            "tray-quit" => {
                let win_state = app.state::<WindowsState>();
                win_state.mark_explicit_quit();
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_and_focus_main_window(tray.app_handle());
            }
        });

    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }

    builder
        .build(app)
        .map_err(|e| format!("Failed to build system tray icon: {}", e))?;

    Ok(())
}
