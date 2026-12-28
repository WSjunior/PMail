//! The Linux icon: a StatusNotifierItem on the session bus, served by this process (as Hangar's desktop app does),
//! with no GTK and no AppIndicator library to install.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Once, OnceLock};
use std::time::Duration;

use ksni::blocking::TrayMethods as _;

use super::Picture;
use crate::desktop::notify::Notifier;
use crate::desktop::{APP_ID, Event};
use crate::newmail::Notice;

const WATCHER: &str = "org.kde.StatusNotifierWatcher";

/// A bar shows the icons. The tray service can outlive its bar (kded takes the name when the bar goes), and then the
/// icon shows nowhere: without a host, closing the window must not leave PMail running unseen.
static HOSTED: AtomicBool = AtomicBool::new(true);

/// The name a bar registers on the bus while it hosts the icons.
fn is_host(name: &str) -> bool {
    name.starts_with("org.kde.StatusNotifierHost-") || name.starts_with("org.freedesktop.StatusNotifierHost-")
}

fn hosted(dbus: &zbus::blocking::fdo::DBusProxy<'_>, watcher: &zbus::blocking::Proxy<'_>) -> bool {
    if dbus
        .list_names()
        .is_ok_and(|names| names.iter().any(|name| is_host(name.as_str())))
    {
        return true;
    }
    let owner = |name: &'static str| {
        zbus::names::BusName::try_from(name)
            .ok()
            .and_then(|name| dbus.get_name_owner(name).ok())
    };
    let Some(service) = owner(WATCHER) else {
        return false;
    };
    // kded answers "a host is registered" with no bar at all: with it owning the service, only a host's name counts.
    if ["org.kde.kded6", "org.kde.kded5"]
        .into_iter()
        .any(|kded| owner(kded).as_ref() == Some(&service))
    {
        return false;
    }
    watcher
        .get_property::<bool>("IsStatusNotifierHostRegistered")
        .unwrap_or(false)
}

/// Follows the hosts for the life of the process: every host's or the service's name that joins or leaves the bus.
fn watch_hosts() {
    static STARTED: Once = Once::new();
    STARTED.call_once(|| {
        let _ = std::thread::Builder::new().name("pmail-tray-hosts".into()).spawn(|| {
            let Ok(bus) = zbus::blocking::Connection::session() else {
                return;
            };
            let Ok(dbus) = zbus::blocking::fdo::DBusProxy::new(&bus) else {
                return;
            };
            let watcher = zbus::blocking::proxy::Builder::new(&bus)
                .destination(WATCHER)
                .and_then(|b| b.path("/StatusNotifierWatcher"))
                .and_then(|b| b.interface(WATCHER))
                // The property changes without a signal: each read asks again.
                .and_then(|b| b.cache_properties(zbus::proxy::CacheProperties::No).build());
            let Ok(watcher) = watcher else {
                return;
            };
            let refresh = || HOSTED.store(hosted(&dbus, &watcher), Ordering::Relaxed);
            // Subscribed before the first read, so a bar that goes in between is still seen.
            let Ok(changes) = dbus.receive_name_owner_changed() else {
                return;
            };
            refresh();
            for change in changes {
                if change
                    .args()
                    .is_ok_and(|args| args.name().as_str() == WATCHER || is_host(args.name().as_str()))
                {
                    refresh();
                }
            }
        });
    });
}

/// Registers this process's icons with the tray service again, by the name ksni gave them.
fn register_again() -> zbus::Result<bool> {
    let bus = zbus::blocking::Connection::session()?;
    let own = format!("org.kde.StatusNotifierItem-{}-", std::process::id());
    let watcher = zbus::blocking::Proxy::new(&bus, WATCHER, "/StatusNotifierWatcher", WATCHER)?;
    let mut registered = false;
    for name in zbus::blocking::fdo::DBusProxy::new(&bus)?
        .list_names()?
        .iter()
        .filter(|name| name.as_str().starts_with(&own))
    {
        watcher.call_method("RegisterStatusNotifierItem", &(name.as_str(),))?;
        registered = true;
    }
    Ok(registered)
}

/// A tray service that just started may refuse the registration, and ksni does not try again.
fn retry_registration(online: Arc<AtomicBool>) {
    let _ = std::thread::Builder::new()
        .name("pmail-tray-register".into())
        .spawn(move || {
            for wait in [1, 2, 4, 8, 16] {
                std::thread::sleep(Duration::from_secs(wait));
                // ksni came back on its own: the service changed hands again.
                if online.load(Ordering::Relaxed) {
                    return;
                }
                if register_again().is_ok_and(|registered| registered) {
                    online.store(true, Ordering::Relaxed);
                    return;
                }
            }
        });
}

struct Item {
    events: async_channel::Sender<Event>,
    online: Arc<AtomicBool>,
    plain: Vec<ksni::Icon>,
    badged: Vec<ksni::Icon>,
    unread: u64,
}

impl Item {
    fn entry(label: &str, event: Event) -> ksni::MenuItem<Self> {
        ksni::menu::StandardItem {
            label: label.into(),
            activate: Box::new(move |item: &mut Self| {
                let _ = item.events.try_send(event.clone());
            }),
            ..Default::default()
        }
        .into()
    }
}

impl ksni::Tray for Item {
    fn id(&self) -> String {
        APP_ID.into()
    }

    fn title(&self) -> String {
        "PMail".into()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        if self.unread > 0 {
            self.badged.clone()
        } else {
            self.plain.clone()
        }
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: crate::newmail::tooltip(self.unread),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        let _ = self.events.try_send(Event::Open(None));
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        vec![
            Self::entry("Abrir PMail", Event::Open(None)),
            ksni::MenuItem::Separator,
            Self::entry("Sair", Event::Quit),
        ]
    }

    fn watcher_online(&self) {
        self.online.store(true, Ordering::Relaxed);
    }

    // `true`: the service stays up, waiting for the tray to come back.
    fn watcher_offline(&self, reason: ksni::OfflineReason) -> bool {
        self.online.store(false, Ordering::Relaxed);
        if matches!(reason, ksni::OfflineReason::Error(_)) {
            retry_registration(self.online.clone());
        }
        true
    }
}

pub(super) struct Handle {
    tray: ksni::blocking::Handle<Item>,
    online: Arc<AtomicBool>,
    /// Set once the notification server answers; never without one, and the icon still works.
    notifier: Arc<OnceLock<Notifier>>,
}

impl Handle {
    pub(super) fn online(&self) -> bool {
        self.online.load(Ordering::Relaxed) && HOSTED.load(Ordering::Relaxed)
    }

    pub(super) fn set_unread(&self, unread: u64) {
        // On a thread of its own: `update` waits for the service, which may be stuck registering while a bar restarts.
        let tray = self.tray.clone();
        let _ = std::thread::Builder::new()
            .name("pmail-tray-update".into())
            .spawn(move || {
                let _ = tray.update(|item| item.unread = unread);
            });
    }

    pub(super) fn notify(&self, notice: &Notice) {
        // On a thread of its own too: the notification server answers over the bus, and a stuck one must not hold
        // the next look at the mail.
        let notifier = self.notifier.clone();
        let notice = notice.clone();
        let _ = std::thread::Builder::new().name("pmail-notify".into()).spawn(move || {
            if let Some(notifier) = notifier.get()
                && let Err(error) = notifier.send(&notice)
            {
                eprintln!("pmail: the notification did not show: {error}");
            }
        });
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = self.tray.shutdown();
    }
}

/// Blocking: it talks to the session bus before it returns.
pub(super) fn start(events: async_channel::Sender<Event>, picture: &Picture) -> Result<Handle, String> {
    let online = Arc::new(AtomicBool::new(true));
    watch_hosts();
    let notifier = connect_notifications(events.clone());
    let item = Item {
        events,
        online: online.clone(),
        plain: vec![pixmap(&picture.plain)],
        badged: vec![pixmap(&picture.badged)],
        unread: 0,
    };
    // PMail may start before the bar: without a tray the service waits, and says so through `watcher_offline`.
    let tray = item
        .assume_sni_available(true)
        .spawn()
        .map_err(|error| error.to_string())?;
    Ok(Handle { tray, online, notifier })
}

/// Connects to the notification server on a thread of its own: the bus may first try to start one, which takes
/// seconds when there is none, and the icon goes up meanwhile.
fn connect_notifications(events: async_channel::Sender<Event>) -> Arc<OnceLock<Notifier>> {
    let notifier = Arc::new(OnceLock::new());
    let slot = notifier.clone();
    let _ = std::thread::Builder::new()
        .name("pmail-notifications".into())
        .spawn(move || {
            match Notifier::connect(move |message| {
                let _ = events.try_send(Event::Open(message));
            }) {
                Ok(connected) => {
                    let _ = slot.set(connected);
                }
                Err(error) => eprintln!("pmail: no notifications: {error}"),
            }
        });
    notifier
}

/// The icon in ARGB32, the order the protocol asks for. It does not depend on the installed icon theme.
fn pixmap(image: &image::RgbaImage) -> ksni::Icon {
    let mut data = image.as_raw().clone();
    for pixel in data.as_chunks_mut::<4>().0 {
        pixel.rotate_right(1);
    }
    ksni::Icon {
        width: i32::try_from(image.width()).unwrap_or(i32::MAX),
        height: i32::try_from(image.height()).unwrap_or(i32::MAX),
        data,
    }
}
