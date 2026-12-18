//! The settings that are the app's rather than an account's, with Thunderbird's defaults: kept as one JSON value in
//! the profile's `prefs` table, under [`KEY`], as Thunderbird keeps them in `prefs.js`.

use serde::{Deserialize, Serialize};

/// The key the settings are kept under in the profile's `prefs` table.
pub const KEY: &str = "app.settings";

/// The person's settings. A field missing from what is kept takes its default, so older settings still load.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Prefs {
    /// Mark a message read when it is shown, at once or after `read_seconds`.
    pub auto_read: bool,
    pub read_delay: bool,
    pub read_seconds: u32,
    /// Ask before a keyboard shortcut sends.
    pub confirm_send: bool,
    /// PMail in the tray and at login.
    pub desktop: Desktop,
    /// What PMail does with a new version.
    pub updates: Updates,
    /// What agents (Claude Code, Codex, Antigravity) may do through the `pmail` commands.
    pub agents: Agents,
}

/// What agents may do, and which one answers in the window's assistant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Agents {
    /// Send mail; without it "enviar" opens a draft for the person to send.
    pub send: bool,
    /// Move, archive and delete (always to the trash).
    pub move_delete: bool,
    /// Read and change the Exchange organization and its directory through `pmail admin`.
    pub admin: bool,
    /// The agent the assistant panel runs.
    pub assistant: Agent,
}

impl Default for Agents {
    fn default() -> Self {
        Self {
            send: false,
            move_delete: true,
            admin: false,
            assistant: Agent::default(),
        }
    }
}

impl Agents {
    /// What the `pmail` commands are allowed.
    #[must_use]
    pub fn allowed(&self) -> crate::cli::Allowed {
        crate::cli::Allowed {
            send: self.send,
            move_delete: self.move_delete,
            admin: self.admin,
        }
    }
}

/// An agent PMail knows how to install into and to run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Agent {
    #[default]
    Claude,
    Codex,
    Antigravity,
}

/// PMail beside its window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Desktop {
    /// Closing the window leaves PMail in the tray, syncing and announcing new mail.
    pub keep_in_tray: bool,
    /// Start PMail in the tray when the person logs in.
    pub start_at_login: bool,
}

impl Default for Desktop {
    fn default() -> Self {
        Self {
            keep_in_tray: true,
            start_at_login: false,
        }
    }
}

/// What PMail does with a new version, as Thunderbird's update choice.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Updates {
    /// Download it, check it and install it without asking.
    #[default]
    Install,
    /// Say there is one and let the person install it.
    Ask,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            auto_read: true,
            read_delay: false,
            read_seconds: 5,
            confirm_send: true,
            desktop: Desktop::default(),
            updates: Updates::default(),
            agents: Agents::default(),
        }
    }
}

impl Prefs {
    /// The settings kept as `text`; the defaults when there are none or they do not parse.
    #[must_use]
    pub fn parse(text: Option<&str>) -> Self {
        text.and_then(|text| serde_json::from_str(text).ok())
            .unwrap_or_default()
    }

    /// The settings as they are kept.
    #[must_use]
    pub fn render(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

/// The signature under what the person writes, after Thunderbird's `-- ` line; empty without one.
#[must_use]
pub fn signature_block(signature: &str) -> String {
    if signature.trim().is_empty() {
        String::new()
    } else {
        format!("\n\n-- \n{signature}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kept_settings_load_back() {
        let prefs = Prefs {
            read_seconds: 3,
            ..Prefs::default()
        };

        assert_eq!(Prefs::parse(Some(&prefs.render())), prefs);
    }

    #[test]
    fn no_settings_give_thunderbirds_defaults() {
        assert_eq!(Prefs::parse(None), Prefs::default());
    }

    #[test]
    fn settings_without_a_field_take_its_default() {
        assert!(Prefs::parse(Some(r#"{"autoRead":false}"#)).confirm_send);
    }

    #[test]
    fn the_signature_follows_the_dash_line() {
        assert_eq!(signature_block("Ana"), "\n\n-- \nAna");
    }

    #[test]
    fn no_signature_adds_nothing() {
        assert_eq!(signature_block("  "), "");
    }
}
