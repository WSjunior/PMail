//! The icon in the system tray, its menu and the notifications that go with it. Only the icon lives here: what each
//! [`Event`] does with the window is the app's call.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as imp;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
use windows as imp;

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
mod imp {
    pub(super) struct Handle;

    impl Handle {
        pub(super) fn online(&self) -> bool {
            false
        }

        pub(super) fn set_unread(&self, _unread: u64) {}

        pub(super) fn notify(&self, _notice: &crate::newmail::Notice) {}
    }

    pub(super) fn start(
        _events: async_channel::Sender<super::Event>,
        _picture: &super::Picture,
    ) -> Result<Handle, String> {
        Err("no tray on this system".into())
    }
}

use super::Error;
use super::Event;
use super::badge;
use crate::newmail::Notice;

/// The icon as the tray draws it: plain, and with the unread dot.
struct Picture {
    plain: image::RgbaImage,
    badged: image::RgbaImage,
}

/// The icon in the tray. Dropping it takes the icon away.
pub struct Tray(imp::Handle);

impl Tray {
    /// Whether a tray shows the icon now: without one, closing the window would leave no way back to PMail.
    #[must_use]
    pub fn online(&self) -> bool {
        self.0.online()
    }

    /// Shows the unread dot and count, or takes them away at zero.
    pub fn set_unread(&self, unread: u64) {
        self.0.set_unread(unread);
    }

    /// Shows a new-mail notification; a click on it sends [`Event::Open`] with its message.
    pub fn notify(&self, notice: &Notice) {
        self.0.notify(notice);
    }
}

/// Puts the icon in the tray; its menu and clicks go to `events`. Blocking: it talks to the system before it returns,
/// so call it off the window's thread.
///
/// # Errors
/// [`Error::Icon`] when the icon does not decode, [`Error::Tray`] when the system refuses it.
pub fn start(events: async_channel::Sender<Event>) -> Result<Tray, Error> {
    let plain = badge::icon()?;
    let picture = Picture {
        badged: badge::with_badge(&plain),
        plain,
    };
    imp::start(events, &picture).map(Tray).map_err(Error::Tray)
}
