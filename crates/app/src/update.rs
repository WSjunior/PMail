//! Updating PMail itself from the `latest` release on GitHub, which CI publishes on every push to main (as Hangar's
//! desktop app does). Only the release's manifest is read, through its download address (no API quota): at start and
//! every minute. Installing downloads this platform's binary, checks its sha256 against the manifest and swaps the
//! file, keeping the previous one as `<exe>.old`. A restart runs the new binary and waits for it to say it is up;
//! when it does not, the previous one goes back in place and this process carries on.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;

/// The release this build is (`0.1.0.412`, see `build.rs`).
pub const CURRENT: &str = env!("PMAIL_RELEASE");

/// Where the release's files are downloaded from.
const RELEASE: &str = "https://github.com/WSjunior/PMail/releases/download/latest";

/// The manifest CI uploads last, once every binary is up.
const MANIFEST: &str = "pmail-latest.json";

/// How often a running PMail looks for a new version: the manifest is a few hundred bytes from a CDN, and a version
/// published is wanted at once.
pub const EVERY: Duration = Duration::from_mins(1);

/// The variable a restarted PMail finds the file to write its process id in, as its sign of life.
const ALIVE_ENV: &str = "PMAIL_ALIVE";

/// How long a restarted PMail has to say it is up: a cold GPUI window on a slow disk takes seconds.
const ALIVE_WAIT: Duration = Duration::from_secs(30);

/// Where an update stands, as the window shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stage {
    /// A newer version, left to the person: the settings ask so, or PMail cannot replace its own binary.
    Available { version: String, installable: bool },
    /// Being downloaded and put in place.
    Installing(String),
    /// In place on disk; the running PMail is still the previous one until it restarts.
    Ready(String),
    /// The last attempt failed, and why.
    Failed(String),
}

/// What the window's update buttons ask of the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    Install,
    Restart,
}

/// The app's word to the window about updates: the stage to show, if any, and where its buttons' asks go.
pub struct Banner {
    pub stage: Option<Stage>,
    asks: async_channel::Sender<Ask>,
}

impl gpui_kit::Global for Banner {}

impl Banner {
    #[must_use]
    pub fn new(asks: async_channel::Sender<Ask>) -> Self {
        Self { stage: None, asks }
    }

    /// Hands `ask` to the app.
    pub fn ask(&self, ask: Ask) {
        let _ = self.asks.try_send(ask);
    }
}

/// Why an update did not go through.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("a consulta falhou: {0}")]
    Network(#[from] ureq::Error),
    #[error("o manifesto da versão nova não foi entendido: {0}")]
    Manifest(String),
    #[error("o arquivo baixado não confere com o manifesto")]
    Checksum,
    #[error("o PMail não pôde ser trocado: {0}")]
    Swap(#[from] std::io::Error),
    #[error("a versão nova não abriu: {0}")]
    Start(String),
}

/// The release's manifest: its version and each file's sha256.
#[derive(Debug, Deserialize)]
struct Manifest {
    version: String,
    files: HashMap<String, String>,
}

/// A version newer than this one, for this platform.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub version: String,
    pub url: String,
    pub sha256: String,
}

/// This platform's binary in the release; none where CI builds none.
fn asset() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Some("pmail-linux-x86_64"),
        ("windows", "x86_64") => Some("pmail-windows-x86_64.exe"),
        _ => None,
    }
}

/// Whether `remote` is a later release than `local`, number by number; text that is no version is never newer.
#[must_use]
pub fn newer(remote: &str, local: &str) -> bool {
    let parse = |v: &str| v.split('.').map(str::parse::<u64>).collect::<Result<Vec<_>, _>>().ok();
    matches!((parse(remote), parse(local)), (Some(r), Some(l)) if r > l)
}

/// What `manifest`, published under `base`, offers a PMail at `current` on the platform whose binary is `asset`.
fn offer(manifest: &Manifest, base: &str, current: &str, asset: &str) -> Option<Offer> {
    let sha256 = manifest.files.get(asset)?;
    newer(&manifest.version, current).then(|| Offer {
        version: manifest.version.clone(),
        url: format!("{base}/{asset}"),
        sha256: sha256.to_lowercase(),
    })
}

/// The address the release is read from: `PMAIL_UPDATE_URL` points at a local stand-in, for trying an update.
fn base() -> String {
    std::env::var("PMAIL_UPDATE_URL").unwrap_or_else(|_| RELEASE.to_owned())
}

/// Reads the release's manifest and answers the version it offers, if any.
///
/// # Errors
/// [`Error::Network`] when the release cannot be read, [`Error::Manifest`] when it does not parse.
pub fn check() -> Result<Option<Offer>, Error> {
    let Some(asset) = asset() else {
        return Ok(None);
    };
    let base = base();
    let text = crate::net::agent(Duration::from_secs(30))
        .get(&format!("{base}/{MANIFEST}"))
        .call()?
        .body_mut()
        .read_to_string()?;
    let manifest: Manifest = serde_json::from_str(&text).map_err(|e| Error::Manifest(e.to_string()))?;
    Ok(offer(&manifest, &base, CURRENT, asset))
}

/// The binary `offer` names.
///
/// # Errors
/// [`Error::Network`] when it cannot be downloaded.
pub fn download(offer: &Offer) -> Result<Vec<u8>, Error> {
    // A release binary is tens of megabytes: minutes on a slow line.
    crate::net::agent(Duration::from_mins(15))
        .get(&offer.url)
        .call()?
        .body_mut()
        .with_config()
        .limit(512 * 1024 * 1024)
        .read_to_vec()
        .map_err(Error::from)
}

/// `bytes`' sha256, in lowercase hex.
fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    ring::digest::digest(&ring::digest::SHA256, bytes).as_ref().iter().fold(
        String::with_capacity(64),
        |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        },
    )
}

fn sibling(exe: &Path, suffix: &str) -> PathBuf {
    let mut name: OsString = exe.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// Whether PMail may replace `exe`: a binary a package manager installed under a system folder is not this user's.
#[must_use]
pub fn writable(exe: &Path) -> bool {
    let probe = sibling(exe, ".probe");
    let made = std::fs::File::create(&probe).is_ok();
    let _ = std::fs::remove_file(&probe);
    made
}

/// Checks `bytes` against `sha256` and puts them in place of `exe`, keeping the binary they replace; answers where.
/// With `kept`, the running binary an earlier update already put aside, that one stays kept: `exe` is then a version
/// that never ran, and is simply replaced.
///
/// # Errors
/// [`Error::Checksum`] when the bytes are not the release's, [`Error::Swap`] when a file cannot be written or moved;
/// `exe` is then as it was.
pub fn swap(exe: &Path, bytes: &[u8], sha256: &str, kept: Option<&Path>) -> Result<PathBuf, Error> {
    use std::io::Write as _;
    if sha256_hex(bytes) != sha256 {
        return Err(Error::Checksum);
    }
    let new = sibling(exe, ".new");
    let old = kept.map_or_else(|| old_path(exe), Path::to_path_buf);
    let place = || -> std::io::Result<()> {
        let mut file = std::fs::File::create(&new)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755))?;
        }
        if kept.is_some() {
            return std::fs::rename(&new, exe);
        }
        #[cfg(unix)]
        {
            // A second name for the running binary, not a rename: between two renames the app's path would be
            // empty. A link moves no bytes; a filesystem without links gets a copy.
            let _ = std::fs::remove_file(&old);
            if std::fs::hard_link(exe, &old).is_err() {
                std::fs::copy(exe, &old)?;
            }
            std::fs::rename(&new, exe)?;
        }
        // On Windows a running executable cannot be overwritten, but it can be renamed.
        #[cfg(windows)]
        {
            std::fs::rename(exe, &old)?;
            if let Err(error) = std::fs::rename(&new, exe) {
                std::fs::rename(&old, exe)?;
                return Err(error);
            }
        }
        Ok(())
    };
    // A swap that failed leaves no downloaded binary beside the app.
    place().inspect_err(|_| {
        let _ = std::fs::remove_file(&new);
    })?;
    Ok(old)
}

/// Where the running binary is kept during the swap.
#[cfg(not(windows))]
fn old_path(exe: &Path) -> PathBuf {
    sibling(exe, ".old")
}

/// On Windows an `.old` that is still a live process's image (a previous version that has not ended) cannot be
/// removed, and renaming the app onto it is refused: leftovers go when they can, and a stuck one yields the name.
#[cfg(windows)]
fn old_path(exe: &Path) -> PathBuf {
    // NTFS ignores case: `current_exe` may spell the name otherwise than the disk does.
    let prefix = format!("{}.old", exe.file_name().unwrap_or_default().to_string_lossy()).to_lowercase();
    if let Some(entries) = exe.parent().and_then(|dir| std::fs::read_dir(dir).ok()) {
        for entry in entries
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().to_lowercase().starts_with(&prefix))
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    let old = sibling(exe, ".old");
    if matches!(old.try_exists(), Ok(false)) {
        return old;
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    sibling(exe, &format!(".old-{stamp}"))
}

/// Puts the binary `swap` kept back in place of `exe`.
///
/// # Errors
/// When the file cannot be moved.
pub fn rollback(exe: &Path, old: &Path) -> std::io::Result<()> {
    // On Windows the new binary may still be mapped by a process that did not end: it is removed first, which the
    // rename onto it would refuse.
    #[cfg(windows)]
    {
        let _ = std::fs::remove_file(exe);
    }
    std::fs::rename(old, exe)
}

/// Whether `exe` runs on this system: it prints its help and ends. A binary built for a newer system library fails here.
///
/// # Errors
/// [`Error::Start`] when it does not run, or ends in failure.
pub fn try_out(exe: &Path) -> Result<(), Error> {
    let out = std::process::Command::new(exe)
        .arg("ajuda")
        .output()
        .map_err(|e| Error::Start(e.to_string()))?;
    if out.status.success() {
        return Ok(());
    }
    Err(Error::Start(String::from_utf8_lossy(&out.stderr).trim().to_owned()))
}

/// Starts `exe` with `args` and waits for its sign of life; a PMail that ends, or says nothing in [`ALIVE_WAIT`], is
/// stopped and reported.
///
/// # Errors
/// [`Error::Start`] when it did not start or did not say it is up.
pub fn start_and_wait(exe: &Path, args: &[OsString]) -> Result<(), Error> {
    let signal = sibling(exe, ".alive");
    let _ = std::fs::remove_file(&signal);
    let mut child = std::process::Command::new(exe)
        .args(args)
        .env(ALIVE_ENV, &signal)
        .spawn()
        .map_err(|e| Error::Start(e.to_string()))?;
    let deadline = std::time::Instant::now() + ALIVE_WAIT;
    let answer = loop {
        // The process id, not the file alone: a file left by an earlier start does not count.
        if std::fs::read_to_string(&signal).is_ok_and(|pid| pid.trim() == child.id().to_string()) {
            break Ok(());
        }
        match child.try_wait() {
            Ok(None) if std::time::Instant::now() < deadline => {}
            Ok(None) => break Err(format!("sem sinal de vida em {} s", ALIVE_WAIT.as_secs())),
            Ok(Some(status)) => break Err(format!("saiu sem sinal de vida ({status})")),
            Err(error) => break Err(error.to_string()),
        }
        std::thread::sleep(Duration::from_millis(250));
    };
    let _ = std::fs::remove_file(&signal);
    if answer.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    answer.map_err(Error::Start)
}

/// Called by a restarted PMail once it is up: the sign of life the previous one waits for.
pub fn report_alive() {
    if let Some(path) = std::env::var_os(ALIVE_ENV) {
        let _ = std::fs::write(path, std::process::id().to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(version: &str, files: &[(&str, &str)]) -> Manifest {
        Manifest {
            version: version.to_owned(),
            files: files.iter().map(|(n, s)| ((*n).to_owned(), (*s).to_owned())).collect(),
        }
    }

    #[test]
    fn a_later_commit_count_is_newer() {
        assert!(newer("0.1.0.413", "0.1.0.412"));
    }

    #[test]
    fn the_same_or_an_earlier_release_is_not_newer() {
        assert!(!newer("0.1.0.412", "0.1.0.412") && !newer("0.1.0.99", "0.1.0.412"));
    }

    #[test]
    fn versions_compare_by_number_not_text() {
        assert!(newer("0.1.0.1000", "0.1.0.999"));
    }

    #[test]
    fn a_build_without_git_takes_any_release() {
        assert!(newer("0.1.0.5", "0.1.0"));
    }

    #[test]
    fn text_that_is_no_version_is_never_newer() {
        assert!(!newer("latest", "0.1.0.1"));
    }

    #[test]
    fn a_newer_manifest_offers_this_platforms_binary() {
        let found = manifest(
            "0.1.0.9",
            &[("pmail-linux-x86_64", "ABC"), ("pmail-windows-x86_64.exe", "DEF")],
        );

        let offered = offer(&found, "https://x/latest", "0.1.0.8", "pmail-linux-x86_64");

        assert_eq!(
            offered,
            Some(Offer {
                version: "0.1.0.9".into(),
                url: "https://x/latest/pmail-linux-x86_64".into(),
                sha256: "abc".into(),
            })
        );
    }

    #[test]
    fn a_manifest_no_newer_offers_nothing() {
        let found = manifest("0.1.0.8", &[("pmail-linux-x86_64", "abc")]);

        assert_eq!(offer(&found, "https://x", "0.1.0.8", "pmail-linux-x86_64"), None);
    }

    #[test]
    fn a_release_without_this_platforms_binary_offers_nothing() {
        let found = manifest("0.1.0.9", &[("pmail-windows-x86_64.exe", "abc")]);

        assert_eq!(offer(&found, "https://x", "0.1.0.8", "pmail-linux-x86_64"), None);
    }

    #[test]
    fn the_sha256_is_lowercase_hex() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn a_swap_puts_the_new_binary_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("pmail");
        std::fs::write(&exe, b"old").unwrap();

        swap(&exe, b"new", &sha256_hex(b"new"), None).unwrap();

        assert_eq!(std::fs::read(&exe).unwrap(), b"new");
    }

    #[test]
    fn a_swap_keeps_the_binary_it_replaces() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("pmail");
        std::fs::write(&exe, b"old").unwrap();

        let old = swap(&exe, b"new", &sha256_hex(b"new"), None).unwrap();

        assert_eq!(std::fs::read(old).unwrap(), b"old");
    }

    #[test]
    fn a_second_swap_keeps_the_binary_the_first_one_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("pmail");
        std::fs::write(&exe, b"old").unwrap();
        let old = swap(&exe, b"new", &sha256_hex(b"new"), None).unwrap();

        let kept = swap(&exe, b"newer", &sha256_hex(b"newer"), Some(&old)).unwrap();

        assert_eq!(std::fs::read(kept).unwrap(), b"old");
    }

    #[test]
    fn bytes_that_do_not_match_the_manifest_leave_the_binary_alone() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("pmail");
        std::fs::write(&exe, b"old").unwrap();

        let swapped = swap(&exe, b"tampered", &sha256_hex(b"new"), None);

        assert!(matches!(swapped, Err(Error::Checksum)) && std::fs::read(&exe).unwrap() == b"old");
    }

    #[test]
    fn a_rollback_puts_the_kept_binary_back() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("pmail");
        std::fs::write(&exe, b"old").unwrap();
        let old = swap(&exe, b"new", &sha256_hex(b"new"), None).unwrap();

        rollback(&exe, &old).unwrap();

        assert_eq!(std::fs::read(&exe).unwrap(), b"old");
    }

    #[cfg(unix)]
    #[test]
    fn the_new_binary_can_run() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("pmail");
        std::fs::write(&exe, b"old").unwrap();

        swap(&exe, b"new", &sha256_hex(b"new"), None).unwrap();

        assert_eq!(std::fs::metadata(&exe).unwrap().permissions().mode() & 0o111, 0o111);
    }
}
