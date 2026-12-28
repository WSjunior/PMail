//! PMail beside its window: the tray icon, the new-mail notifications and starting at login, all the service's
//! ([`crate::service`]). The window closes and the service goes on; the tray is the way back to it.

pub mod autostart;
mod badge;
#[cfg(target_os = "linux")]
mod notify;
pub mod session;
pub mod tray;

/// The app's name on the desktop: the window's class, the desktop entry and the notifications' sender.
pub const APP_ID: &str = "dev.wsjunior.pmail";

/// What the tray, a notification or a request asks of the service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Show the window, on this message when there is one.
    Open(Option<i64>),
    /// Show the window with the compose sheet on this draft, as a command an agent ran asks.
    Compose(crate::source::Draft),
    /// End PMail.
    Quit,
}

/// Lets another process bring its window forward: Windows only lets the program the person just used do it, and that is
/// the service (its icon was clicked) or a second launch, never the window behind them.
#[cfg(windows)]
#[expect(unsafe_code, reason = "the permission is only given through the Win32 API")]
pub fn yield_front() {
    use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
    // Refused when this process has no such right to give: the window then only asks for attention.
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
}

/// The compositor decides by itself.
#[cfg(not(windows))]
pub fn yield_front() {}

/// Why the desktop side could not do something. These reach stderr, never the window.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("icon: {0}")]
    Icon(String),
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[cfg(target_os = "linux")]
    #[error("D-Bus: {0}")]
    Bus(#[from] zbus::Error),
    #[error("tray: {0}")]
    Tray(String),
    #[error("the path is not UTF-8: {0}")]
    Path(String),
    #[error("no HOME or XDG_CONFIG_HOME to find the config folder")]
    NoHome,
}

#[cfg(target_os = "linux")]
impl From<zbus::fdo::Error> for Error {
    fn from(error: zbus::fdo::Error) -> Self {
        Self::Bus(error.into())
    }
}
