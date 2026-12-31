//! Tells a program of a message: the person's own, run without a shell with the notice as JSON on its stdin, or
//! `hangar-send`, which takes the notice's line as an argument.

use std::ffi::OsStr;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use pmail_core::{Notice, Target};

use super::{Deliver, Untold};
use crate::agents;
use crate::source::{Failure, say};

/// How long a program may take to say it is done.
const LIMIT: Duration = Duration::from_mins(1);

/// How long what it wrote on stderr is waited for once it ended: a process it left behind may hold it open.
const LAST_WORDS: Duration = Duration::from_secs(1);

/// How much of stderr is read for the reason of a failure.
const HEARD: u64 = 16 * 1024;

/// Hangar's command for a message to a session.
const HANGAR: &str = "hangar-send";

/// What `hangar-send` is given of the service's environment: where the person's files are. The rest may be of a session
/// of Hangar whose agent started the service with a command, and the message would go as that session's.
const KEPT: [&str; 23] = [
    "HOME",
    "PATH",
    "USER",
    "LOGNAME",
    "LANG",
    "LC_ALL",
    "TMPDIR",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_RUNTIME_DIR",
    "XDG_STATE_HOME",
    "APPDATA",
    "COMSPEC",
    "HOMEDRIVE",
    "HOMEPATH",
    "LOCALAPPDATA",
    "PATHEXT",
    "PROGRAMDATA",
    "SYSTEMROOT",
    "TEMP",
    "TMP",
    "USERNAME",
    "USERPROFILE",
];

/// Whether `hangar-send` runs without the variable `name`.
fn withheld(name: &OsStr) -> bool {
    !KEPT.iter().any(|kept| name.eq_ignore_ascii_case(kept))
}

/// The programs themselves.
pub struct Programs;

/// The program a target runs, by its full path.
///
/// # Errors
/// When it is not there, or is a path from a folder only the person's shell knows.
pub fn located(target: &Target) -> Result<PathBuf, Failure> {
    let name = match target {
        Target::Command { argv } => argv.first().map_or_default(String::as_str),
        Target::Hangar { .. } => HANGAR,
    };
    let path = Path::new(name);
    let found = if path.components().count() > 1 {
        if !path.is_absolute() {
            return Err(format!("use o caminho completo do programa, não {name}"));
        }
        Some(path.to_path_buf()).filter(|path| path.is_file())
    } else {
        agents::find(name).filter(|_| !name.is_empty())
    };
    let found = found.ok_or_else(|| format!("programa não encontrado: {name}"))?;
    // Windows runs these through its shell, which would read the subject in the argument.
    let script = found
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));
    if script && matches!(target, Target::Hangar { .. }) {
        return Err(format!("{HANGAR} precisa ser um executável, não {}", found.display()));
    }
    Ok(found)
}

impl Deliver for Programs {
    fn deliver(&self, target: &Target, notice: &Notice) -> Result<(), Untold> {
        let program = located(target).map_err(Untold::Refused)?;
        match target {
            Target::Command { argv } => {
                let json = serde_json::to_string(notice).map_err(|e| Untold::Refused(say(e)))?;
                run(&program, &argv[1..], Some(format!("{json}\n")), |_| false)
            }
            Target::Hangar { session } => run(&program, &[session.clone(), notice.line.clone()], None, withheld),
        }
    }
}

/// Runs `program`, with `input` on its stdin and without the variables `withheld`, until it ends: only an exit code of 0 counts as told.
fn run(program: &Path, args: &[String], input: Option<String>, withheld: fn(&OsStr) -> bool) -> Result<(), Untold> {
    let mut command = agents::command(program, &[]);
    command.args(args).stdout(Stdio::null());
    // The sign of life of an update is this service's to give.
    command.env_remove(crate::update::ALIVE_ENV);
    for (name, _) in std::env::vars_os().filter(|(name, _)| withheld(name)) {
        command.env_remove(name);
    }
    if input.is_some() {
        command.stdin(Stdio::piped());
    }
    let mut child = command.spawn().map_err(|e| Untold::Refused(say(e)))?;
    if let (Some(mut pipe), Some(input)) = (child.stdin.take(), input) {
        // On a thread, as a program that reads nothing would hold it; one that ended before reading is no failure.
        std::thread::spawn(move || {
            let _ = pipe.write_all(input.as_bytes());
        });
    }
    let (heard, words) = mpsc::channel();
    if let Some(mut pipe) = child.stderr.take() {
        std::thread::spawn(move || {
            let mut text = Vec::new();
            let _ = pipe.by_ref().take(HEARD).read_to_end(&mut text);
            let _ = heard.send(String::from_utf8_lossy(&text).into_owned());
            // The rest is let go, so a full pipe does not hold the program.
            let _ = std::io::copy(&mut pipe, &mut std::io::sink());
        });
    }
    let until = Instant::now() + LIMIT;
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| Untold::Unknown(say(e)))? {
            break status;
        }
        if Instant::now() > until {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Untold::Unknown(format!(
                "não terminou em {} s, e pode ter recebido",
                LIMIT.as_secs()
            )));
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    if status.success() {
        return Ok(());
    }
    let words = words.recv_timeout(LAST_WORDS).unwrap_or_default();
    let why = agents::last_line(&words).map_or_else(|| format!("falhou ({status})"), str::to_owned);
    Err(Untold::Refused(why))
}

#[cfg(all(test, unix))]
mod tests {
    use chrono::{TimeZone as _, Utc};
    use pmail_core::{Authentication, Subject};

    use super::*;

    fn notice() -> Notice {
        Notice::new(
            1,
            &Subject {
                id: 7,
                account: "Trabalho",
                from_name: "Ana",
                from_address: "ana@example.com",
                subject: "Olá $(id) `id` ; rm x",
            },
            &Utc.with_ymd_and_hms(2026, 12, 14, 9, 0, 0).unwrap(),
            Authentication::default(),
        )
    }

    fn command(argv: &[&str]) -> Target {
        Target::Command {
            argv: argv.iter().map(|&w| w.to_owned()).collect(),
        }
    }

    #[test]
    fn a_command_reads_the_notice_on_stdin() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("$(id) notice.json");

        Programs
            .deliver(&command(&["tee", &file.to_string_lossy()]), &notice())
            .unwrap();

        let read: Notice = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
        assert_eq!(read, notice());
    }

    #[test]
    fn a_command_that_fails_says_why() {
        let missing = tempfile::tempdir().unwrap().path().join("gone");

        let why = Programs
            .deliver(&command(&["cat", &missing.to_string_lossy()]), &notice())
            .unwrap_err();

        assert!(matches!(&why, Untold::Refused(why) if why.contains("gone")), "{why:?}");
    }

    #[test]
    fn hangar_is_not_told_the_session_the_service_was_started_from() {
        assert!(withheld(OsStr::new("CP_SESSION_NAME")) && withheld(OsStr::new("TMUX_PANE")));
        assert!(!withheld(OsStr::new("HOME")) && !withheld(OsStr::new("PATH")));
    }

    #[test]
    fn a_program_that_is_not_there_or_has_a_relative_path_is_refused() {
        for name in ["pmail-no-such-program", "./tee", "/no/such/program", ""] {
            assert!(located(&command(&[name])).is_err(), "{name}");
        }
    }
}
