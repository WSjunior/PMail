//! Why the tray could not do something. These reach stderr, never the desktop.

/// A failure of the tray itself; the mail server's failures are `pmail_ews::Error`.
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
    #[error("opening PMail: {0}")]
    Launch(String),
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
