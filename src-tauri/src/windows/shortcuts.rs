use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;

pub const DEFAULT_SHORTCUT_TOGGLE_WINDOW: &str = "Ctrl+Shift+Space";
pub const DEFAULT_SHORTCUT_OPEN_ASSISTANT: &str = "Ctrl+Shift+A";
pub const DEFAULT_SHORTCUT_OPEN_TRANSCRIPTION: &str = "Ctrl+Shift+T";

const MOD_ALT: u32 = 0x0001;
const MOD_CONTROL: u32 = 0x0002;
const MOD_SHIFT: u32 = 0x0004;
const MOD_WIN: u32 = 0x0008;
const MOD_NOREPEAT: u32 = 0x4000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShortcutAction {
    ToggleWindow,
    OpenAssistant,
    OpenTranscription,
}

impl ShortcutAction {
    pub fn id(self) -> i32 {
        match self {
            ShortcutAction::ToggleWindow => 1,
            ShortcutAction::OpenAssistant => 2,
            ShortcutAction::OpenTranscription => 3,
        }
    }

    pub fn from_id(id: i32) -> Option<Self> {
        match id {
            1 => Some(ShortcutAction::ToggleWindow),
            2 => Some(ShortcutAction::OpenAssistant),
            3 => Some(ShortcutAction::OpenTranscription),
            _ => None,
        }
    }

    pub fn key_name(self) -> &'static str {
        match self {
            ShortcutAction::ToggleWindow => "toggle_window",
            ShortcutAction::OpenAssistant => "open_assistant",
            ShortcutAction::OpenTranscription => "open_transcription",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShortcutBindings {
    pub toggle_window: String,
    pub open_assistant: String,
    pub open_transcription: String,
}

impl Default for ShortcutBindings {
    fn default() -> Self {
        Self {
            toggle_window: DEFAULT_SHORTCUT_TOGGLE_WINDOW.to_string(),
            open_assistant: DEFAULT_SHORTCUT_OPEN_ASSISTANT.to_string(),
            open_transcription: DEFAULT_SHORTCUT_OPEN_TRANSCRIPTION.to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedShortcut {
    pub modifiers: u32,
    pub vk: u32,
    pub normalized: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShortcutRegistrationStatus {
    pub action: String,
    pub shortcut: String,
    pub registered: bool,
    pub error: Option<String>,
}

/// Parses and validates a global hotkey combination.
/// Requires at least one primary modifier (`Ctrl`, `Alt`, or `Win`) so normal
/// typing inside text inputs can never be intercepted globally.
pub fn parse_shortcut(raw: &str) -> Result<ParsedShortcut, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Shortcut must not be empty.".to_string());
    }

    let mut has_ctrl = false;
    let mut has_shift = false;
    let mut has_alt = false;
    let mut has_win = false;
    let mut key_token: Option<String> = None;

    for part in trimmed.split('+') {
        let token = part.trim();
        if token.is_empty() {
            return Err(format!("Invalid shortcut syntax: '{}'.", raw));
        }
        match token.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => {
                if has_ctrl {
                    return Err("Duplicate 'Ctrl' modifier in shortcut.".to_string());
                }
                has_ctrl = true;
            }
            "shift" => {
                if has_shift {
                    return Err("Duplicate 'Shift' modifier in shortcut.".to_string());
                }
                has_shift = true;
            }
            "alt" => {
                if has_alt {
                    return Err("Duplicate 'Alt' modifier in shortcut.".to_string());
                }
                has_alt = true;
            }
            "win" | "super" | "meta" => {
                if has_win {
                    return Err("Duplicate 'Win' modifier in shortcut.".to_string());
                }
                has_win = true;
            }
            _ => {
                if key_token.is_some() {
                    return Err(format!(
                        "Shortcut '{}' must contain exactly one non-modifier key.",
                        raw
                    ));
                }
                key_token = Some(token.to_string());
            }
        }
    }

    let Some(key_raw) = key_token else {
        return Err(format!("Shortcut '{}' is missing a main key.", raw));
    };

    if !(has_ctrl || has_alt || has_win) {
        return Err(
            "Global shortcuts must include Ctrl, Alt, or Win to avoid interfering with typing."
                .to_string(),
        );
    }

    let (vk, key_label) = parse_virtual_key(&key_raw)?;

    let mut modifiers = MOD_NOREPEAT;
    let mut parts = Vec::new();
    if has_ctrl {
        modifiers |= MOD_CONTROL;
        parts.push("Ctrl".to_string());
    }
    if has_alt {
        modifiers |= MOD_ALT;
        parts.push("Alt".to_string());
    }
    if has_shift {
        modifiers |= MOD_SHIFT;
        parts.push("Shift".to_string());
    }
    if has_win {
        modifiers |= MOD_WIN;
        parts.push("Win".to_string());
    }
    parts.push(key_label);

    Ok(ParsedShortcut {
        modifiers,
        vk,
        normalized: parts.join("+"),
    })
}

fn parse_virtual_key(token: &str) -> Result<(u32, String), String> {
    let lower = token.to_ascii_lowercase();
    if lower.len() == 1 {
        let ch = lower.as_bytes()[0];
        if ch.is_ascii_alphabetic() {
            let upper = (ch as char).to_ascii_uppercase();
            return Ok((upper as u32, upper.to_string()));
        }
        if ch.is_ascii_digit() {
            let digit = ch as char;
            return Ok((digit as u32, digit.to_string()));
        }
    }

    if let Some(rest) = lower.strip_prefix('f') {
        if let Ok(num) = rest.parse::<u32>() {
            if (1..=12).contains(&num) {
                return Ok((0x70 + (num - 1), format!("F{}", num)));
            }
        }
    }

    match lower.as_str() {
        "space" => Ok((0x20, "Space".to_string())),
        "enter" | "return" => Ok((0x0D, "Enter".to_string())),
        "tab" => Ok((0x09, "Tab".to_string())),
        "esc" | "escape" => Ok((0x1B, "Esc".to_string())),
        "left" => Ok((0x25, "Left".to_string())),
        "up" => Ok((0x26, "Up".to_string())),
        "right" => Ok((0x27, "Right".to_string())),
        "down" => Ok((0x28, "Down".to_string())),
        "home" => Ok((0x24, "Home".to_string())),
        "end" => Ok((0x23, "End".to_string())),
        "pageup" | "pgup" => Ok((0x21, "PageUp".to_string())),
        "pagedown" | "pgdn" => Ok((0x22, "PageDown".to_string())),
        _ => Err(format!("Unsupported shortcut key: '{}'.", token)),
    }
}

/// Validates all three bindings and rejects duplicate combinations.
pub fn validate_bindings(
    bindings: &ShortcutBindings,
) -> Result<Vec<(ShortcutAction, ParsedShortcut)>, String> {
    let entries = [
        (ShortcutAction::ToggleWindow, &bindings.toggle_window),
        (ShortcutAction::OpenAssistant, &bindings.open_assistant),
        (
            ShortcutAction::OpenTranscription,
            &bindings.open_transcription,
        ),
    ];

    let mut seen = HashSet::new();
    let mut parsed_out = Vec::with_capacity(entries.len());

    for (action, raw) in entries {
        let parsed = parse_shortcut(raw)
            .map_err(|e| format!("Invalid '{}' shortcut: {}", action.key_name(), e))?;
        if !seen.insert(parsed.normalized.clone()) {
            return Err(format!(
                "Duplicate shortcut '{}' assigned to multiple actions.",
                parsed.normalized
            ));
        }
        parsed_out.push((action, parsed));
    }

    Ok(parsed_out)
}

pub type ShortcutCallback = Arc<dyn Fn(ShortcutAction) + Send + Sync + 'static>;

enum WorkerCommand {
    Apply {
        entries: Vec<(ShortcutAction, ParsedShortcut)>,
        reply: mpsc::SyncSender<Vec<ShortcutRegistrationStatus>>,
    },
    Shutdown,
}

struct WorkerHandle {
    thread_id: u32,
    tx: mpsc::Sender<WorkerCommand>,
    join: Option<JoinHandle<()>>,
}

pub struct ShortcutManager {
    worker: Mutex<Option<WorkerHandle>>,
}

impl Default for ShortcutManager {
    fn default() -> Self {
        Self::new()
    }
}

impl ShortcutManager {
    pub fn new() -> Self {
        Self {
            worker: Mutex::new(None),
        }
    }

    pub fn apply(
        &self,
        bindings: &ShortcutBindings,
        on_trigger: ShortcutCallback,
    ) -> Result<Vec<ShortcutRegistrationStatus>, String> {
        let entries = validate_bindings(bindings)?;

        #[cfg(target_os = "windows")]
        {
            let mut guard = self
                .worker
                .lock()
                .map_err(|_| "Shortcut manager lock poisoned.".to_string())?;
            if guard.is_none() {
                *guard = Some(win32::spawn_worker(on_trigger)?);
            }
            let worker = guard
                .as_ref()
                .ok_or_else(|| "Failed to initialize shortcut worker.".to_string())?;
            let (reply_tx, reply_rx) = mpsc::sync_channel(1);
            worker
                .tx
                .send(WorkerCommand::Apply {
                    entries,
                    reply: reply_tx,
                })
                .map_err(|_| "Global shortcut worker is no longer running.".to_string())?;
            win32::wake_thread(worker.thread_id);
            reply_rx
                .recv()
                .map_err(|_| "Global shortcut worker failed to reply.".to_string())
        }

        #[cfg(not(target_os = "windows"))]
        {
            let _ = on_trigger;
            Ok(entries
                .into_iter()
                .map(|(action, parsed)| ShortcutRegistrationStatus {
                    action: action.key_name().to_string(),
                    shortcut: parsed.normalized,
                    registered: false,
                    error: Some("Global shortcuts are only supported on Windows.".to_string()),
                })
                .collect())
        }
    }

    pub fn shutdown(&self) {
        let taken = self.worker.lock().ok().and_then(|mut g| g.take());
        if let Some(mut handle) = taken {
            let _ = handle.tx.send(WorkerCommand::Shutdown);
            #[cfg(target_os = "windows")]
            win32::wake_thread(handle.thread_id);
            if let Some(join) = handle.join.take() {
                let _ = join.join();
            }
        }
    }
}

impl Drop for ShortcutManager {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(target_os = "windows")]
mod win32 {
    use super::{
        ParsedShortcut, ShortcutAction, ShortcutCallback, ShortcutRegistrationStatus,
        WorkerCommand, WorkerHandle,
    };
    use std::ffi::c_void;
    use std::io;
    use std::ptr;
    use std::sync::mpsc;
    use std::thread;

    const WM_HOTKEY: u32 = 0x0312;
    const WM_QUIT: u32 = 0x0012;
    const WM_APP_CMD: u32 = 0x8001;
    const PM_NOREMOVE: u32 = 0x0000;
    const ERROR_HOTKEY_ALREADY_REGISTERED: i32 = 1409;

    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    struct Msg {
        hwnd: *mut c_void,
        message: u32,
        w_param: usize,
        l_param: isize,
        time: u32,
        pt: Point,
        l_private: u32,
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn RegisterHotKey(hwnd: *mut c_void, id: i32, fs_modifiers: u32, vk: u32) -> i32;
        fn UnregisterHotKey(hwnd: *mut c_void, id: i32) -> i32;
        fn PeekMessageW(
            lp_msg: *mut Msg,
            hwnd: *mut c_void,
            w_msg_filter_min: u32,
            w_msg_filter_max: u32,
            w_remove_msg: u32,
        ) -> i32;
        fn GetMessageW(
            lp_msg: *mut Msg,
            hwnd: *mut c_void,
            w_msg_filter_min: u32,
            w_msg_filter_max: u32,
        ) -> i32;
        fn PostThreadMessageW(id_thread: u32, msg: u32, w_param: usize, l_param: isize) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThreadId() -> u32;
    }

    pub fn wake_thread(thread_id: u32) {
        unsafe {
            let _ = PostThreadMessageW(thread_id, WM_APP_CMD, 0, 0);
        }
    }

    fn unregister_all(ids: &mut Vec<i32>) {
        for id in ids.drain(..) {
            unsafe {
                let _ = UnregisterHotKey(ptr::null_mut(), id);
            }
        }
    }

    fn apply_hotkeys(
        entries: Vec<(ShortcutAction, ParsedShortcut)>,
        active_ids: &mut Vec<i32>,
    ) -> Vec<ShortcutRegistrationStatus> {
        // Always unregister previous hotkeys first so replacements never leak or self-conflict.
        unregister_all(active_ids);

        let mut statuses = Vec::with_capacity(entries.len());
        for (action, parsed) in entries {
            let id = action.id();
            let ok = unsafe { RegisterHotKey(ptr::null_mut(), id, parsed.modifiers, parsed.vk) };
            if ok != 0 {
                active_ids.push(id);
                statuses.push(ShortcutRegistrationStatus {
                    action: action.key_name().to_string(),
                    shortcut: parsed.normalized,
                    registered: true,
                    error: None,
                });
            } else {
                let err = io::Error::last_os_error();
                let msg = if err.raw_os_error() == Some(ERROR_HOTKEY_ALREADY_REGISTERED) {
                    format!(
                        "Shortcut '{}' is already registered by another application.",
                        parsed.normalized
                    )
                } else {
                    format!("Failed to register '{}': {}", parsed.normalized, err)
                };
                statuses.push(ShortcutRegistrationStatus {
                    action: action.key_name().to_string(),
                    shortcut: parsed.normalized,
                    registered: false,
                    error: Some(msg),
                });
            }
        }
        statuses
    }

    pub fn spawn_worker(on_trigger: ShortcutCallback) -> Result<WorkerHandle, String> {
        let (tx, rx) = mpsc::channel::<WorkerCommand>();
        let (ready_tx, ready_rx) = mpsc::sync_channel::<u32>(1);

        let join = thread::Builder::new()
            .name("global-hotkeys".to_string())
            .spawn(move || {
                // Force creation of a Win32 message queue before announcing readiness.
                let mut msg = Msg {
                    hwnd: ptr::null_mut(),
                    message: 0,
                    w_param: 0,
                    l_param: 0,
                    time: 0,
                    pt: Point { x: 0, y: 0 },
                    l_private: 0,
                };
                unsafe {
                    let _ = PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, PM_NOREMOVE);
                }
                let tid = unsafe { GetCurrentThreadId() };
                let _ = ready_tx.send(tid);

                let mut active_ids: Vec<i32> = Vec::new();
                loop {
                    let ret = unsafe { GetMessageW(&mut msg, ptr::null_mut(), 0, 0) };
                    if ret <= 0 || msg.message == WM_QUIT {
                        break;
                    }
                    if msg.message == WM_HOTKEY {
                        if let Some(action) = ShortcutAction::from_id(msg.w_param as i32) {
                            on_trigger(action);
                        }
                    } else if msg.message == WM_APP_CMD {
                        while let Ok(cmd) = rx.try_recv() {
                            match cmd {
                                WorkerCommand::Apply { entries, reply } => {
                                    let statuses = apply_hotkeys(entries, &mut active_ids);
                                    let _ = reply.send(statuses);
                                }
                                WorkerCommand::Shutdown => {
                                    unregister_all(&mut active_ids);
                                    return;
                                }
                            }
                        }
                    }
                }
                unregister_all(&mut active_ids);
            })
            .map_err(|e| format!("Failed to spawn global hotkey thread: {}", e))?;

        let thread_id = ready_rx
            .recv()
            .map_err(|_| "Global hotkey thread failed to initialize.".to_string())?;

        Ok(WorkerHandle {
            thread_id,
            tx,
            join: Some(join),
        })
    }
}
