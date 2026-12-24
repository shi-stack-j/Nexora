use serde::{Deserialize, Serialize};
use tauri::WebviewWindow;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenPrivacyStatus {
    pub supported: bool,
    pub requested: bool,
    pub applied: bool,
    pub affinity_code: Option<u32>,
    pub message: String,
    #[serde(default)]
    pub taskbar_hidden: bool,
    #[serde(default)]
    pub taskbar_message: Option<String>,
}

impl ScreenPrivacyStatus {
    pub fn initial() -> Self {
        Self {
            supported: cfg!(target_os = "windows"),
            requested: false,
            applied: false,
            affinity_code: None,
            message: if cfg!(target_os = "windows") {
                "Screen-capture exclusion is disabled.".to_string()
            } else {
                "Windows Display Affinity is only supported on Windows.".to_string()
            },
            taskbar_hidden: false,
            taskbar_message: None,
        }
    }
}

#[cfg(target_os = "windows")]
mod win32 {
    use super::ScreenPrivacyStatus;
    use std::ffi::c_void;
    use std::io;

    pub const WDA_NONE: u32 = 0x0000_0000;
    pub const WDA_EXCLUDEFROMCAPTURE: u32 = 0x0000_0011;
    const ERROR_INVALID_PARAMETER: i32 = 87;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn SetWindowDisplayAffinity(hwnd: *mut c_void, dw_affinity: u32) -> i32;
        fn GetWindowDisplayAffinity(hwnd: *mut c_void, pdw_affinity: *mut u32) -> i32;
    }

    pub fn apply_display_affinity(hwnd: *mut c_void, enable: bool) -> ScreenPrivacyStatus {
        let target = if enable {
            WDA_EXCLUDEFROMCAPTURE
        } else {
            WDA_NONE
        };

        let set_ok = unsafe { SetWindowDisplayAffinity(hwnd, target) };
        if set_ok == 0 {
            let err = io::Error::last_os_error();
            let code = err.raw_os_error();
            let supported = !(enable && code == Some(ERROR_INVALID_PARAMETER));
            let actual = read_display_affinity(hwnd);
            return ScreenPrivacyStatus {
                supported,
                requested: enable,
                applied: actual == Some(WDA_EXCLUDEFROMCAPTURE),
                affinity_code: actual,
                message: if !supported {
                    "This Windows version does not support WDA_EXCLUDEFROMCAPTURE (requires Windows 10 2004 / build 19041 or newer).".to_string()
                } else {
                    format!(
                        "SetWindowDisplayAffinity failed ({}): {}",
                        code.map(|c| c.to_string())
                            .unwrap_or_else(|| "unknown".to_string()),
                        err
                    )
                },
                taskbar_hidden: false,
                taskbar_message: None,
            };
        }

        // Always read back the actual applied affinity instead of assuming success.
        let actual = read_display_affinity(hwnd);
        let applied = actual == Some(WDA_EXCLUDEFROMCAPTURE);
        let matches_request = if enable {
            applied
        } else {
            actual == Some(WDA_NONE)
        };

        let message = if matches_request && enable {
            "WDA_EXCLUDEFROMCAPTURE is active for supported Windows capture APIs.".to_string()
        } else if matches_request && !enable {
            "Screen-capture exclusion is disabled (WDA_NONE).".to_string()
        } else {
            format!(
                "Display affinity verification mismatch (expected 0x{:X}, actual {:?}).",
                target, actual
            )
        };

        ScreenPrivacyStatus {
            supported: true,
            requested: enable,
            applied,
            affinity_code: actual,
            message,
            taskbar_hidden: false,
            taskbar_message: None,
        }
    }

    pub fn read_display_affinity(hwnd: *mut c_void) -> Option<u32> {
        let mut affinity: u32 = 0;
        let ok = unsafe { GetWindowDisplayAffinity(hwnd, &mut affinity) };
        if ok == 0 { None } else { Some(affinity) }
    }

    pub fn status_from_hwnd(hwnd: *mut c_void, requested: bool) -> ScreenPrivacyStatus {
        match read_display_affinity(hwnd) {
            Some(code) => {
                let applied = code == WDA_EXCLUDEFROMCAPTURE;
                ScreenPrivacyStatus {
                    supported: true,
                    requested,
                    applied,
                    affinity_code: Some(code),
                    message: if applied {
                        "WDA_EXCLUDEFROMCAPTURE is active for supported Windows capture APIs."
                            .to_string()
                    } else {
                        "Screen-capture exclusion is disabled (WDA_NONE).".to_string()
                    },
                    taskbar_hidden: false,
                    taskbar_message: None,
                }
            }
            None => {
                let err = io::Error::last_os_error();
                ScreenPrivacyStatus {
                    supported: false,
                    requested,
                    applied: false,
                    affinity_code: None,
                    message: format!("Could not query window display affinity: {}", err),
                    taskbar_hidden: false,
                    taskbar_message: None,
                }
            }
        }
    }

    // Native DWM transparency & rounded corners for the Live Assistant window ONLY.
    const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
    const DWMWCP_ROUND: u32 = 2;
    const DWM_BB_ENABLE: u32 = 0x0000_0001;
    const DWM_BB_BLURREGION: u32 = 0x0000_0002;
    const GWL_EXSTYLE: i32 = -20;
    const HKEY_CURRENT_USER: isize = 0x8000_0001_u32 as i32 as isize;
    const RRF_RT_REG_DWORD: u32 = 0x0000_0010;
    const WCA_ACCENT_POLICY: u32 = 19;
    const ACCENT_DISABLED: u32 = 0;

    #[repr(C)]
    struct DwmBlurBehind {
        dw_flags: u32,
        f_enable: i32,
        h_rgn_blur: *mut c_void,
        f_transition_on_maximized: i32,
    }

    #[repr(C)]
    struct AccentPolicy {
        accent_state: u32,
        accent_flags: u32,
        gradient_color: u32,
        animation_id: u32,
    }

    #[repr(C)]
    struct WindowCompositionAttribData {
        attrib: u32,
        pv_data: *mut c_void,
        cb_data: usize,
    }

    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmSetWindowAttribute(
            hwnd: *mut c_void,
            dw_attribute: u32,
            pv_attribute: *const c_void,
            cb_attribute: u32,
        ) -> i32;
        fn DwmEnableBlurBehindWindow(hwnd: *mut c_void, p_blur_behind: *const DwmBlurBehind)
        -> i32;
        fn DwmIsCompositionEnabled(pf_enabled: *mut i32) -> i32;
    }

    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn CreateRectRgn(x1: i32, y1: i32, x2: i32, y2: i32) -> *mut c_void;
        fn DeleteObject(ho: *mut c_void) -> i32;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetWindowLongW(hwnd: *mut c_void, n_index: i32) -> i32;
    }

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegGetValueW(
            hkey: isize,
            lp_sub_key: *const u16,
            lp_value: *const u16,
            dw_flags: u32,
            pdw_type: *mut u32,
            pv_data: *mut c_void,
            pcb_data: *mut u32,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleA(lp_module_name: *const u8) -> *mut c_void;
        fn GetProcAddress(h_module: *mut c_void, lp_proc_name: *const u8) -> *mut c_void;
    }

    type SetWindowCompositionAttributeFn =
        unsafe extern "system" fn(*mut c_void, *mut WindowCompositionAttribData) -> i32;

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Reads HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Themes\Personalize\EnableTransparency.
    /// Returns `Some(true)` when Windows Transparency Effects is enabled, `Some(false)` when disabled.
    pub fn read_os_transparency_enabled() -> Option<bool> {
        let subkey =
            to_wide_null("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
        let value = to_wide_null("EnableTransparency");
        let mut data: u32 = 0;
        let mut size: u32 = std::mem::size_of::<u32>() as u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                (&mut data as *mut u32).cast::<c_void>(),
                &mut size,
            )
        };
        if status == 0 { Some(data != 0) } else { None }
    }

    pub fn apply_rounded_corners(hwnd: *mut c_void) -> i32 {
        let pref = DWMWCP_ROUND;
        unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&pref as *const u32).cast::<c_void>(),
                std::mem::size_of::<u32>() as u32,
            )
        }
    }

    /// Re-asserts DWM per-pixel alpha transparency using an empty blur region,
    /// matching tao's own transparent window setup without triggering
    /// SetWindowCompositionAttribute(ACCENT_DISABLED) or DWMSBT_NONE.
    pub fn enable_dwm_alpha_behind(hwnd: *mut c_void) -> i32 {
        unsafe {
            let region = CreateRectRgn(0, 0, -1, -1);
            let bb = DwmBlurBehind {
                dw_flags: DWM_BB_ENABLE | DWM_BB_BLURREGION,
                f_enable: 1,
                h_rgn_blur: region,
                f_transition_on_maximized: 0,
            };
            let hr = DwmEnableBlurBehindWindow(hwnd, &bb);
            if !region.is_null() {
                let _ = DeleteObject(region);
            }
            hr
        }
    }

    pub fn is_dwm_composition_enabled() -> Option<bool> {
        let mut enabled: i32 = 0;
        let hr = unsafe { DwmIsCompositionEnabled(&mut enabled) };
        if hr == 0 { Some(enabled != 0) } else { None }
    }

    pub fn window_ex_style(hwnd: *mut c_void) -> u32 {
        unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 }
    }

    /// Clears a previously applied WCA_ACCENT_POLICY blur state when transitioning
    /// from NativeDwmBlur back to pure alpha transparency. Must be followed by
    /// `enable_dwm_alpha_behind(hwnd)` so DWM alpha compositing stays active.
    pub fn clear_legacy_accent_policy(hwnd: *mut c_void) -> Option<i32> {
        unsafe {
            let user32 = GetModuleHandleA(b"user32.dll\0".as_ptr());
            if user32.is_null() {
                return None;
            }
            let proc = GetProcAddress(user32, b"SetWindowCompositionAttribute\0".as_ptr());
            if proc.is_null() {
                return None;
            }
            let set_wca: SetWindowCompositionAttributeFn = std::mem::transmute(proc);
            let mut policy = AccentPolicy {
                accent_state: ACCENT_DISABLED,
                accent_flags: 0,
                gradient_color: 0,
                animation_id: 0,
            };
            let mut data = WindowCompositionAttribData {
                attrib: WCA_ACCENT_POLICY,
                pv_data: (&mut policy as *mut AccentPolicy).cast::<c_void>(),
                cb_data: std::mem::size_of::<AccentPolicy>(),
            };
            Some(set_wca(hwnd, &mut data))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveBackdropStrategy {
    /// Pure per-pixel WebView2 alpha transparency (remains genuinely see-through
    /// even when Windows "Transparency effects" is turned off).
    PureAlphaTransparent,
    /// Native Tauri DWM blur effect (only used when Windows "Transparency effects"
    /// is enabled so DWM does not substitute an opaque fallback surface).
    NativeDwmBlur,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveBackdropPlan {
    pub strategy: LiveBackdropStrategy,
    /// True only when clearing a previously applied blur accent policy on transition
    /// back to pure alpha transparency. Never true on a fresh window so tao's
    /// DwmEnableBlurBehindWindow state is never clobbered by ACCENT_DISABLED.
    pub clear_prior_blur: bool,
    /// Always re-assert tao's empty-region DwmEnableBlurBehindWindow when using
    /// pure alpha transparency.
    pub reassert_alpha_behind: bool,
    /// Only force native DWM rounded corners alongside native blur; in pure alpha
    /// mode CSS border-radius clips cleanly without a DWM dark corner backdrop.
    pub apply_dwm_rounded_corners: bool,
}

pub fn select_live_backdrop_strategy(os_transparency_enabled: bool) -> LiveBackdropStrategy {
    if os_transparency_enabled {
        LiveBackdropStrategy::NativeDwmBlur
    } else {
        LiveBackdropStrategy::PureAlphaTransparent
    }
}

pub fn plan_live_backdrop(
    os_transparency_enabled: bool,
    blur_was_active: bool,
) -> LiveBackdropPlan {
    match select_live_backdrop_strategy(os_transparency_enabled) {
        LiveBackdropStrategy::NativeDwmBlur => LiveBackdropPlan {
            strategy: LiveBackdropStrategy::NativeDwmBlur,
            clear_prior_blur: false,
            reassert_alpha_behind: false,
            apply_dwm_rounded_corners: true,
        },
        LiveBackdropStrategy::PureAlphaTransparent => LiveBackdropPlan {
            strategy: LiveBackdropStrategy::PureAlphaTransparent,
            clear_prior_blur: blur_was_active,
            reassert_alpha_behind: true,
            apply_dwm_rounded_corners: false,
        },
    }
}

#[cfg(target_os = "windows")]
static LIVE_BLUR_EFFECT_ACTIVE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub fn apply_live_glass_backdrop(window: &WebviewWindow, is_new_window: bool) {
    #[cfg(target_os = "windows")]
    {
        use std::sync::atomic::Ordering;
        use tauri::window::{Color, Effect, EffectState, EffectsBuilder};

        let label = window.label();
        let hwnd_raw = match window.hwnd() {
            Ok(h) => h.0 as *mut std::ffi::c_void,
            Err(err) => {
                tracing::warn!(window = %label, error = %err, "Failed to resolve Live Assistant HWND");
                return;
            }
        };

        // Do NOT call window.set_background_color(...) here: on Windows tao's
        // set_background_color forces InvalidateRect + UpdateWindow -> WM_ERASEBKGND,
        // which paints solid opaque RGB(0, 0, 0) via GDI FillRect (ignoring alpha).
        // wry already initializes WebView2 DefaultBackgroundColor to (0, 0, 0, 0)
        // when WebviewWindowBuilder::transparent(true) is set.
        let blur_was_active = if is_new_window {
            LIVE_BLUR_EFFECT_ACTIVE.store(false, Ordering::Release);
            false
        } else {
            LIVE_BLUR_EFFECT_ACTIVE.load(Ordering::Acquire)
        };

        let os_transparency = win32::read_os_transparency_enabled();
        let dwm_composition = win32::is_dwm_composition_enabled();
        let ex_style = win32::window_ex_style(hwnd_raw);
        let plan = plan_live_backdrop(os_transparency.unwrap_or(false), blur_was_active);

        match plan.strategy {
            LiveBackdropStrategy::NativeDwmBlur => {
                let corner_hr = if plan.apply_dwm_rounded_corners {
                    Some(win32::apply_rounded_corners(hwnd_raw))
                } else {
                    None
                };
                let fx = EffectsBuilder::new()
                    .effect(Effect::Blur)
                    .state(EffectState::Active)
                    .color(Color(0, 0, 0, 0))
                    .build();
                match window.set_effects(fx) {
                    Ok(()) => {
                        LIVE_BLUR_EFFECT_ACTIVE.store(true, Ordering::Release);
                        tracing::info!(
                            window = %label,
                            hwnd = format!("0x{:X}", hwnd_raw as usize),
                            is_new_window,
                            os_transparency = ?os_transparency,
                            dwm_composition = ?dwm_composition,
                            ex_style = format!("0x{:08X}", ex_style),
                            blur_was_active,
                            dwm_corner_hr = ?corner_hr,
                            strategy = "NativeDwmBlur",
                            "Live Assistant backdrop applied"
                        );
                    }
                    Err(err) => {
                        let clear_wca = if blur_was_active {
                            win32::clear_legacy_accent_policy(hwnd_raw)
                        } else {
                            None
                        };
                        LIVE_BLUR_EFFECT_ACTIVE.store(false, Ordering::Release);
                        let alpha_hr = win32::enable_dwm_alpha_behind(hwnd_raw);
                        tracing::warn!(
                            window = %label,
                            hwnd = format!("0x{:X}", hwnd_raw as usize),
                            error = %err,
                            clear_wca = ?clear_wca,
                            dwm_blur_behind_hr = format!("0x{:08X}", alpha_hr as u32),
                            "NativeDwmBlur failed; restored pure DWM alpha transparency"
                        );
                    }
                }
            }
            LiveBackdropStrategy::PureAlphaTransparent => {
                // Only clear WCA_ACCENT_POLICY if a prior NativeDwmBlur was active.
                // Never call set_effects(None) (which sends ACCENT_DISABLED + DWMSBT_NONE)
                // on a fresh transparent window because that strips tao's empty-region
                // DwmEnableBlurBehindWindow transparency on Windows 11.
                let clear_wca = if plan.clear_prior_blur {
                    LIVE_BLUR_EFFECT_ACTIVE.store(false, Ordering::Release);
                    win32::clear_legacy_accent_policy(hwnd_raw)
                } else {
                    None
                };
                let alpha_hr = if plan.reassert_alpha_behind {
                    Some(win32::enable_dwm_alpha_behind(hwnd_raw))
                } else {
                    None
                };
                if let Some(hr) = alpha_hr
                    && hr != 0
                {
                    tracing::warn!(
                        window = %label,
                        hwnd = format!("0x{:X}", hwnd_raw as usize),
                        dwm_blur_behind_hr = format!("0x{:08X}", hr as u32),
                        "DwmEnableBlurBehindWindow returned non-zero HRESULT"
                    );
                }
                tracing::info!(
                    window = %label,
                    hwnd = format!("0x{:X}", hwnd_raw as usize),
                    is_new_window,
                    os_transparency = ?os_transparency,
                    dwm_composition = ?dwm_composition,
                    ex_style = format!("0x{:08X}", ex_style),
                    blur_was_active,
                    clear_wca = ?clear_wca,
                    dwm_blur_behind_hr = ?alpha_hr.map(|hr| format!("0x{:08X}", hr as u32)),
                    strategy = "PureAlphaTransparent",
                    "Live Assistant pure alpha transparency preserved (skipping ACCENT_DISABLED/DWMSBT_NONE)"
                );
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (window, is_new_window);
    }
}

pub fn apply_screen_privacy(window: &WebviewWindow, enable: bool) -> ScreenPrivacyStatus {
    #[cfg(target_os = "windows")]
    {
        match window.hwnd() {
            Ok(hwnd) => win32::apply_display_affinity(hwnd.0 as *mut std::ffi::c_void, enable),
            Err(err) => ScreenPrivacyStatus {
                supported: false,
                requested: enable,
                applied: false,
                affinity_code: None,
                message: format!("Failed to resolve native HWND: {}", err),
                taskbar_hidden: false,
                taskbar_message: None,
            },
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = window;
        ScreenPrivacyStatus {
            supported: false,
            requested: enable,
            applied: false,
            affinity_code: None,
            message: "Windows Display Affinity is only supported on Windows.".to_string(),
            taskbar_hidden: false,
            taskbar_message: None,
        }
    }
}

pub fn query_screen_privacy(window: &WebviewWindow, requested: bool) -> ScreenPrivacyStatus {
    #[cfg(target_os = "windows")]
    {
        match window.hwnd() {
            Ok(hwnd) => win32::status_from_hwnd(hwnd.0 as *mut std::ffi::c_void, requested),
            Err(err) => ScreenPrivacyStatus {
                supported: false,
                requested,
                applied: false,
                affinity_code: None,
                message: format!("Failed to resolve native HWND: {}", err),
                taskbar_hidden: false,
                taskbar_message: None,
            },
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = window;
        ScreenPrivacyStatus {
            supported: false,
            requested,
            applied: false,
            affinity_code: None,
            message: "Windows Display Affinity is only supported on Windows.".to_string(),
            taskbar_hidden: false,
            taskbar_message: None,
        }
    }
}
