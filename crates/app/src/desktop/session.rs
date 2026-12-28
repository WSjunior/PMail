//! The desktop session the service works in: where its windows open and its tray shows. The service may be started
//! where there is none (an agent's shell runs a command), and learns of it from the first window or login that has one.

use std::process::Command;

use serde::{Deserialize, Serialize};

/// The variables that place a program in a desktop session on Linux; Windows needs none.
const NAMES: [&str; 7] = [
    "WAYLAND_DISPLAY",
    "DISPLAY",
    "XAUTHORITY",
    "XDG_SESSION_ID",
    "XDG_SESSION_TYPE",
    "XDG_CURRENT_DESKTOP",
    "HYPRLAND_INSTANCE_SIGNATURE",
];

/// A desktop session, by the variables that name it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    vars: Vec<(String, String)>,
}

impl Session {
    /// The one this process runs in.
    #[must_use]
    pub fn here() -> Self {
        Self::of(|name| std::env::var(name).ok())
    }

    fn of(var: impl Fn(&str) -> Option<String>) -> Self {
        Self {
            vars: NAMES
                .iter()
                .filter_map(|name| Some(((*name).to_owned(), var(name).filter(|value| !value.is_empty())?)))
                .collect(),
        }
    }

    /// The compositor's socket, as `WAYLAND_DISPLAY` names it.
    #[must_use]
    pub fn display(&self) -> Option<&str> {
        self.vars
            .iter()
            .find(|(name, _)| name == "WAYLAND_DISPLAY")
            .map(|(_, value)| value.as_str())
    }

    /// Makes `start` run in this session.
    pub fn place(&self, start: &mut Command) {
        for (name, value) in self.vars.iter().filter(|(name, _)| NAMES.contains(&name.as_str())) {
            start.env(name, value);
        }
    }
}

/// Runs `ended` when the compositor at `display` goes: the session is over, and a service left behind would hold the
/// profile with a tray and windows of a desktop that is gone. Any client learns it by its connection closing.
#[cfg(target_os = "linux")]
pub fn watch(display: &str, ended: impl FnOnce() + Send + 'static) {
    use std::io::Read as _;
    // An absolute name stands by itself: joining keeps only it.
    let socket = std::path::PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_default()).join(display);
    let watching = std::thread::Builder::new().name("pmail-session".into()).spawn(move || {
        let Ok(mut compositor) = std::os::unix::net::UnixStream::connect(&socket) else {
            eprintln!("pmail: no compositor at {}", socket.display());
            return;
        };
        // It says nothing to a client that asks nothing: the read ends with the connection.
        while compositor.read(&mut [0; 64]).is_ok_and(|read| read > 0) {}
        ended();
    });
    if let Err(error) = watching {
        eprintln!("pmail: no thread to follow the session ({error})");
    }
}

/// The system ends a session's programs with it.
#[cfg(not(target_os = "linux"))]
pub fn watch(_display: &str, _ended: impl FnOnce() + Send + 'static) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_is_named_by_the_variables_that_are_set() {
        let session = Session::of(|name| match name {
            "WAYLAND_DISPLAY" => Some("wayland-1".into()),
            "DISPLAY" => Some(String::new()),
            _ => None,
        });

        assert_eq!(session.display(), Some("wayland-1"));
        assert_eq!(session.vars.len(), 1);
    }

    #[test]
    fn a_shell_outside_a_desktop_has_no_display() {
        assert_eq!(Session::of(|_| None).display(), None);
    }
}
