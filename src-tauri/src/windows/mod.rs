pub mod overlays;
pub mod privacy;
pub mod shortcuts;
pub mod single_instance;
pub mod state;
pub mod tray;

#[cfg(test)]
mod tests;

pub use privacy::ScreenPrivacyStatus;
pub use shortcuts::{ShortcutBindings, ShortcutRegistrationStatus};
pub use single_instance::{
    APP_INSTANCE_MUTEX_NAME, FOCUS_REQUEST_EVENT_NAME, FocusCoordinator, InstanceAcquireOutcome,
    acquire_app_instance,
};
pub use state::{OverlaySessionState, WindowRuntimeStatus, WindowsState};
pub use tray::setup_system_tray;
