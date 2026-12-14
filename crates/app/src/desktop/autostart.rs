//! Starting PMail at login, in the background (`--background`: the tray and the sync, no window). On Linux an XDG
//! autostart entry; on Windows a value under the user's `Run` key.

use super::Error;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The argument that starts PMail without its window.
pub const BACKGROUND: &str = "--background";

// The XDG entry: Windows starts PMail from its `Run` key instead.
#[cfg(not(windows))]
/// The entry's file name under the autostart folder.
const FILE_NAME: &str = "dev.wsjunior.pmail.desktop";

/// The entry the separate tray program wrote before it joined the app.
const LEGACY_FILE_NAME: &str = "dev.wsjunior.pmail.tray.desktop";

// The XDG entry: Windows starts PMail from its `Run` key instead.
#[cfg(any(not(windows), test))]
/// The autostart entry that starts `exe` in the background.
///
/// # Errors
/// [`Error::Path`] when `exe` is not UTF-8, which a desktop entry cannot hold.
fn entry(exe: &Path) -> Result<String, Error> {
    let exe = exe.to_str().ok_or_else(|| Error::Path(exe.display().to_string()))?;
    Ok(format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=PMail\n\
         Comment=Mostra o PMail na bandeja e avisa quando chegam e-mails\n\
         Exec={} {BACKGROUND}\n\
         Icon={}\n\
         Terminal=false\n\
         NoDisplay=true\n\
         X-GNOME-Autostart-enabled=true\n",
        exec_argument(exe),
        super::APP_ID,
    ))
}

// The XDG entry: Windows starts PMail from its `Run` key instead.
#[cfg(any(not(windows), test))]
/// `program` as the first argument of an `Exec` key (Desktop Entry Specification, "The Exec key").
fn exec_argument(program: &str) -> String {
    const RESERVED: &[char] = &[
        ' ', '\t', '\n', '"', '\'', '\\', '>', '<', '~', '|', '&', ';', '$', '*', '?', '#', '(', ')', '`',
    ];
    let quoted = if program.contains(RESERVED) {
        let mut arg = String::from('"');
        for ch in program.chars() {
            if matches!(ch, '"' | '`' | '$' | '\\') {
                arg.push('\\');
            }
            arg.push(ch);
        }
        arg.push('"');
        arg
    } else {
        program.to_owned()
    };
    // The key's value is itself a string whose backslashes are escaped, and `%` starts a field code.
    quoted.replace('\\', "\\\\").replace('%', "%%")
}

/// The autostart folder: `$XDG_CONFIG_HOME/autostart`, else `~/.config/autostart`. `var` reads the environment.
fn folder(var: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let set = |name| var(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    set("XDG_CONFIG_HOME")
        .or_else(|| set("HOME").map(|home| home.join(".config")))
        .map(|config| config.join("autostart"))
}

/// Removes `name` from `folder`; answers whether it was there.
fn remove(folder: &Path, name: &str) -> Result<bool, Error> {
    match std::fs::remove_file(folder.join(name)) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

/// Removes the separate tray program's entry; answers whether it started at login, so the setting keeps that choice.
///
/// # Errors
/// [`Error::NoHome`] without a config folder, [`Error::Io`] when the file is there and cannot be removed.
pub fn take_legacy() -> Result<bool, Error> {
    if cfg!(target_os = "linux") {
        remove(
            &folder(|name| std::env::var_os(name)).ok_or(Error::NoHome)?,
            LEGACY_FILE_NAME,
        )
    } else {
        Ok(false)
    }
}

/// Makes PMail start at login, or stop starting, as `enabled` says, for the running binary.
///
/// # Errors
/// When the entry cannot be written or removed.
pub fn set(enabled: bool) -> Result<(), Error> {
    #[cfg(target_os = "windows")]
    {
        windows::set(enabled)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let folder = folder(|name| std::env::var_os(name)).ok_or(Error::NoHome)?;
        if enabled {
            let exe = std::env::current_exe()?.canonicalize()?;
            std::fs::create_dir_all(&folder)?;
            std::fs::write(folder.join(FILE_NAME), entry(&exe)?)?;
        } else {
            remove(&folder, FILE_NAME)?;
        }
        Ok(())
    }
}

#[cfg(target_os = "windows")]
mod windows {
    use super::{BACKGROUND, Error};

    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const VALUE: &str = "PMail";

    pub(super) fn set(enabled: bool) -> Result<(), Error> {
        let fail = |e: windows::core::Error| Error::Io(std::io::Error::other(e));
        let run = windows_registry::CURRENT_USER.create(RUN).map_err(fail)?;
        if enabled {
            let exe = std::env::current_exe()?;
            run.set_string(VALUE, format!("\"{}\" {BACKGROUND}", exe.display()))
                .map_err(fail)
        } else {
            // A value already gone is what was asked.
            let _ = run.remove_value(VALUE);
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exec_line(text: &str) -> &str {
        text.lines().find_map(|l| l.strip_prefix("Exec=")).unwrap()
    }

    #[test]
    fn the_entry_starts_the_binary_in_the_background_at_login() {
        let text = entry(Path::new("/home/ana/.local/bin/pmail")).unwrap();
        assert_eq!(
            text,
            "[Desktop Entry]\n\
             Type=Application\n\
             Name=PMail\n\
             Comment=Mostra o PMail na bandeja e avisa quando chegam e-mails\n\
             Exec=/home/ana/.local/bin/pmail --background\n\
             Icon=dev.wsjunior.pmail\n\
             Terminal=false\n\
             NoDisplay=true\n\
             X-GNOME-Autostart-enabled=true\n"
        );
    }

    #[test]
    fn a_path_with_spaces_is_quoted() {
        let text = entry(Path::new("/home/ana/meus programas/pmail")).unwrap();
        assert_eq!(exec_line(&text), r#""/home/ana/meus programas/pmail" --background"#);
    }

    #[test]
    fn quoted_reserved_characters_are_escaped_for_the_entry() {
        // Inside quotes `"`, `$`, `` ` `` and `\` take a backslash, and the entry's own string escaping doubles every
        // backslash; `%` is a field code, written `%%`.
        let text = entry(Path::new("/opt/a $b\\c/100%/pmail")).unwrap();
        assert_eq!(exec_line(&text), r#""/opt/a \\$b\\\\c/100%%/pmail" --background"#);
    }

    #[test]
    fn a_percent_outside_quotes_is_doubled() {
        let text = entry(Path::new("/opt/100%/pmail")).unwrap();
        assert_eq!(exec_line(&text), "/opt/100%%/pmail --background");
    }

    #[test]
    fn the_folder_follows_xdg_config_home_then_home() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |name: &str| pairs.iter().find(|(k, _)| *k == name).map(|(_, v)| OsString::from(v))
        };
        assert_eq!(
            folder(env(&[("XDG_CONFIG_HOME", "/c"), ("HOME", "/h")])),
            Some(PathBuf::from("/c/autostart"))
        );
        assert_eq!(
            folder(env(&[("XDG_CONFIG_HOME", ""), ("HOME", "/h")])),
            Some(PathBuf::from("/h/.config/autostart"))
        );
        assert_eq!(folder(env(&[])), None);
    }

    #[test]
    fn removing_an_entry_says_whether_it_was_there() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(LEGACY_FILE_NAME), "x").unwrap();
        assert!(remove(dir.path(), LEGACY_FILE_NAME).unwrap());
        assert!(!remove(dir.path(), LEGACY_FILE_NAME).unwrap());
    }
}
