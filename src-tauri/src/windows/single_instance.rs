//! Native Win32 single-instance coordination (zero external dependencies).
//!
//! Enforces one VeilCopilot process per Windows user logon session using the
//! `Local\` kernel namespace:
//! - App-instance mutex: `Local\VeilCopilot.AppInstance.v1`
//! - Focus-request event: `Local\VeilCopilot.FocusRequest.v1` (auto-reset)
//! - Shutdown event: unnamed manual-reset event shared via `Arc<OwnedHandle>`
//!
//! Acquisition uses `CreateMutexW(NULL, TRUE, ...)` so the creator owns the
//! mutex atomically inside the kernel (preventing the `bInitialOwner = FALSE`
//! TOCTOU race). `SingleInstanceGuard` is `!Send + !Sync` so `ReleaseMutex`
//! and `CloseHandle` always execute on the exact owning OS thread.

use std::marker::PhantomData;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

pub const APP_INSTANCE_MUTEX_NAME: &str = "Local\\VeilCopilot.AppInstance.v1";
pub const FOCUS_REQUEST_EVENT_NAME: &str = "Local\\VeilCopilot.FocusRequest.v1";
pub const FOCUS_RETRY_ATTEMPTS: usize = 10;
pub const FOCUS_RETRY_INTERVAL: Duration = Duration::from_millis(50);

/// Sends `()` on a bounded channel when dropped (runs on normal return, early
/// error return, and panic unwind).
pub struct SignalOnDrop(Option<SyncSender<()>>);

impl SignalOnDrop {
    pub fn new(tx: SyncSender<()>) -> Self {
        Self(Some(tx))
    }
}

impl Drop for SignalOnDrop {
    fn drop(&mut self) {
        if let Some(tx) = self.0.take() {
            let _ = tx.try_send(());
        }
    }
}

/// Shared, reference-counted handle to a Win32 kernel event/wait object.
/// Ensures `CloseHandle` executes exactly once after all threads drop it.
#[derive(Debug)]
pub struct OwnedHandle(isize);

// Safe to share Win32 event handles across threads; mutation is via atomic kernel APIs.
unsafe impl Send for OwnedHandle {}
unsafe impl Sync for OwnedHandle {}

impl OwnedHandle {
    /// # Safety
    /// Caller must transfer sole ownership of a valid, non-null Win32 handle.
    pub unsafe fn from_raw(raw: isize) -> Self {
        Self(raw)
    }

    pub fn raw(&self) -> isize {
        self.0
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        #[cfg(target_os = "windows")]
        if self.0 != 0 {
            unsafe {
                win32::close_handle(self.0);
            }
            self.0 = 0;
        }
    }
}

/// Thread-bound ownership guard for the application-instance Win32 mutex.
/// Intentionally `!Send + !Sync` so `ReleaseMutex` always runs on the owning thread.
pub struct SingleInstanceGuard {
    mutex_handle: isize,
    released: bool,
    pub recovered_abandoned: bool,
    focus_event: Option<Arc<OwnedHandle>>,
    shutdown_event: Option<Arc<OwnedHandle>>,
    _not_send_sync: PhantomData<*mut ()>,
}

impl SingleInstanceGuard {
    pub fn focus_event(&self) -> Option<Arc<OwnedHandle>> {
        self.focus_event.clone()
    }

    pub fn shutdown_event(&self) -> Option<Arc<OwnedHandle>> {
        self.shutdown_event.clone()
    }

    /// Creates the named auto-reset focus event and unnamed manual-reset shutdown
    /// event immediately after winning the app-instance mutex (before Tauri/WebView2).
    #[cfg(target_os = "windows")]
    pub fn create_focus_events(
        &mut self,
        focus_event_name: &str,
    ) -> Result<(Arc<OwnedHandle>, Arc<OwnedHandle>), String> {
        let focus = win32::create_event(Some(focus_event_name), false)?;
        let shutdown = win32::create_event(None, true)?;
        let focus_arc = Arc::new(focus);
        let shutdown_arc = Arc::new(shutdown);
        self.focus_event = Some(Arc::clone(&focus_arc));
        self.shutdown_event = Some(Arc::clone(&shutdown_arc));
        Ok((focus_arc, shutdown_arc))
    }

    #[cfg(not(target_os = "windows"))]
    pub fn create_focus_events(
        &mut self,
        _focus_event_name: &str,
    ) -> Result<(Arc<OwnedHandle>, Arc<OwnedHandle>), String> {
        Err("Single-instance Win32 events are only supported on Windows.".to_string())
    }

    /// Releases the mutex handle explicitly on the owning thread. Safe to call
    /// multiple times (idempotent with `Drop`).
    pub fn release(&mut self) {
        if self.released {
            return;
        }
        self.released = true;
        #[cfg(target_os = "windows")]
        if self.mutex_handle != 0 {
            unsafe {
                win32::release_mutex(self.mutex_handle);
                win32::close_handle(self.mutex_handle);
            }
            self.mutex_handle = 0;
        }
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        self.release();
    }
}

pub enum InstanceAcquireOutcome {
    /// This process atomically owns the mutex and is the primary instance.
    Primary(SingleInstanceGuard),
    /// Another healthy primary owns the mutex; focus request was attempted.
    SecondarySignaled {
        focus_signaled: bool,
        error: Option<String>,
    },
    /// Fatal OS or access-denied error; caller must NOT launch a second instance.
    Error(String),
}

/// Coordinates focus requests between the Win32 listener thread and the UI thread
/// so a focus signal arriving before `"main"` is ready is never lost.
pub struct FocusCoordinator {
    focus_pending: Arc<AtomicBool>,
    main_ready: Arc<AtomicBool>,
    shutdown_event: Option<Arc<OwnedHandle>>,
    done_rx: Mutex<Option<Receiver<()>>>,
    listener_handle: Mutex<Option<JoinHandle<()>>>,
    listener_alive: Arc<AtomicBool>,
}

impl Default for FocusCoordinator {
    fn default() -> Self {
        Self::new()
    }
}

impl FocusCoordinator {
    pub fn new() -> Self {
        Self {
            focus_pending: Arc::new(AtomicBool::new(false)),
            main_ready: Arc::new(AtomicBool::new(false)),
            shutdown_event: None,
            done_rx: Mutex::new(None),
            listener_handle: Mutex::new(None),
            listener_alive: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn is_listener_alive(&self) -> bool {
        self.listener_alive.load(Ordering::SeqCst)
    }

    pub fn is_focus_pending(&self) -> bool {
        self.focus_pending.load(Ordering::SeqCst)
    }

    /// Marks the listener's shutdown event and returns the pending flag.
    pub fn set_shutdown_event(&mut self, shutdown_event: Arc<OwnedHandle>) {
        self.shutdown_event = Some(shutdown_event);
    }

    /// Records a focus request safely regardless of whether `"main"` is ready.
    /// Returns `true` if the caller should immediately run focus logic on the main thread.
    pub fn record_focus_request(&self) -> bool {
        self.focus_pending.store(true, Ordering::SeqCst);
        self.main_ready.load(Ordering::SeqCst)
    }

    /// Attempts to consume a pending focus request once `"main"` is ready.
    pub fn take_pending_focus_if_ready(&self) -> bool {
        if self.main_ready.load(Ordering::SeqCst) {
            self.focus_pending.swap(false, Ordering::SeqCst)
        } else {
            false
        }
    }

    /// Marks `"main"` ready and returns `true` if an earlier focus request arrived
    /// before readiness so the caller invokes `show_and_focus_main_window` once.
    pub fn mark_main_ready(&self) -> bool {
        self.main_ready.store(true, Ordering::SeqCst);
        self.focus_pending.swap(false, Ordering::SeqCst)
    }

    /// Starts the zero-polling Win32 `WaitForMultipleObjects` focus listener thread.
    #[cfg(target_os = "windows")]
    pub fn start_listener<F>(
        &mut self,
        focus_event: Arc<OwnedHandle>,
        shutdown_event: Arc<OwnedHandle>,
        on_focus: F,
    ) -> Result<(), String>
    where
        F: Fn() + Send + 'static,
    {
        self.shutdown_event = Some(Arc::clone(&shutdown_event));
        let (done_tx, done_rx) = mpsc::sync_channel::<()>(1);
        let listener_alive = Arc::clone(&self.listener_alive);
        let focus_pending = Arc::clone(&self.focus_pending);
        let main_ready = Arc::clone(&self.main_ready);

        listener_alive.store(true, Ordering::SeqCst);

        let handle = thread::Builder::new()
            .name("veilcopilot-focus-listener".to_string())
            .spawn(move || {
                let _signal = SignalOnDrop::new(done_tx);
                struct AliveGuard(Arc<AtomicBool>);
                impl Drop for AliveGuard {
                    fn drop(&mut self) {
                        self.0.store(false, Ordering::SeqCst);
                    }
                }
                let _alive = AliveGuard(listener_alive);

                loop {
                    match win32::wait_for_focus_or_shutdown(focus_event.raw(), shutdown_event.raw())
                    {
                        WaitOutcome::Focus => {
                            focus_pending.store(true, Ordering::SeqCst);
                            if main_ready.load(Ordering::SeqCst) {
                                on_focus();
                            }
                        }
                        WaitOutcome::Shutdown => break,
                        WaitOutcome::Failed(code) => {
                            tracing::warn!(
                                os_error = code,
                                "Single-instance focus listener WaitForMultipleObjects failed; stopping listener"
                            );
                            break;
                        }
                    }
                }
            })
            .map_err(|e| format!("Failed to spawn focus listener thread: {}", e))?;

        if let Ok(mut rx_slot) = self.done_rx.lock() {
            *rx_slot = Some(done_rx);
        }
        if let Ok(mut h_slot) = self.listener_handle.lock() {
            *h_slot = Some(handle);
        }
        Ok(())
    }

    /// Signals the shutdown event immediately (non-blocking). Call inside
    /// `RunEvent::Exit` only (NEVER inside `ExitRequested`).
    pub fn signal_shutdown(&self) {
        #[cfg(target_os = "windows")]
        if let Some(ref ev) = self.shutdown_event {
            let _ = win32::set_event(ev.raw());
        }
    }

    /// Extracts shutdown wait handles so callers can drop any outer `MutexGuard`
    /// before blocking on `recv_timeout`.
    pub fn take_shutdown_wait_handles(&self) -> (Option<Receiver<()>>, Option<JoinHandle<()>>) {
        let rx = self.done_rx.lock().ok().and_then(|mut g| g.take());
        let handle = self.listener_handle.lock().ok().and_then(|mut g| g.take());
        (rx, handle)
    }

    /// Waits on previously extracted handles with a bounded timeout (no unbounded `join()`).
    pub fn wait_handles_bounded(
        rx: Option<Receiver<()>>,
        handle: Option<JoinHandle<()>>,
        timeout: Duration,
    ) -> bool {
        let finished = match rx {
            Some(rx) => rx.recv_timeout(timeout).is_ok(),
            None => true,
        };
        if finished {
            if let Some(h) = handle {
                let _ = h.join();
            }
        }
        // On timeout, `handle` is simply dropped (detached); `Arc<OwnedHandle>` keeps events valid.
        finished
    }

    /// Waits up to `timeout` on the completion channel. Never calls blocking
    /// `JoinHandle::join()` when the timeout expires; safely detaches instead.
    pub fn wait_for_shutdown(&self, timeout: Duration) -> bool {
        let (rx, handle) = self.take_shutdown_wait_handles();
        Self::wait_handles_bounded(rx, handle, timeout)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitOutcome {
    Focus,
    Shutdown,
    Failed(u32),
}

/// Acquires the named app-instance mutex using `CreateMutexW(NULL, TRUE, name)`
/// to eliminate the `bInitialOwner = FALSE` race condition.
#[cfg(target_os = "windows")]
pub fn acquire_app_instance(mutex_name: &str, focus_event_name: &str) -> InstanceAcquireOutcome {
    let mut guard = match acquire_named_mutex(mutex_name) {
        Ok(MutexAcquire::Owned {
            handle,
            recovered_abandoned,
        }) => SingleInstanceGuard {
            mutex_handle: handle,
            released: false,
            recovered_abandoned,
            focus_event: None,
            shutdown_event: None,
            _not_send_sync: PhantomData,
        },
        Ok(MutexAcquire::AlreadyHeld) => {
            let (signaled, err) = signal_existing_instance(focus_event_name);
            return InstanceAcquireOutcome::SecondarySignaled {
                focus_signaled: signaled,
                error: err,
            };
        }
        Err(msg) => return InstanceAcquireOutcome::Error(msg),
    };

    if let Err(err) = guard.create_focus_events(focus_event_name) {
        tracing::warn!(error = %err, "Failed to create single-instance focus/shutdown events");
    }

    InstanceAcquireOutcome::Primary(guard)
}

#[cfg(not(target_os = "windows"))]
pub fn acquire_app_instance(_mutex_name: &str, _focus_event_name: &str) -> InstanceAcquireOutcome {
    InstanceAcquireOutcome::Primary(SingleInstanceGuard {
        mutex_handle: 0,
        released: true,
        recovered_abandoned: false,
        focus_event: None,
        shutdown_event: None,
        _not_send_sync: PhantomData,
    })
}

pub enum MutexAcquire {
    Owned {
        handle: isize,
        recovered_abandoned: bool,
    },
    AlreadyHeld,
}

/// Race-free named mutex acquisition used by both the app-instance guard and
/// the migration worker mutex (must be released on the same OS thread).
#[cfg(target_os = "windows")]
pub fn acquire_named_mutex(mutex_name: &str) -> Result<MutexAcquire, String> {
    win32::acquire_mutex_atomic(mutex_name)
}

#[cfg(not(target_os = "windows"))]
pub fn acquire_named_mutex(_mutex_name: &str) -> Result<MutexAcquire, String> {
    Ok(MutexAcquire::Owned {
        handle: 0,
        recovered_abandoned: false,
    })
}

/// Thread-bound guard for `Local\VeilCopilot.Migration.v1` or any named Win32 mutex.
pub struct NamedMutexGuard {
    handle: isize,
    pub recovered_abandoned: bool,
    _not_send_sync: PhantomData<*mut ()>,
}

impl NamedMutexGuard {
    pub fn try_acquire(mutex_name: &str) -> Result<Option<Self>, String> {
        match acquire_named_mutex(mutex_name)? {
            MutexAcquire::Owned {
                handle,
                recovered_abandoned,
            } => Ok(Some(Self {
                handle,
                recovered_abandoned,
                _not_send_sync: PhantomData,
            })),
            MutexAcquire::AlreadyHeld => Ok(None),
        }
    }
}

impl Drop for NamedMutexGuard {
    fn drop(&mut self) {
        #[cfg(target_os = "windows")]
        if self.handle != 0 {
            unsafe {
                win32::release_mutex(self.handle);
                win32::close_handle(self.handle);
            }
            self.handle = 0;
        }
    }
}

#[cfg(target_os = "windows")]
pub fn signal_existing_instance(focus_event_name: &str) -> (bool, Option<String>) {
    win32::allow_set_foreground_any();
    let mut last_err: Option<u32> = None;
    for attempt in 0..FOCUS_RETRY_ATTEMPTS {
        match win32::open_and_signal_event(focus_event_name) {
            Ok(()) => return (true, None),
            Err(win32::ERROR_FILE_NOT_FOUND) => {
                last_err = Some(win32::ERROR_FILE_NOT_FOUND);
                if attempt + 1 < FOCUS_RETRY_ATTEMPTS {
                    thread::sleep(FOCUS_RETRY_INTERVAL);
                }
            }
            Err(code) => {
                return (
                    false,
                    Some(format!(
                        "Failed to signal existing instance focus event (OS error {})",
                        code
                    )),
                );
            }
        }
    }
    (
        false,
        Some(format!(
            "Timed out waiting for existing instance focus event (OS error {})",
            last_err.unwrap_or(win32::ERROR_FILE_NOT_FOUND)
        )),
    )
}

#[cfg(target_os = "windows")]
pub mod win32 {
    use super::{MutexAcquire, OwnedHandle, WaitOutcome};
    use std::ffi::c_void;
    use std::ptr;

    pub const ERROR_FILE_NOT_FOUND: u32 = 2;
    pub const ERROR_ALREADY_EXISTS: u32 = 183;
    const WAIT_OBJECT_0: u32 = 0x0000_0000;
    const WAIT_ABANDONED: u32 = 0x0000_0080;
    const WAIT_TIMEOUT: u32 = 0x0000_0102;
    const WAIT_FAILED: u32 = 0xFFFF_FFFF;
    const INFINITE: u32 = 0xFFFF_FFFF;
    const EVENT_MODIFY_STATE: u32 = 0x0002;
    const ASFW_ANY: u32 = 0xFFFF_FFFF;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateMutexW(
            lp_mutex_attributes: *const c_void,
            b_initial_owner: i32,
            lp_name: *const u16,
        ) -> isize;
        fn ReleaseMutex(h_mutex: isize) -> i32;
        fn CreateEventW(
            lp_event_attributes: *const c_void,
            b_manual_reset: i32,
            b_initial_state: i32,
            lp_name: *const u16,
        ) -> isize;
        fn OpenEventW(dw_desired_access: u32, b_inherit_handle: i32, lp_name: *const u16) -> isize;
        fn SetEvent(h_event: isize) -> i32;
        fn WaitForSingleObject(h_handle: isize, dw_milliseconds: u32) -> u32;
        fn WaitForMultipleObjects(
            n_count: u32,
            lp_handles: *const isize,
            b_wait_all: i32,
            dw_milliseconds: u32,
        ) -> u32;
        fn CloseHandle(h_object: isize) -> i32;
        fn GetLastError() -> u32;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn AllowSetForegroundWindow(dw_process_id: u32) -> i32;
    }

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn acquire_mutex_atomic(name: &str) -> Result<MutexAcquire, String> {
        let wide = to_wide_null(name);
        let handle = unsafe { CreateMutexW(ptr::null(), 1, wide.as_ptr()) };
        let last_err = unsafe { GetLastError() };
        if handle == 0 {
            return Err(format!(
                "Failed to create/open mutex '{}' (OS error {})",
                name, last_err
            ));
        }

        if last_err != ERROR_ALREADY_EXISTS {
            // Atomically created AND owned by the current OS thread.
            return Ok(MutexAcquire::Owned {
                handle,
                recovered_abandoned: false,
            });
        }

        // Mutex already existed; Windows did NOT grant ownership with `bInitialOwner = TRUE`.
        // Probe with timeout 0 to detect live owner vs. just-exited/abandoned handoff.
        let wait = unsafe { WaitForSingleObject(handle, 0) };
        match wait {
            WAIT_TIMEOUT => {
                unsafe { CloseHandle(handle) };
                Ok(MutexAcquire::AlreadyHeld)
            }
            WAIT_OBJECT_0 => Ok(MutexAcquire::Owned {
                handle,
                recovered_abandoned: false,
            }),
            WAIT_ABANDONED => Ok(MutexAcquire::Owned {
                handle,
                recovered_abandoned: true,
            }),
            _ => {
                let err = unsafe { GetLastError() };
                unsafe { CloseHandle(handle) };
                Err(format!(
                    "WaitForSingleObject failed on existing mutex '{}' (wait={}, OS error {})",
                    name, wait, err
                ))
            }
        }
    }

    pub fn create_event(name: Option<&str>, manual_reset: bool) -> Result<OwnedHandle, String> {
        let wide = name.map(to_wide_null);
        let ptr_name = wide.as_ref().map_or(ptr::null(), |v| v.as_ptr());
        let handle = unsafe { CreateEventW(ptr::null(), i32::from(manual_reset), 0, ptr_name) };
        if handle == 0 {
            let err = unsafe { GetLastError() };
            return Err(format!("Failed to create Win32 event (OS error {})", err));
        }
        Ok(unsafe { OwnedHandle::from_raw(handle) })
    }

    pub fn open_and_signal_event(name: &str) -> Result<(), u32> {
        let wide = to_wide_null(name);
        let handle = unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, wide.as_ptr()) };
        if handle == 0 {
            return Err(unsafe { GetLastError() });
        }
        let ok = unsafe { SetEvent(handle) };
        let err = if ok == 0 {
            unsafe { GetLastError() }
        } else {
            0
        };
        unsafe { CloseHandle(handle) };
        if ok == 0 { Err(err) } else { Ok(()) }
    }

    pub fn set_event(handle: isize) -> Result<(), u32> {
        let ok = unsafe { SetEvent(handle) };
        if ok == 0 {
            Err(unsafe { GetLastError() })
        } else {
            Ok(())
        }
    }

    pub fn wait_for_focus_or_shutdown(focus_handle: isize, shutdown_handle: isize) -> WaitOutcome {
        let handles = [focus_handle, shutdown_handle];
        let res = unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE) };
        match res {
            WAIT_OBJECT_0 => WaitOutcome::Focus,
            x if x == WAIT_OBJECT_0 + 1 => WaitOutcome::Shutdown,
            WAIT_FAILED => WaitOutcome::Failed(unsafe { GetLastError() }),
            _ => WaitOutcome::Failed(res),
        }
    }

    pub fn allow_set_foreground_any() {
        unsafe {
            let _ = AllowSetForegroundWindow(ASFW_ANY);
        }
    }

    pub unsafe fn release_mutex(handle: isize) {
        unsafe {
            let _ = ReleaseMutex(handle);
        }
    }

    pub unsafe fn close_handle(handle: isize) {
        unsafe {
            let _ = CloseHandle(handle);
        }
    }
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::*;
    use std::sync::Barrier;
    use std::sync::atomic::AtomicUsize;

    fn unique_name(prefix: &str) -> String {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        format!(
            "Local\\VeilCopilot.Test.{}.{}.{}",
            prefix,
            std::process::id(),
            nanos
        )
    }

    #[test]
    fn test_atomic_mutex_ownership_and_no_stealing() {
        let m_name = unique_name("atomic");
        let e_name = unique_name("atomic-ev");

        let primary = match acquire_app_instance(&m_name, &e_name) {
            InstanceAcquireOutcome::Primary(g) => g,
            _ => panic!("Expected primary ownership"),
        };

        let m_clone = m_name.clone();
        let e_clone = e_name.clone();
        let second = thread::spawn(move || match acquire_app_instance(&m_clone, &e_clone) {
            InstanceAcquireOutcome::SecondarySignaled { focus_signaled, .. } => {
                (true, focus_signaled)
            }
            _ => (false, false),
        })
        .join()
        .expect("secondary thread panicked");

        assert!(second.0, "Second launch must not steal primary ownership");
        assert!(second.1, "secondary must signal primary focus event");

        drop(primary);
    }

    #[test]
    fn test_simultaneous_barrier_launch_yields_exactly_one_primary() {
        let m_name = unique_name("barrier");
        let e_name = unique_name("barrier-ev");
        let barrier = Arc::new(Barrier::new(8));
        let primaries = Arc::new(AtomicUsize::new(0));
        let secondaries = Arc::new(AtomicUsize::new(0));
        let hold_tx = Arc::new(Mutex::new(None::<Arc<AtomicBool>>));
        let release = Arc::new(AtomicBool::new(false));
        *hold_tx.lock().unwrap() = Some(Arc::clone(&release));

        let mut handles = Vec::new();
        for _ in 0..8 {
            let b = Arc::clone(&barrier);
            let p = Arc::clone(&primaries);
            let s = Arc::clone(&secondaries);
            let r = Arc::clone(&release);
            let mn = m_name.clone();
            let en = e_name.clone();
            handles.push(thread::spawn(move || {
                b.wait();
                match acquire_app_instance(&mn, &en) {
                    InstanceAcquireOutcome::Primary(guard) => {
                        p.fetch_add(1, Ordering::SeqCst);
                        while !r.load(Ordering::SeqCst) {
                            thread::sleep(Duration::from_millis(5));
                        }
                        drop(guard);
                    }
                    InstanceAcquireOutcome::SecondarySignaled { .. } => {
                        s.fetch_add(1, Ordering::SeqCst);
                    }
                    InstanceAcquireOutcome::Error(err) => {
                        panic!("Unexpected mutex error: {}", err);
                    }
                }
            }));
        }

        while primaries.load(Ordering::SeqCst) == 0 {
            thread::sleep(Duration::from_millis(5));
        }
        // Let all secondaries complete while primary holds the mutex.
        thread::sleep(Duration::from_millis(120));
        release.store(true, Ordering::SeqCst);

        for h in handles {
            h.join().expect("barrier worker panicked");
        }

        assert_eq!(primaries.load(Ordering::SeqCst), 1);
        assert_eq!(secondaries.load(Ordering::SeqCst), 7);
    }

    #[test]
    fn test_clean_release_handoff_wait_object_0() {
        let m_name = unique_name("handoff");
        let g1 = NamedMutexGuard::try_acquire(&m_name)
            .expect("acquire 1 failed")
            .expect("expected ownership");
        assert!(!g1.recovered_abandoned);
        drop(g1);

        let g2 = NamedMutexGuard::try_acquire(&m_name)
            .expect("acquire 2 failed")
            .expect("expected ownership after release");
        assert!(!g2.recovered_abandoned);
        drop(g2);
    }

    #[test]
    fn test_abandoned_mutex_recovery() {
        let m_name = unique_name("abandoned");
        let m_owner = m_name.clone();
        let (tx, rx) = mpsc::sync_channel::<()>(1);
        let (exit_tx, exit_rx) = mpsc::sync_channel::<()>(1);

        // Owner thread acquires via production `acquire_named_mutex` and intentionally
        // exits WITHOUT calling `ReleaseMutex` while a keeper handle stays open.
        let owner_thread = thread::spawn(move || {
            let acquired = acquire_named_mutex(&m_owner).expect("owner acquire failed");
            match acquired {
                MutexAcquire::Owned { handle, .. } => {
                    tx.send(()).unwrap();
                    let _ = exit_rx.recv();
                    let _ = handle; // Exit without ReleaseMutex / CloseHandle.
                }
                MutexAcquire::AlreadyHeld => panic!("expected owner"),
            }
        });

        rx.recv().unwrap();
        // Keeper handle ensures the kernel mutex object survives owner thread exit so
        // the production `acquire_named_mutex()` call below actually observes WAIT_ABANDONED.
        let wide: Vec<u16> = m_name.encode_utf16().chain(std::iter::once(0)).collect();
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn CreateMutexW(attrs: *const std::ffi::c_void, owner: i32, name: *const u16) -> isize;
            fn CloseHandle(h: isize) -> i32;
        }
        let h_keeper = unsafe { CreateMutexW(std::ptr::null(), 0, wide.as_ptr()) };
        assert_ne!(h_keeper, 0);

        exit_tx.send(()).unwrap();
        owner_thread.join().unwrap();

        // Exercise the REAL production acquisition path!
        let recovered = NamedMutexGuard::try_acquire(&m_name)
            .expect("production acquire_named_mutex failed")
            .expect("expected ownership after abandoned mutex");
        assert!(
            recovered.recovered_abandoned,
            "production acquire_named_mutex must report WAIT_ABANDONED recovery"
        );
        drop(recovered);
        unsafe {
            CloseHandle(h_keeper);
        }
    }

    #[test]
    fn test_focus_event_retry_before_creation_and_pre_window_queue() {
        let e_name = unique_name("focus-retry");
        let e_clone = e_name.clone();
        let (created_tx, created_rx) = mpsc::sync_channel::<Arc<OwnedHandle>>(1);

        let creator = thread::spawn(move || {
            thread::sleep(Duration::from_millis(80));
            let ev = Arc::new(win32::create_event(Some(&e_clone), false).unwrap());
            created_tx.send(Arc::clone(&ev)).unwrap();
            // Keep handle open until test finishes.
            thread::sleep(Duration::from_millis(300));
            drop(ev);
        });

        let (signaled, err) = signal_existing_instance(&e_name);
        assert!(signaled, "retry should succeed: {:?}", err);
        let focus_ev = created_rx.recv().unwrap();
        let shutdown_ev = Arc::new(win32::create_event(None, true).unwrap());

        let mut coord = FocusCoordinator::new();
        let fired = Arc::new(AtomicUsize::new(0));
        let fired_clone = Arc::clone(&fired);
        // Signal arrived while main_ready == false -> queued.
        assert!(!coord.record_focus_request());
        assert!(coord.is_focus_pending());

        coord
            .start_listener(focus_ev, Arc::clone(&shutdown_ev), move || {
                fired_clone.fetch_add(1, Ordering::SeqCst);
            })
            .unwrap();
        assert!(coord.is_listener_alive());

        // Transition main_ready -> consumes queued request exactly once.
        assert!(coord.mark_main_ready());
        assert!(!coord.mark_main_ready());

        // Now live signal wakes listener.
        let (sig2, _) = signal_existing_instance(&e_name);
        assert!(sig2);
        thread::sleep(Duration::from_millis(80));
        assert!(fired.load(Ordering::SeqCst) >= 1);

        coord.signal_shutdown();
        assert!(coord.wait_for_shutdown(Duration::from_secs(1)));
        assert!(!coord.is_listener_alive());
        creator.join().unwrap();
    }
}
