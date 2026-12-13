//! One tray per session: a lock file under `$XDG_RUNTIME_DIR` that the first process holds until it ends.

use crate::error::Error;
use std::ffi::OsString;
use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};

/// The lock file's name.
const FILE_NAME: &str = "pmail-tray.lock";

/// The lock file: under `$XDG_RUNTIME_DIR`, else the temporary folder with the user's name. `var` reads the
/// environment.
pub fn lock_path(var: impl Fn(&str) -> Option<OsString>) -> PathBuf {
    let set = |name| var(name).filter(|v| !v.is_empty());
    if let Some(dir) = set("XDG_RUNTIME_DIR") {
        return PathBuf::from(dir).join(FILE_NAME);
    }
    let user = set("USER").map_or_else(|| "user".into(), |u| u.to_string_lossy().into_owned());
    std::env::temp_dir().join(format!("pmail-tray-{user}.lock"))
}

/// Takes the lock at `path`: `Some` holds it until dropped, `None` means another tray holds it.
///
/// # Errors
/// [`Error::Io`] when the file cannot be opened or locked for another reason.
pub fn claim(path: &Path) -> Result<Option<File>, Error> {
    let file = File::options().create(true).truncate(false).write(true).open(path)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_claim_finds_the_lock_taken_until_the_first_ends() {
        let path = std::env::temp_dir().join(format!("pmail-tray-test-{}.lock", std::process::id()));
        let first = claim(&path).unwrap();
        assert!(first.is_some());
        assert!(claim(&path).unwrap().is_none());
        drop(first);
        assert!(claim(&path).unwrap().is_some());
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn the_lock_lives_in_the_runtime_dir() {
        let path = lock_path(|name| (name == "XDG_RUNTIME_DIR").then(|| "/run/user/1000".into()));
        assert_eq!(path, PathBuf::from("/run/user/1000/pmail-tray.lock"));
    }
}
