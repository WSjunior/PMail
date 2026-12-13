//! The logins' key: 32 random bytes in `key.bin`, readable by its owner only, as Thunderbird keeps the key of
//! `logins.json` in `key4.db` beside it. Each secret is sealed with AES-256-GCM under a fresh nonce.

use std::path::Path;

use aes_gcm::aead::{Aead as _, KeyInit as _};
use aes_gcm::{Aes256Gcm, Nonce};

use crate::Error;

const NONCE: usize = 12;

pub struct Key(Aes256Gcm);

impl Key {
    pub fn fresh() -> Result<Self, Error> {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).map_err(|e| Error::Key(e.to_string()))?;
        Ok(Self::from_bytes(&bytes))
    }

    fn from_bytes(bytes: &[u8; 32]) -> Self {
        Self(Aes256Gcm::new(bytes.into()))
    }

    /// The key in `path`, or a fresh one written there.
    pub fn load_or_create(path: &Path) -> Result<Self, Error> {
        match std::fs::read(path) {
            Ok(bytes) => Self::from_file(path, bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::create(path),
            Err(e) => Err(Error::File {
                path: path.display().to_string(),
                source: e,
            }),
        }
    }

    fn from_file(path: &Path, bytes: Vec<u8>) -> Result<Self, Error> {
        let bytes: [u8; 32] = bytes.try_into().map_err(|_| Error::Key(path.display().to_string()))?;
        Ok(Self::from_bytes(&bytes))
    }

    /// A fresh key written to `path`, which was not there when read. The window and the tray may both get here on
    /// the first start: the key is written whole to a file of its own beside `path` and linked into place, so no one
    /// reads a short key, and the one that loses the race reads the winner's.
    fn create(path: &Path) -> Result<Self, Error> {
        let failed = |at: &Path, source| Error::File {
            path: at.display().to_string(),
            source,
        };
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).map_err(|e| Error::Key(e.to_string()))?;
        let mut tag = [0u8; 8];
        getrandom::fill(&mut tag).map_err(|e| Error::Key(e.to_string()))?;
        let name = format!(
            ".{}.{:016x}.tmp",
            path.file_name().map_or_else(|| "key".into(), |n| n.to_string_lossy()),
            u64::from_le_bytes(tag)
        );
        let temp = path.with_file_name(name);
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let written = options.open(&temp).and_then(|mut file| {
            std::io::Write::write_all(&mut file, &bytes)?;
            file.sync_all()
        });
        let linked = written.and_then(|()| std::fs::hard_link(&temp, path));
        let _ = std::fs::remove_file(&temp);
        match linked {
            Ok(()) => Ok(Self::from_bytes(&bytes)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                Self::from_file(path, std::fs::read(path).map_err(|e| failed(path, e))?)
            }
            Err(e) => Err(failed(path, e)),
        }
    }

    /// The nonce followed by the sealed secret.
    pub fn seal(&self, secret: &str) -> Result<Vec<u8>, Error> {
        let mut nonce = [0u8; NONCE];
        getrandom::fill(&mut nonce).map_err(|e| Error::Key(e.to_string()))?;
        let sealed = self
            .0
            .encrypt(&Nonce::from(nonce), secret.as_bytes())
            .map_err(|_| Error::Decrypt)?;
        Ok([nonce.as_slice(), &sealed].concat())
    }

    pub fn open(&self, sealed: &[u8]) -> Result<String, Error> {
        let (nonce, body) = sealed.split_at_checked(NONCE).ok_or(Error::Decrypt)?;
        let nonce: [u8; NONCE] = nonce.try_into().map_err(|_| Error::Decrypt)?;
        let plain = self.0.decrypt(&Nonce::from(nonce), body).map_err(|_| Error::Decrypt)?;
        String::from_utf8(plain).map_err(|_| Error::Decrypt)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_written_by_another_process_meanwhile_is_read_not_an_error() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("key.bin");
        // The other process (the tray, or the window) wrote its key between this one's read and its create.
        let theirs = Key::load_or_create(&path).unwrap();

        let ours = Key::create(&path);

        let sealed = theirs.seal("segredo").unwrap();
        assert_eq!(ours.and_then(|k| k.open(&sealed)).ok().as_deref(), Some("segredo"));
    }
}
