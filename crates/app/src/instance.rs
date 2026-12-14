//! One PMail per profile, as Thunderbird's profile lock: the first launch holds a lock file in the profile and listens
//! on a local socket named after it; a later launch asks that one to bring its window forward, and ends. Two
//! processes would otherwise run two sync engines over one store, and the account's turn only orders one process.
//!
//! A call writes one line, `show` or `run` with the command's arguments as JSON after a tab, and reads until the
//! profile's process closes it: nothing for `show`, the [`Answer`] as JSON for `run`.

use std::fs::{File, OpenOptions, TryLockError};
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::io::{self, BufRead as _, BufReader, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

use interprocess::local_socket::traits::{ListenerExt as _, Stream as _};
use interprocess::local_socket::{
    GenericFilePath, GenericNamespaced, Listener, ListenerOptions, Name, NameType as _, Stream, ToFsName as _,
    ToNsName as _,
};

/// What claiming a profile came to.
pub enum Claim {
    /// This process is the profile's: it keeps the lock while the value lives, and hears later launches.
    First(Primary),
    /// Another process has the profile (and was asked to show its window, when the launch wanted one): this one has
    /// nothing to do.
    Handed,
}

/// A command's answer from the profile's process.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Answer {
    pub ok: bool,
    pub text: String,
}

/// Runs the command `args` in the process that holds the profile in `folder`; none when no process holds it.
///
/// # Errors
/// When the profile's process cannot be reached or answers nothing a command answers.
pub fn request(folder: &Path, args: &[String]) -> io::Result<Option<Answer>> {
    let Ok(folder) = folder.canonicalize() else {
        return Ok(None);
    };
    let Ok(lock) = File::open(folder.join("pmail.lock")) else {
        return Ok(None);
    };
    match lock.try_lock_shared() {
        Ok(()) => return Ok(None),
        Err(TryLockError::WouldBlock) => {}
        Err(TryLockError::Error(error)) => return Err(error),
    }
    let mut stream = Stream::connect(name(&folder)?)?;
    stream.write_all(format!("{RUN}\t{}\n", serde_json::to_string(args)?).as_bytes())?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer)?;
    if answer.is_empty() {
        return Err(io::Error::other("the running PMail answers no commands: update it"));
    }
    Ok(Some(serde_json::from_str(&answer)?))
}

const SHOW: &str = "show";
const RUN: &str = "run";

/// The profile's lock and the socket later launches call.
pub struct Primary {
    lock: File,
    listener: Listener,
    folder: PathBuf,
}

/// The thread [`Primary::serve`] started.
pub struct Serving {
    lock: File,
    stop: Arc<AtomicBool>,
    folder: PathBuf,
    thread: Option<JoinHandle<()>>,
}

impl Primary {
    /// Calls `show` each time a later launch asks for the window, and `run` with each command's arguments, every call on
    /// a thread of its own. The profile stays held while the returned value lives: keep it for as long as the process
    /// runs.
    #[must_use = "dropping it lets the profile go"]
    pub fn serve(
        self,
        show: impl Fn() + Send + Sync + 'static,
        run: impl Fn(Vec<String>) -> Answer + Send + Sync + 'static,
    ) -> Serving {
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        let listener = self.listener;
        let answer: Arc<Handler> = Arc::new(Handler {
            show: Box::new(show),
            run: Box::new(run),
        });
        let thread = std::thread::Builder::new()
            .name("pmail-instance".into())
            .spawn(move || {
                for call in listener.incoming() {
                    if stopping.load(Ordering::Acquire) {
                        break;
                    }
                    match call {
                        Ok(stream) => {
                            let answer = answer.clone();
                            if let Err(error) = std::thread::Builder::new()
                                .name("pmail-call".into())
                                .spawn(move || answer.call(stream))
                            {
                                eprintln!("pmail: no thread to answer a call ({error})");
                            }
                        }
                        Err(error) => {
                            eprintln!("pmail: later launches will not reach this one ({error})");
                            break;
                        }
                    }
                }
            })
            .map_err(|error| eprintln!("pmail: no thread to hear later launches ({error})"))
            .ok();
        Serving {
            lock: self.lock,
            stop,
            folder: self.folder,
            thread,
        }
    }
}

/// What the profile's process does with each call.
struct Handler {
    show: Box<dyn Fn() + Send + Sync>,
    run: Box<dyn Fn(Vec<String>) -> Answer + Send + Sync>,
}

impl Handler {
    /// Reads the call's line and answers it; the call ends when the stream drops.
    fn call(&self, stream: Stream) {
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        if reader.read_line(&mut line).is_err() {
            return;
        }
        let mut stream = reader.into_inner();
        let (verb, rest) = line.trim_end().split_once('\t').unwrap_or((line.trim_end(), ""));
        match verb {
            SHOW => (self.show)(),
            RUN => {
                let answer = match serde_json::from_str(rest) {
                    Ok(args) => (self.run)(args),
                    Err(error) => Answer {
                        ok: false,
                        text: format!("erro: pedido ilegível ({error})"),
                    },
                };
                match serde_json::to_vec(&answer) {
                    Ok(bytes) => {
                        let _ = stream.write_all(&bytes);
                        let _ = stream.flush();
                    }
                    Err(error) => eprintln!("pmail: a command's answer did not encode ({error})"),
                }
            }
            _ => {}
        }
    }
}

impl Serving {
    /// Ends the thread and lets the profile go.
    pub fn stop(mut self) {
        self.stop.store(true, Ordering::Release);
        // The thread waits in accept: a call of its own wakes it to see the flag.
        if let Ok(name) = name(&self.folder) {
            let _ = call(name);
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        drop(self.lock);
    }
}

/// Claims the profile in `folder`; when another process holds it, asks that one to show its window if `show`.
///
/// # Errors
/// When the lock file or the socket cannot be made, or the profile is held but its process cannot be reached.
pub fn claim(folder: &Path, show: bool) -> io::Result<Claim> {
    std::fs::create_dir_all(folder)?;
    let folder = folder.canonicalize()?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(folder.join("pmail.lock"))?;
    match lock.try_lock() {
        Ok(()) => {
            if !GenericNamespaced::is_supported() {
                // Held by nobody else: a socket file left there is a crashed launch's.
                let _ = std::fs::remove_file(socket_file(&folder));
            }
            let listener = ListenerOptions::new().name(name(&folder)?).create_sync()?;
            Ok(Claim::First(Primary { lock, listener, folder }))
        }
        Err(TryLockError::WouldBlock) => {
            if show {
                call(name(&folder)?)?;
            }
            Ok(Claim::Handed)
        }
        Err(TryLockError::Error(error)) => Err(error),
    }
}

/// The socket a profile's process listens on: a name of its own where the system has a namespace for them (an
/// abstract socket on Linux, a named pipe on Windows), else a file in the profile.
fn name(folder: &Path) -> io::Result<Name<'static>> {
    if GenericNamespaced::is_supported() {
        let mut hasher = DefaultHasher::new();
        folder.hash(&mut hasher);
        format!("dev.wsjunior.pmail-{:016x}", hasher.finish()).to_ns_name::<GenericNamespaced>()
    } else {
        socket_file(folder).to_fs_name::<GenericFilePath>()
    }
}

/// Asks the profile's process for its window and waits for it to answer by closing the call. A call closed before the
/// process takes it is lost on Windows (a named pipe the client already left is reset and waited on again).
fn call(name: Name<'_>) -> io::Result<()> {
    let mut stream = Stream::connect(name)?;
    stream.write_all(format!("{SHOW}\n").as_bytes())?;
    let _ = stream.read(&mut [0]);
    Ok(())
}

fn socket_file(folder: &Path) -> PathBuf {
    folder.join("pmail.sock")
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::channel;
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_second_launch_shows_the_first_ones_window_and_ends() {
        let folder = tempfile::tempdir().unwrap();
        let Claim::First(first) = claim(folder.path(), true).unwrap() else {
            panic!("the first launch found the profile taken");
        };
        let (shown, show) = channel();
        let serving = first.serve(
            move || {
                let _ = shown.send(());
            },
            |_| Answer::default(),
        );

        let second = claim(folder.path(), true).unwrap();
        let asked = show.recv_timeout(Duration::from_secs(10));

        serving.stop();
        assert!(matches!(second, Claim::Handed) && asked.is_ok());
    }

    #[test]
    fn a_command_runs_in_the_profiles_process_and_answers() {
        let folder = tempfile::tempdir().unwrap();
        let Claim::First(first) = claim(folder.path(), true).unwrap() else {
            panic!("the first launch found the profile taken");
        };
        let serving = first.serve(
            || {},
            |args| Answer {
                ok: true,
                text: args.join("+"),
            },
        );

        let answer = request(folder.path(), &["buscar".into(), "fatura".into()]);

        serving.stop();
        assert_eq!(
            answer.unwrap(),
            Some(Answer {
                ok: true,
                text: "buscar+fatura".into()
            })
        );
    }

    #[test]
    fn a_command_finds_no_process_when_the_profile_is_free() {
        let folder = tempfile::tempdir().unwrap();

        assert_eq!(request(folder.path(), &["listar".into()]).unwrap(), None);
    }

    #[test]
    fn two_profiles_are_each_their_own() {
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let first = claim(a.path(), true).unwrap();

        let other = claim(b.path(), true).unwrap();

        drop(first);
        assert!(matches!(other, Claim::First(_)));
    }

    #[test]
    fn a_profile_let_go_is_claimed_again() {
        let folder = tempfile::tempdir().unwrap();
        let first = claim(folder.path(), true).unwrap();
        drop(first);

        let again = claim(folder.path(), true).unwrap();

        assert!(matches!(again, Claim::First(_)));
    }
}
