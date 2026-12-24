use super::overlays::{LIVE_WINDOW_LABEL, WIDGET_WINDOW_LABEL, apply_privacy_to_all_windows};
use super::privacy::{ScreenPrivacyStatus, query_screen_privacy};
use super::shortcuts::{
    ShortcutAction, ShortcutBindings, ShortcutCallback, ShortcutManager, ShortcutRegistrationStatus,
};
use super::tray::{navigate_main_window, toggle_main_window};
use crate::storage::AppSettings;
use crate::storage::files::now_epoch_ms;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Manager, WebviewWindow};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WindowRuntimeStatus {
    pub privacy: ScreenPrivacyStatus,
    pub always_on_top: bool,
    pub close_to_tray: bool,
    pub tray_available: bool,
    pub shortcuts: Vec<ShortcutRegistrationStatus>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OverlaySessionState {
    pub widget_visible: bool,
    pub live_visible: bool,
    pub session_started_at_ms: u64,
    pub close_to_tray: bool,
    pub tray_available: bool,
    pub privacy_applied: bool,
}

pub struct WindowsState {
    close_to_tray: AtomicBool,
    explicit_quit: AtomicBool,
    tray_available: AtomicBool,
    privacy_requested: AtomicBool,
    session_started_at_ms: AtomicU64,
    privacy_status: Mutex<ScreenPrivacyStatus>,
    shortcut_statuses: Mutex<Vec<ShortcutRegistrationStatus>>,
    shortcuts: ShortcutManager,
}

impl Default for WindowsState {
    fn default() -> Self {
        Self::new()
    }
}

impl WindowsState {
    pub fn new() -> Self {
        Self {
            close_to_tray: AtomicBool::new(false),
            explicit_quit: AtomicBool::new(false),
            tray_available: AtomicBool::new(false),
            privacy_requested: AtomicBool::new(false),
            session_started_at_ms: AtomicU64::new(0),
            privacy_status: Mutex::new(ScreenPrivacyStatus::initial()),
            shortcut_statuses: Mutex::new(Vec::new()),
            shortcuts: ShortcutManager::new(),
        }
    }

    pub fn set_privacy_requested(&self, requested: bool) {
        self.privacy_requested.store(requested, Ordering::SeqCst);
    }

    pub fn privacy_requested(&self) -> bool {
        self.privacy_requested.load(Ordering::SeqCst)
    }

    pub fn set_session_active(&self, active: bool) -> u64 {
        if active {
            let current = self.session_started_at_ms.load(Ordering::SeqCst);
            if current > 0 {
                return current;
            }
            let now = now_epoch_ms();
            let _ = self.session_started_at_ms.compare_exchange(
                0,
                now,
                Ordering::SeqCst,
                Ordering::SeqCst,
            );
            self.session_started_at_ms.load(Ordering::SeqCst)
        } else {
            self.session_started_at_ms.store(0, Ordering::SeqCst);
            0
        }
    }

    pub fn session_started_at_ms(&self) -> u64 {
        self.session_started_at_ms.load(Ordering::SeqCst)
    }

    pub fn overlay_session_state(&self, app: &AppHandle) -> OverlaySessionState {
        let widget_visible = app
            .get_webview_window(WIDGET_WINDOW_LABEL)
            .and_then(|w| w.is_visible().ok())
            .unwrap_or(false);
        let live_visible = app
            .get_webview_window(LIVE_WINDOW_LABEL)
            .and_then(|w| w.is_visible().ok())
            .unwrap_or(false);
        OverlaySessionState {
            widget_visible,
            live_visible,
            session_started_at_ms: self.session_started_at_ms(),
            close_to_tray: self.close_to_tray(),
            tray_available: self.tray_available(),
            privacy_applied: self.privacy_status().applied,
        }
    }

    pub fn set_close_to_tray(&self, enabled: bool) {
        self.close_to_tray.store(enabled, Ordering::SeqCst);
    }

    pub fn close_to_tray(&self) -> bool {
        self.close_to_tray.load(Ordering::SeqCst)
    }

    pub fn should_hide_on_close(&self) -> bool {
        self.tray_available.load(Ordering::SeqCst)
            && self.close_to_tray.load(Ordering::SeqCst)
            && !self.explicit_quit.load(Ordering::SeqCst)
    }

    pub fn mark_explicit_quit(&self) {
        self.explicit_quit.store(true, Ordering::SeqCst);
    }

    pub fn is_explicit_quit(&self) -> bool {
        self.explicit_quit.load(Ordering::SeqCst)
    }

    pub fn set_tray_available(&self, available: bool) {
        self.tray_available.store(available, Ordering::SeqCst);
    }

    pub fn tray_available(&self) -> bool {
        self.tray_available.load(Ordering::SeqCst)
    }

    pub fn set_privacy_status(&self, status: ScreenPrivacyStatus) {
        if let Ok(mut guard) = self.privacy_status.lock() {
            *guard = status;
        }
    }

    pub fn privacy_status(&self) -> ScreenPrivacyStatus {
        self.privacy_status
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|_| ScreenPrivacyStatus::initial())
    }

    pub fn set_shortcut_statuses(&self, statuses: Vec<ShortcutRegistrationStatus>) {
        if let Ok(mut guard) = self.shortcut_statuses.lock() {
            *guard = statuses;
        }
    }

    pub fn shortcut_statuses(&self) -> Vec<ShortcutRegistrationStatus> {
        self.shortcut_statuses
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn apply_shortcuts(
        &self,
        app: &AppHandle,
        bindings: &ShortcutBindings,
    ) -> Result<Vec<ShortcutRegistrationStatus>, String> {
        let app_handle = app.clone();
        let cb: ShortcutCallback = Arc::new(move |action| match action {
            ShortcutAction::ToggleWindow => toggle_main_window(&app_handle),
            ShortcutAction::OpenAssistant => navigate_main_window(&app_handle, "assistant"),
            ShortcutAction::OpenTranscription => navigate_main_window(&app_handle, "transcription"),
        });

        let statuses = self.shortcuts.apply(bindings, cb)?;
        self.set_shortcut_statuses(statuses.clone());
        Ok(statuses)
    }

    pub fn runtime_status(
        &self,
        window: &WebviewWindow,
        requested_privacy: bool,
    ) -> WindowRuntimeStatus {
        let mut privacy = query_screen_privacy(window, requested_privacy);
        let prev = self.privacy_status();
        privacy.taskbar_hidden = prev.taskbar_hidden && privacy.applied;
        privacy.taskbar_message = prev.taskbar_message;
        self.set_privacy_status(privacy.clone());
        let always_on_top = window.is_always_on_top().unwrap_or(false);
        WindowRuntimeStatus {
            privacy,
            always_on_top,
            close_to_tray: self.close_to_tray(),
            tray_available: self.tray_available(),
            shortcuts: self.shortcut_statuses(),
        }
    }

    pub fn apply_startup_preferences(&self, app: &AppHandle, settings: &AppSettings) {
        self.set_close_to_tray(settings.close_to_tray);
        self.set_privacy_requested(settings.exclude_from_capture);

        let privacy = apply_privacy_to_all_windows(app, settings.exclude_from_capture);
        self.set_privacy_status(privacy);

        if let Some(window) = app.get_webview_window("main") {
            if let Err(err) = window.set_always_on_top(settings.always_on_top) {
                tracing::warn!(error = %err, "Failed to restore always-on-top state on startup");
            }
        }

        let bindings = ShortcutBindings {
            toggle_window: settings.shortcut_toggle_window.clone(),
            open_assistant: settings.shortcut_open_assistant.clone(),
            open_transcription: settings.shortcut_open_transcription.clone(),
        };
        if let Err(err) = self.apply_shortcuts(app, &bindings) {
            tracing::warn!(error = %err, "Failed to register startup global shortcuts");
        }
    }

    pub fn shutdown(&self) {
        self.shortcuts.shutdown();
    }
}
