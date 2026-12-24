pub mod overlays;
pub mod privacy;
pub mod shortcuts;
pub mod state;
pub mod tray;

#[cfg(test)]
mod tests;

pub use privacy::ScreenPrivacyStatus;
pub use shortcuts::{ShortcutBindings, ShortcutRegistrationStatus};
pub use state::{OverlaySessionState, WindowRuntimeStatus, WindowsState};
pub use tray::setup_system_tray;
