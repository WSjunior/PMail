//! Opening PMail from the tray, its notifications and a left click.
//!
//! Exact's Linux host serves `org.freedesktop.Application` (single instance, activatable) only for apps that set
//! `host.linux.window.keepRunning`, which PMail does not: a second launch would open a second window. So opening
//! tries, in order: `Activate` on the app's bus name when some process owns it (an app that later turns
//! `keepRunning` on); on Hyprland, focusing the window whose class is the app id (which also brings its workspace
//! up); and else launching the installed desktop entry with `gtk-launch`, reaping the launcher so no zombie stays.

use serde::Deserialize;

/// The app id: the desktop entry's name, the window's class and the D-Bus name.
pub const APP_ID: &str = "dev.wsjunior.pmail";

/// One window as `hyprctl clients -j` lists it.
#[derive(Debug, Deserialize)]
struct Client {
    address: String,
    class: String,
    #[serde(rename = "initialClass", default)]
    initial_class: String,
    /// The focus order: 0 is the focused window.
    #[serde(rename = "focusHistoryID", default)]
    focus_history: i64,
}

/// The address of the most recently focused window of class `class` in `hyprctl clients -j`'s output.
#[must_use]
pub fn window_address(clients_json: &str, class: &str) -> Option<String> {
    let clients: Vec<Client> = serde_json::from_str(clients_json).ok()?;
    clients
        .into_iter()
        .filter(|c| c.class == class || c.initial_class == class)
        // The address goes into a Lua string: only `0x` and hex digits may.
        .filter(|c| {
            c.address
                .strip_prefix("0x")
                .is_some_and(|hex| !hex.is_empty() && hex.chars().all(|ch| ch.is_ascii_hexdigit()))
        })
        .min_by_key(|c| c.focus_history)
        .map(|c| c.address)
}

#[cfg(target_os = "linux")]
pub use linux::open_in_background;

#[cfg(target_os = "linux")]
mod linux {
    use super::{APP_ID, window_address};
    use crate::error::Error;
    use std::collections::HashMap;
    use std::process::{Command, Stdio};
    use zbus::zvariant::Value;

    /// The app's `org.freedesktop.Application` object, as Exact's host names it from the bus name.
    const APP_PATH: &str = "/dev/wsjunior/pmail";

    /// Opens PMail on a thread of its own, so neither the tray nor the notification listener waits for it.
    pub fn open_in_background() {
        let started = std::thread::Builder::new().name("open-pmail".into()).spawn(|| {
            if let Err(e) = open_pmail() {
                eprintln!("pmail-tray: {e}");
            }
        });
        if let Err(e) = started {
            eprintln!("pmail-tray: no thread to open PMail: {e}");
        }
    }

    /// Brings PMail's window forward, or starts PMail. Blocks until the launcher ends: call it off the tray's thread.
    ///
    /// # Errors
    /// [`Error::Io`] when `gtk-launch` cannot start or fails.
    fn open_pmail() -> Result<(), Error> {
        match activate() {
            Ok(true) => return Ok(()),
            Ok(false) => {}
            Err(e) => eprintln!("pmail-tray: Activate over D-Bus failed: {e}"),
        }
        if focus_on_hyprland() {
            return Ok(());
        }
        let status = Command::new("gtk-launch")
            .arg(APP_ID)
            .stdin(Stdio::null())
            .spawn()?
            .wait()?;
        if status.success() {
            Ok(())
        } else {
            Err(Error::Launch(format!("gtk-launch {APP_ID} ended with {status}")))
        }
    }

    /// Calls `Activate` when a running PMail owns its bus name; `false` when none does.
    fn activate() -> Result<bool, Error> {
        let bus = zbus::blocking::Connection::session()?;
        let dbus = zbus::blocking::fdo::DBusProxy::new(&bus)?;
        let name = zbus::names::BusName::try_from(APP_ID).map_err(zbus::Error::from)?;
        if !dbus.name_has_owner(name)? {
            return Ok(false);
        }
        let platform_data: HashMap<&str, Value<'_>> = HashMap::new();
        bus.call_method(
            Some(APP_ID),
            APP_PATH,
            Some("org.freedesktop.Application"),
            "Activate",
            &(platform_data,),
        )?;
        Ok(true)
    }

    /// Focuses PMail's window on Hyprland; `false` when this is not Hyprland or PMail has no window.
    fn focus_on_hyprland() -> bool {
        if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_none() {
            return false;
        }
        let Ok(clients) = Command::new("hyprctl")
            .args(["clients", "-j"])
            .stdin(Stdio::null())
            .output()
        else {
            return false;
        };
        let Some(address) = window_address(&String::from_utf8_lossy(&clients.stdout), APP_ID) else {
            return false;
        };
        // Hyprland 0.55 and later take Lua dispatchers; the address is hex digits from hyprctl, safe in the string.
        let dispatch = format!(r#"hl.dsp.focus({{ window = "address:{address}" }})"#);
        match Command::new("hyprctl")
            .args(["dispatch", &dispatch])
            .stdin(Stdio::null())
            .output()
        {
            Ok(out) if out.status.success() && out.stdout.starts_with(b"ok") => true,
            Ok(out) => {
                eprintln!(
                    "pmail-tray: hyprctl focus answered {}",
                    String::from_utf8_lossy(&out.stdout).trim()
                );
                false
            }
            Err(e) => {
                eprintln!("pmail-tray: hyprctl failed: {e}");
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLIENTS: &str = r#"[
        {"address": "0x55aa", "class": "com.hangar.native", "initialClass": "com.hangar.native", "focusHistoryID": 0},
        {"address": "0x55bb", "class": "dev.wsjunior.pmail", "initialClass": "dev.wsjunior.pmail", "focusHistoryID": 3},
        {"address": "0x55cc", "class": "dev.wsjunior.pmail", "initialClass": "dev.wsjunior.pmail", "focusHistoryID": 1}
    ]"#;

    #[test]
    fn the_most_recently_focused_pmail_window_is_chosen() {
        assert_eq!(window_address(CLIENTS, APP_ID).as_deref(), Some("0x55cc"));
    }

    #[test]
    fn a_window_whose_class_changed_is_found_by_its_initial_class() {
        let json = r#"[{"address": "0x1", "class": "", "initialClass": "dev.wsjunior.pmail", "focusHistoryID": 2}]"#;
        assert_eq!(window_address(json, APP_ID).as_deref(), Some("0x1"));
    }

    #[test]
    fn no_pmail_window_or_unreadable_output_finds_nothing() {
        assert_eq!(
            window_address(r#"[{"address": "0x1", "class": "outro", "focusHistoryID": 0}]"#, APP_ID),
            None
        );
        assert_eq!(window_address("", APP_ID), None);
        assert_eq!(window_address("not json", APP_ID), None);
    }

    #[test]
    fn an_address_that_is_not_hex_is_refused() {
        let json = r#"[{"address": "0x1\" }) os.exit(", "class": "dev.wsjunior.pmail", "focusHistoryID": 0}]"#;
        assert_eq!(window_address(json, APP_ID), None);
    }
}
