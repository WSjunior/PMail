//! Where the account waits between runs: its address in `google.json`, beside the EWS account's file, and its
//! refresh token in the system's keyring (the Secret Service on Linux, the Credential Manager on Windows), never in
//! a file.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::Error;

/// The keyring service the refresh token is kept under, one entry per address.
const SERVICE: &str = "PMail Google";

/// The account as its file keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kept {
    pub email: String,
    /// The person's name, as the account setup took it; the sender's name in what it sends.
    #[serde(default)]
    pub name: String,
}

/// `~/.config/pmail/google.json`.
#[must_use]
pub fn path() -> Option<PathBuf> {
    crate::oauth::config_dir().map(|dir| dir.join("google.json"))
}

/// The account the file at `path` keeps; none when there is no file.
///
/// # Errors
/// [`Error::Config`] when the file is there but unreadable.
pub fn read(path: &Path) -> Result<Option<Kept>, Error> {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str::<Kept>(&text)
            .map(Some)
            .map_err(|e| Error::Config(format!("{}: {e}", path.display()))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(Error::Config(format!("não li {}: {e}", path.display()))),
    }
}

/// Keeps the account's address and the person's name in the file at `path`.
///
/// # Errors
/// [`Error::Config`] when the file cannot be written.
pub fn write(path: &Path, email: &str, name: &str) -> Result<(), Error> {
    let failed = |e: std::io::Error| Error::Config(format!("não gravei {}: {e}", path.display()));
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).map_err(failed)?;
    }
    let kept = Kept {
        email: email.to_owned(),
        name: name.to_owned(),
    };
    let text = serde_json::to_string_pretty(&kept).map_err(|e| Error::Config(e.to_string()))?;
    std::fs::write(path, text).map_err(failed)
}

fn entry(email: &str) -> Result<keyring::Entry, Error> {
    keyring::Entry::new(SERVICE, email).map_err(|e| Error::Keyring(e.to_string()))
}

/// The account kept on this computer, without its token.
///
/// # Errors
/// Why its file could not be read.
pub fn kept() -> Result<Option<Kept>, Error> {
    path().map_or(Ok(None), |path| read(&path))
}

/// The account kept on this computer: its file and its refresh token.
///
/// # Errors
/// [`Error::Revoked`] when the address is kept but its token is gone from the keyring, else why either could not
/// be read.
pub fn load() -> Result<Option<(Kept, String)>, Error> {
    let Some(kept) = kept()? else {
        return Ok(None);
    };
    match entry(&kept.email)?.get_password() {
        Ok(refresh) => Ok(Some((kept, refresh))),
        Err(keyring::Error::NoEntry) => Err(Error::Revoked),
        Err(e) => Err(Error::Keyring(e.to_string())),
    }
}

/// Keeps a signed-in account: its token first, so a file never names an account without one.
///
/// # Errors
/// Why the keyring or the file refused.
pub fn save(email: &str, name: &str, refresh: &str) -> Result<(), Error> {
    entry(email)?
        .set_password(refresh)
        .map_err(|e| Error::Keyring(e.to_string()))?;
    let path = path().ok_or_else(|| Error::Config("sem HOME para guardar a conta".into()))?;
    write(&path, email, name)
}

/// Forgets the account: its file and its token.
///
/// # Errors
/// Why the keyring or the file refused.
pub fn forget(email: &str) -> Result<(), Error> {
    match entry(email)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => {}
        Err(e) => return Err(Error::Keyring(e.to_string())),
    }
    if let Some(path) = path() {
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(Error::Config(format!("não apaguei {}: {e}", path.display()))),
        }
    }
    Ok(())
}
