//! Starting the tray at login: an XDG autostart entry that runs this very binary.

use crate::error::Error;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The entry's file name under the autostart folder.
pub const FILE_NAME: &str = "dev.wsjunior.pmail.tray.desktop";

/// The autostart entry that starts `exe`.
///
/// # Errors
/// [`Error::Path`] when `exe` is not UTF-8, which a desktop entry cannot hold.
pub fn entry(exe: &Path) -> Result<String, Error> {
    let exe = exe.to_str().ok_or_else(|| Error::Path(exe.display().to_string()))?;
    Ok(format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=PMail (bandeja)\n\
         Comment=Mostra o PMail na bandeja e avisa quando chegam e-mails\n\
         Exec={}\n\
         Terminal=false\n\
         NoDisplay=true\n\
         X-GNOME-Autostart-enabled=true\n",
        exec_argument(exe)
    ))
}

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
pub fn folder(var: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let set = |name| var(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    set("XDG_CONFIG_HOME")
        .or_else(|| set("HOME").map(|home| home.join(".config")))
        .map(|config| config.join("autostart"))
}

/// Writes the entry for the running binary and answers its path.
///
/// # Errors
/// [`Error::NoHome`] without a config folder, [`Error::Io`] when the binary or the folder cannot be reached.
pub fn enable() -> Result<PathBuf, Error> {
    let folder = folder(|name| std::env::var_os(name)).ok_or(Error::NoHome)?;
    let exe = std::env::current_exe()?.canonicalize()?;
    std::fs::create_dir_all(&folder)?;
    let path = folder.join(FILE_NAME);
    std::fs::write(&path, entry(&exe)?)?;
    Ok(path)
}

/// Removes the entry; answers whether there was one.
///
/// # Errors
/// [`Error::NoHome`] without a config folder, [`Error::Io`] when the file is there and cannot be removed.
pub fn disable() -> Result<bool, Error> {
    let path = folder(|name| std::env::var_os(name))
        .ok_or(Error::NoHome)?
        .join(FILE_NAME);
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exec_line(text: &str) -> &str {
        text.lines().find_map(|l| l.strip_prefix("Exec=")).unwrap()
    }

    #[test]
    fn the_entry_starts_the_binary_at_login() {
        let text = entry(Path::new("/home/ana/.local/bin/pmail-tray")).unwrap();
        assert_eq!(
            text,
            "[Desktop Entry]\n\
             Type=Application\n\
             Name=PMail (bandeja)\n\
             Comment=Mostra o PMail na bandeja e avisa quando chegam e-mails\n\
             Exec=/home/ana/.local/bin/pmail-tray\n\
             Terminal=false\n\
             NoDisplay=true\n\
             X-GNOME-Autostart-enabled=true\n"
        );
    }

    #[test]
    fn a_path_with_spaces_is_quoted() {
        let text = entry(Path::new("/home/ana/meus programas/pmail-tray")).unwrap();
        assert_eq!(exec_line(&text), r#""/home/ana/meus programas/pmail-tray""#);
    }

    #[test]
    fn quoted_reserved_characters_are_escaped_for_the_entry() {
        // Inside quotes `"`, `$`, `` ` `` and `\` take a backslash, and the entry's own string escaping doubles every
        // backslash; `%` is a field code, written `%%`.
        let text = entry(Path::new("/opt/a $b\\c/100%/pmail-tray")).unwrap();
        assert_eq!(exec_line(&text), r#""/opt/a \\$b\\\\c/100%%/pmail-tray""#);
    }

    #[test]
    fn a_percent_outside_quotes_is_doubled() {
        let text = entry(Path::new("/opt/100%/pmail-tray")).unwrap();
        assert_eq!(exec_line(&text), "/opt/100%%/pmail-tray");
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
}
