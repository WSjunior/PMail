//! Desktop notifications over the freedesktop notification service (`org.freedesktop.Notifications`). A click on one
//! of ours (its default action) opens PMail on its message; one session connection sends them and hears the clicks.

use super::badge::ICON_PNG;
use super::{APP_ID, Error};
use crate::newmail::Notice;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::Value;

const SERVICE: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

/// The name the notifications carry.
const APP_NAME: &str = "PMail";

/// Sends PMail's notifications.
pub struct Notifier {
    bus: Connection,
    /// The PMail icon's file, or empty when it could not be written.
    icon: String,
    /// Whether the server reads markup in the body, so the body's `&`, `<` and `>` must be escaped.
    markup: bool,
    /// Our notifications still on screen and the message each is about, so a click on another app's does not open
    /// PMail.
    ours: Arc<Mutex<HashMap<u32, Option<i64>>>>,
}

impl Notifier {
    /// Connects to the session's notification server and starts hearing clicks, which run `on_click` with the
    /// message the notification was about.
    ///
    /// # Errors
    /// [`Error::Bus`] without a session bus or a notification server.
    pub fn connect(on_click: impl Fn(Option<i64>) + Send + 'static) -> Result<Self, Error> {
        let bus = Connection::session()?;
        let proxy = Proxy::new(&bus, SERVICE, PATH, SERVICE)?;
        let capabilities: Vec<String> = proxy.call("GetCapabilities", &())?;
        let ours = Arc::new(Mutex::new(HashMap::new()));
        // Subscribed before any notification goes out, so no click is missed.
        let signals = proxy.receive_all_signals()?;
        let heard = Arc::clone(&ours);
        std::thread::Builder::new()
            .name("pmail-notification-clicks".into())
            .spawn(move || {
                for message in signals {
                    let member = message.header().member().map_or_default(ToString::to_string);
                    let body = message.body();
                    let mut ours = heard.lock().unwrap_or_else(PoisonError::into_inner);
                    match member.as_str() {
                        "ActionInvoked" => {
                            if let Ok((id, action)) = body.deserialize::<(u32, String)>()
                                && action == "default"
                                && let Some(message) = ours.remove(&id)
                            {
                                drop(ours);
                                on_click(message);
                            }
                        }
                        "NotificationClosed" => {
                            if let Ok((id, _reason)) = body.deserialize::<(u32, u32)>() {
                                ours.remove(&id);
                            }
                        }
                        _ => {}
                    }
                }
            })?;
        Ok(Self {
            bus,
            icon: icon_file(),
            markup: capabilities.iter().any(|c| c == "body-markup"),
            ours,
        })
    }

    /// Shows `notice`; a click on it opens PMail on its message.
    ///
    /// # Errors
    /// [`Error::Bus`] when the server refuses it.
    pub fn send(&self, notice: &Notice) -> Result<(), Error> {
        let body = if self.markup {
            escape_markup(&notice.body)
        } else {
            notice.body.clone()
        };
        let actions = ["default", "Abrir PMail"];
        let hints: HashMap<&str, Value<'_>> = HashMap::from([("desktop-entry", Value::from(APP_ID))]);
        let reply = self.bus.call_method(
            Some(SERVICE),
            PATH,
            Some(SERVICE),
            "Notify",
            &(
                APP_NAME,
                0_u32,
                self.icon.as_str(),
                notice.title.as_str(),
                body.as_str(),
                &actions[..],
                hints,
                -1_i32,
            ),
        )?;
        let id: u32 = reply.body().deserialize()?;
        self.ours
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id, notice.message);
        Ok(())
    }
}

/// Writes the PMail icon where the notification server can read it, and answers its path; empty when it cannot.
fn icon_file() -> String {
    let var = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let Some(folder) = var("XDG_CACHE_HOME").or_else(|| var("HOME").map(|home| home.join(".cache"))) else {
        return String::new();
    };
    let path = folder.join("pmail").join("pmail.png");
    let written =
        std::fs::create_dir_all(path.parent().unwrap_or(&folder)).and_then(|()| std::fs::write(&path, ICON_PNG));
    match (written, path.to_str()) {
        (Ok(()), Some(text)) => text.to_owned(),
        (Err(e), _) => {
            eprintln!(
                "pmail: notifications go without the icon, {} not written: {e}",
                path.display()
            );
            String::new()
        }
        (Ok(()), None) => String::new(),
    }
}

/// `text` with the characters markup reads escaped.
fn escape_markup(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markup_characters_are_escaped() {
        assert_eq!(
            escape_markup("Tom & Jerry <tj@x.com>"),
            "Tom &amp; Jerry &lt;tj@x.com&gt;"
        );
    }
}
