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
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            auto_read: true,
            read_delay: false,
            read_seconds: 5,
            confirm_send: true,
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
