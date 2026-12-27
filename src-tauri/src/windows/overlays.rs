use super::privacy::{ScreenPrivacyStatus, apply_live_glass_backdrop, apply_screen_privacy};
use super::state::WindowsState;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

pub const MAIN_WINDOW_LABEL: &str = "main";
pub const WIDGET_WINDOW_LABEL: &str = "widget";
pub const LIVE_WINDOW_LABEL: &str = "live";

pub const OVERLAY_LABELS: &[&str] = &[WIDGET_WINDOW_LABEL, LIVE_WINDOW_LABEL];
pub const ALL_WINDOW_LABELS: &[&str] = &[MAIN_WINDOW_LABEL, WIDGET_WINDOW_LABEL, LIVE_WINDOW_LABEL];

// Padded dimensions so CSS rounded corners + soft drop shadow never clip against HWND edges.
pub const WIDGET_WIDTH: f64 = 488.0;
pub const WIDGET_HEIGHT: f64 = 104.0;
pub const LIVE_WIDTH: f64 = 560.0;
pub const LIVE_HEIGHT: f64 = 700.0;

/// Pure taskbar-visibility policy shared across privacy toggles, window creation,
/// show/restore, and shutdown. The compact Floating Widget always omits a taskbar
/// button; Main Dashboard and Live Assistance hide their taskbar buttons ONLY
/// while screen-capture privacy mode is enabled.
pub fn desired_skip_taskbar(label: &str, privacy_enabled: bool) -> bool {
    if label == WIDGET_WINDOW_LABEL {
        return true;
    }
    privacy_enabled
}

fn apply_taskbar_privacy(window: &WebviewWindow, skip: bool) -> Result<(), String> {
    window.set_skip_taskbar(skip).map_err(|e| {
        format!(
            "Failed to update taskbar visibility for '{}': {}",
            window.label(),
            e
        )
    })
}

pub fn restore_taskbar_on_exit(app: &AppHandle) {
    for label in [MAIN_WINDOW_LABEL, LIVE_WINDOW_LABEL] {
        if let Some(window) = app.get_webview_window(label) {
            let _ = apply_taskbar_privacy(&window, false);
        }
    }
}

pub fn apply_privacy_to_all_windows(app: &AppHandle, enable: bool) -> ScreenPrivacyStatus {
    let mut main_status: Option<ScreenPrivacyStatus> = None;
    let mut taskbar_errors: Vec<String> = Vec::new();
    let mut taskbar_updated_any = false;

    for label in ALL_WINDOW_LABELS {
        if let Some(window) = app.get_webview_window(label) {
            let status = apply_screen_privacy(&window, enable);
            let skip = desired_skip_taskbar(label, enable);
            match apply_taskbar_privacy(&window, skip) {
                Ok(()) => {
                    if *label != WIDGET_WINDOW_LABEL {
                        taskbar_updated_any = true;
                    }
                }
                Err(err) => {
                    tracing::warn!(window = %label, error = %err, "Failed to update taskbar privacy");
                    taskbar_errors.push(err);
                }
            }
            if *label == MAIN_WINDOW_LABEL {
                main_status = Some(status);
            } else if enable && !status.applied {
                tracing::warn!(
                    window = %label,
                    message = %status.message,
                    "Failed to apply screen-capture exclusion to overlay window"
                );
            }
        }
    }

    let mut result = main_status.unwrap_or_else(ScreenPrivacyStatus::initial);
    if !taskbar_errors.is_empty() {
        result.taskbar_hidden = false;
        result.taskbar_message = Some(taskbar_errors.join(" | "));
    } else if enable && taskbar_updated_any {
        result.taskbar_hidden = true;
        result.taskbar_message =
            Some("Taskbar buttons hidden via Windows ITaskbarList::DeleteTab.".to_string());
    } else {
        result.taskbar_hidden = false;
        result.taskbar_message = Some("Normal taskbar visibility active.".to_string());
    }
    result
}

pub(crate) fn apply_privacy_if_requested(window: &WebviewWindow, win_state: &WindowsState) {
    let privacy_on = win_state.privacy_requested();
    if privacy_on {
        let status = apply_screen_privacy(window, true);
        if !status.applied {
            tracing::warn!(
                window = %window.label(),
                message = %status.message,
                "Could not apply screen-capture exclusion to window"
            );
        }
    }
    // Always re-sync taskbar state after show()/unminimize()/build() because Explorer
    // may re-add a taskbar button when a window becomes visible on Windows.
    let skip = desired_skip_taskbar(window.label(), privacy_on);
    if let Err(err) = apply_taskbar_privacy(window, skip) {
        tracing::warn!(
            window = %window.label(),
            error = %err,
            "Failed to sync taskbar privacy state"
        );
    }
}

pub fn show_or_create_widget(app: &AppHandle, win_state: &WindowsState) -> Result<(), String> {
    if let Some(existing) = app.get_webview_window(WIDGET_WINDOW_LABEL) {
        let _ = existing.unminimize();
        let _ = existing.show();
        let _ = existing.set_always_on_top(true);
        let _ = existing.set_focus();
        apply_privacy_if_requested(&existing, win_state);
        return Ok(());
    }

    let window = WebviewWindowBuilder::new(
        app,
        WIDGET_WINDOW_LABEL,
        WebviewUrl::App("index.html?window=widget".into()),
    )
    .title("VeilCopilot Widget")
    .inner_size(WIDGET_WIDTH, WIDGET_HEIGHT)
    .min_inner_size(420.0, 62.0)
    .resizable(false)
    .decorations(false)
    .transparent(true)
    .background_color(tauri::window::Color(0, 0, 0, 0))
    .always_on_top(true)
    .skip_taskbar(true)
    .shadow(false)
    .build()
    .map_err(|e| format!("Failed to create floating widget window: {}", e))?;

    // Place near the top center of the primary monitor when available.
    if let Ok(Some(monitor)) = window.primary_monitor() {
        let size = monitor.size();
        let scale = monitor.scale_factor();
        let win_w = (WIDGET_WIDTH * scale) as i32;
        let x = ((size.width as i32) - win_w) / 2;
        let y = (20.0 * scale) as i32;
        let _ = window.set_position(tauri::PhysicalPosition::new(x.max(0), y.max(0)));
    }

    apply_privacy_if_requested(&window, win_state);
    Ok(())
}

pub fn show_or_create_live_panel(app: &AppHandle, win_state: &WindowsState) -> Result<(), String> {
    if let Some(existing) = app.get_webview_window(LIVE_WINDOW_LABEL) {
        let _ = existing.unminimize();
        let _ = existing.show();
        let _ = existing.set_always_on_top(true);
        let _ = existing.set_focus();
        apply_live_glass_backdrop(&existing, false);
        apply_privacy_if_requested(&existing, win_state);
        return Ok(());
    }

    let window = WebviewWindowBuilder::new(
        app,
        LIVE_WINDOW_LABEL,
        WebviewUrl::App("index.html?window=live".into()),
    )
    .title("Live Assistance — VeilCopilot")
    .inner_size(LIVE_WIDTH, LIVE_HEIGHT)
    .min_inner_size(420.0, 480.0)
    .resizable(true)
    .decorations(false)
    .transparent(true)
    .background_color(tauri::window::Color(0, 0, 0, 0))
    .always_on_top(true)
    .skip_taskbar(desired_skip_taskbar(
        LIVE_WINDOW_LABEL,
        win_state.privacy_requested(),
    ))
    .shadow(false)
    .build()
    .map_err(|e| format!("Failed to create live assistance window: {}", e))?;

    // Apply native Windows backdrop strictly to the Live Assistance window.
    apply_live_glass_backdrop(&window, true);

    // Position cleanly below the floating widget on the primary monitor when available.
    if let Ok(Some(monitor)) = window.primary_monitor() {
        let size = monitor.size();
        let scale = monitor.scale_factor();
        let win_w = (LIVE_WIDTH * scale) as i32;
        let x = ((size.width as i32) - win_w) / 2;
        let y = ((WIDGET_HEIGHT + 28.0) * scale) as i32;
        let _ = window.set_position(tauri::PhysicalPosition::new(x.max(0), y.max(0)));
    } else {
        let _ = window.center();
    }

    apply_privacy_if_requested(&window, win_state);
    Ok(())
}

pub fn hide_overlay_window(app: &AppHandle, label: &str) -> bool {
    if let Some(window) = app.get_webview_window(label) {
        let _ = window.hide();
        true
    } else {
        false
    }
}

pub fn toggle_widget_window(app: &AppHandle, win_state: &WindowsState) -> Result<bool, String> {
    if let Some(window) = app.get_webview_window(WIDGET_WINDOW_LABEL) {
        let visible = window.is_visible().unwrap_or(false);
        let minimized = window.is_minimized().unwrap_or(false);
        if visible && !minimized {
            let _ = window.hide();
            return Ok(false);
        }
    }
    show_or_create_widget(app, win_state)?;
    Ok(true)
}

pub fn toggle_live_panel(app: &AppHandle, win_state: &WindowsState) -> Result<bool, String> {
    if let Some(window) = app.get_webview_window(LIVE_WINDOW_LABEL) {
        let visible = window.is_visible().unwrap_or(false);
        let minimized = window.is_minimized().unwrap_or(false);
        if visible && !minimized {
            let _ = window.hide();
            return Ok(false);
        }
    }
    show_or_create_live_panel(app, win_state)?;
    Ok(true)
}

pub fn is_overlay_label(label: &str) -> bool {
    OVERLAY_LABELS.contains(&label)
}
