use super::privacy::ScreenPrivacyStatus;
use super::shortcuts::{
    DEFAULT_SHORTCUT_OPEN_ASSISTANT, DEFAULT_SHORTCUT_OPEN_TRANSCRIPTION,
    DEFAULT_SHORTCUT_TOGGLE_WINDOW, ShortcutBindings, parse_shortcut, validate_bindings,
};
use super::state::WindowsState;
use crate::storage::AppSettings;
use crate::storage::settings::SettingsStore;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let id = DIR_COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "ai-desktop-copilot-win-test-{}-{}-{}",
            tag,
            std::process::id(),
            id
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn test_shortcut_parsing_and_normalization() {
    let p = parse_shortcut("  ctrl + shift + space ").unwrap();
    assert_eq!(p.normalized, "Ctrl+Shift+Space");
    assert_eq!(p.vk, 0x20);

    let p2 = parse_shortcut("ALT+f4").unwrap();
    assert_eq!(p2.normalized, "Alt+F4");
    assert_eq!(p2.vk, 0x73);

    let p3 = parse_shortcut("Control+Alt+a").unwrap();
    assert_eq!(p3.normalized, "Ctrl+Alt+A");
    assert_eq!(p3.vk, b'A' as u32);

    // Reject empty, bare typing keys, Shift-only, duplicate modifiers, missing key, unknown key.
    assert!(parse_shortcut("").is_err());
    assert!(parse_shortcut("A").is_err());
    assert!(parse_shortcut("Shift+Space").is_err());
    assert!(parse_shortcut("Ctrl+Ctrl+A").is_err());
    assert!(parse_shortcut("Ctrl+Shift").is_err());
    assert!(parse_shortcut("Ctrl+UnknownKey").is_err());
    assert!(parse_shortcut("Ctrl+A+B").is_err());
}

#[test]
fn test_shortcut_bindings_conflict_detection() {
    let defaults = ShortcutBindings::default();
    let parsed = validate_bindings(&defaults).unwrap();
    assert_eq!(parsed.len(), 3);

    let mut dup = ShortcutBindings::default();
    dup.open_assistant = "control + shift + space".to_string();
    let err = validate_bindings(&dup).unwrap_err();
    assert!(err.contains("Duplicate shortcut"));
    assert!(err.contains("Ctrl+Shift+Space"));

    let mut invalid = ShortcutBindings::default();
    invalid.open_transcription = "T".to_string();
    assert!(validate_bindings(&invalid).is_err());
}

#[test]
fn test_windows_state_close_to_tray_and_explicit_quit() {
    let state = WindowsState::new();
    assert!(!state.should_hide_on_close());

    // Without tray available, close-to-tray must not trap the user without a window.
    state.set_close_to_tray(true);
    assert!(!state.should_hide_on_close());

    // With tray available and close-to-tray enabled, hide on close.
    state.set_tray_available(true);
    assert!(state.should_hide_on_close());

    // Explicit Quit overrides close-to-tray so shutdown proceeds cleanly.
    state.mark_explicit_quit();
    assert!(!state.should_hide_on_close());

    // Clean shutdown without spawned worker is a safe no-op.
    state.shutdown();
}

#[test]
fn test_privacy_initial_status_never_falsely_enabled() {
    let status = ScreenPrivacyStatus::initial();
    assert!(!status.applied);
    assert!(!status.requested);
    assert!(!status.taskbar_hidden);

    // Backward-compatibility check when older payloads omit taskbar fields.
    let legacy: ScreenPrivacyStatus = serde_json::from_str(
        r#"{"supported":true,"requested":true,"applied":true,"affinity_code":17,"message":"ok"}"#,
    )
    .unwrap();
    assert!(legacy.applied);
    assert!(!legacy.taskbar_hidden);
    assert!(legacy.taskbar_message.is_none());
}

#[test]
fn test_taskbar_privacy_policy_and_restoration() {
    use super::overlays::{
        LIVE_WINDOW_LABEL, MAIN_WINDOW_LABEL, WIDGET_WINDOW_LABEL, desired_skip_taskbar,
    };

    // Privacy disabled: main and live show normal taskbar buttons; compact widget stays hidden.
    assert!(!desired_skip_taskbar(MAIN_WINDOW_LABEL, false));
    assert!(!desired_skip_taskbar(LIVE_WINDOW_LABEL, false));
    assert!(desired_skip_taskbar(WIDGET_WINDOW_LABEL, false));

    // Privacy enabled: all three windows omit taskbar buttons.
    assert!(desired_skip_taskbar(MAIN_WINDOW_LABEL, true));
    assert!(desired_skip_taskbar(LIVE_WINDOW_LABEL, true));
    assert!(desired_skip_taskbar(WIDGET_WINDOW_LABEL, true));
}

#[test]
fn test_live_backdrop_strategy_respects_os_transparency_setting() {
    use super::privacy::{LiveBackdropStrategy, plan_live_backdrop, select_live_backdrop_strategy};

    // When Windows "Transparency effects" is OFF, avoid DWM blur fallback slabs.
    assert_eq!(
        select_live_backdrop_strategy(false),
        LiveBackdropStrategy::PureAlphaTransparent
    );
    // When enabled, use native Tauri DWM blur effect.
    assert_eq!(
        select_live_backdrop_strategy(true),
        LiveBackdropStrategy::NativeDwmBlur
    );

    // Fresh window with OS transparency OFF must NOT call ACCENT_DISABLED/DWMSBT_NONE,
    // and must re-assert empty-region DwmEnableBlurBehindWindow without DWM rounded corners.
    let fresh_off = plan_live_backdrop(false, false);
    assert_eq!(
        fresh_off.strategy,
        LiveBackdropStrategy::PureAlphaTransparent
    );
    assert!(!fresh_off.clear_prior_blur);
    assert!(fresh_off.reassert_alpha_behind);
    assert!(!fresh_off.apply_dwm_rounded_corners);

    // Transitioning from NativeDwmBlur ON -> OFF must clear prior blur AND re-assert alpha.
    let transition_off = plan_live_backdrop(false, true);
    assert_eq!(
        transition_off.strategy,
        LiveBackdropStrategy::PureAlphaTransparent
    );
    assert!(transition_off.clear_prior_blur);
    assert!(transition_off.reassert_alpha_behind);
    assert!(!transition_off.apply_dwm_rounded_corners);

    // OS transparency ON enables native blur + rounded corners without clearing prior blur.
    let on = plan_live_backdrop(true, false);
    assert_eq!(on.strategy, LiveBackdropStrategy::NativeDwmBlur);
    assert!(!on.clear_prior_blur);
    assert!(!on.reassert_alpha_behind);
    assert!(on.apply_dwm_rounded_corners);
}

#[test]
fn test_privacy_window_and_shortcut_settings_persistence() {
    let dir = TempDir::new("settings");
    let store = SettingsStore::new(dir.0.clone());

    let mut settings = AppSettings::default();
    assert!(!settings.exclude_from_capture);
    assert!(!settings.always_on_top);
    assert!(!settings.close_to_tray);
    assert_eq!(
        settings.shortcut_toggle_window,
        DEFAULT_SHORTCUT_TOGGLE_WINDOW
    );
    assert_eq!(
        settings.shortcut_open_assistant,
        DEFAULT_SHORTCUT_OPEN_ASSISTANT
    );
    assert_eq!(
        settings.shortcut_open_transcription,
        DEFAULT_SHORTCUT_OPEN_TRANSCRIPTION
    );

    settings.exclude_from_capture = true;
    settings.always_on_top = true;
    settings.close_to_tray = true;
    settings.shortcut_toggle_window = "Ctrl+Alt+Space".to_string();
    settings.shortcut_open_assistant = "Ctrl+Alt+1".to_string();
    settings.shortcut_open_transcription = "Ctrl+Alt+2".to_string();

    let saved = store.save(settings).unwrap();
    let reloaded = SettingsStore::new(dir.0.clone()).load().unwrap().settings;
    assert_eq!(reloaded, saved);
    assert!(reloaded.exclude_from_capture);
    assert!(reloaded.always_on_top);
    assert!(reloaded.close_to_tray);
    assert_eq!(reloaded.shortcut_toggle_window, "Ctrl+Alt+Space");

    // Verify backward compatibility with older settings.json missing the new fields.
    fs::write(
        store.path(),
        r#"{"version":1,"provider":"freellmapi","theme":"light"}"#,
    )
    .unwrap();
    let migrated = SettingsStore::new(dir.0.clone()).load().unwrap();
    assert!(!migrated.recovered_from_corruption);
    assert_eq!(migrated.settings.theme, "light");
    assert!(!migrated.settings.exclude_from_capture);
    assert_eq!(
        migrated.settings.shortcut_toggle_window,
        DEFAULT_SHORTCUT_TOGGLE_WINDOW
    );
}

#[test]
fn test_overlay_labels_privacy_flag_and_session_timer() {
    use super::overlays::{
        LIVE_WINDOW_LABEL, MAIN_WINDOW_LABEL, WIDGET_WINDOW_LABEL, is_overlay_label,
    };

    assert!(is_overlay_label(WIDGET_WINDOW_LABEL));
    assert!(is_overlay_label(LIVE_WINDOW_LABEL));
    assert!(!is_overlay_label(MAIN_WINDOW_LABEL));

    let state = WindowsState::new();
    assert!(!state.privacy_requested());
    state.set_privacy_requested(true);
    assert!(state.privacy_requested());

    assert_eq!(state.session_started_at_ms(), 0);
    let started = state.set_session_active(true);
    assert!(started > 0);
    // Repeated active call preserves original start timestamp for consistent cross-window timer.
    assert_eq!(state.set_session_active(true), started);
    assert_eq!(state.set_session_active(false), 0);
    assert_eq!(state.session_started_at_ms(), 0);
}
