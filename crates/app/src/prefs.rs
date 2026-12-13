//! What the settings screen keeps, with Thunderbird's defaults, in `settings.json` beside the account file.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The person's settings. A field missing from the file takes its default, so an older file still loads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
#[expect(clippy::struct_excessive_bools, reason = "each is one of Thunderbird's checkboxes")]
pub struct Prefs {
    /// The account's name in the sidebar; empty shows its address.
    pub name: String,
    pub full_name: String,
    pub email: String,
    pub signature: String,
    /// Check for new mail every `minutes`.
    pub check_on: bool,
    pub minutes: u32,
    /// Deleting removes the message at once instead of moving it to the Trash.
    pub delete_now: bool,
    pub sign_replies: bool,
    pub sign_forwards: bool,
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
            name: String::new(),
            full_name: String::new(),
            email: String::new(),
            signature: String::new(),
            check_on: true,
            minutes: 10,
            delete_now: false,
            sign_replies: true,
            sign_forwards: false,
            auto_read: true,
            read_delay: false,
            read_seconds: 5,
            confirm_send: true,
        }
    }
}

impl Prefs {
    /// The signature under what the person writes, after Thunderbird's `-- ` line; empty without one.
    #[must_use]
    pub fn signature_block(&self) -> String {
        if self.signature.trim().is_empty() {
            String::new()
        } else {
            format!("\n\n-- \n{}", self.signature)
        }
    }

    /// The settings in `path`; the defaults when there is no file or it does not parse.
    #[must_use]
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// Writes the settings to `path`, making its folder.
    ///
    /// # Errors
    /// Why the folder or the file would not write.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let failed = |e: std::io::Error| format!("não gravei {}: {e}", path.display());
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder).map_err(failed)?;
        }
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        // Written beside it, then put in its place: a write cut short never leaves half a file behind.
        let fresh = path.with_extension("json.new");
        std::fs::write(&fresh, text).map_err(failed)?;
        std::fs::rename(&fresh, path).map_err(failed)
    }
}

/// `settings.json` in PMail's configuration folder.
#[must_use]
pub fn path() -> Option<PathBuf> {
    let var = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    var("XDG_CONFIG_HOME")
        .or_else(|| var("HOME").map(|home| home.join(".config")))
        .map(|config| config.join("pmail").join("settings.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("pmail-prefs-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        folder.join("pmail").join("settings.json")
    }

    #[test]
    fn saved_settings_load_back() {
        let path = scratch("round-trip");
        let prefs = Prefs {
            signature: "Ana".into(),
            minutes: 3,
            ..Prefs::default()
        };
        prefs.save(&path).unwrap();

        assert_eq!(Prefs::load(&path), prefs);
    }

    #[test]
    fn a_missing_file_gives_thunderbirds_defaults() {
        assert_eq!(Prefs::load(&scratch("missing")), Prefs::default());
    }

    #[test]
    fn a_file_without_a_field_takes_its_default() {
        let path = scratch("partial");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, r#"{"signature":"Ana"}"#).unwrap();

        assert!(Prefs::load(&path).confirm_send);
    }

    #[test]
    fn the_signature_follows_the_dash_line() {
        let prefs = Prefs {
            signature: "Ana".into(),
            ..Prefs::default()
        };

        assert_eq!(prefs.signature_block(), "\n\n-- \nAna");
    }

    #[test]
    fn no_signature_adds_nothing() {
        assert_eq!(Prefs::default().signature_block(), "");
    }
}
