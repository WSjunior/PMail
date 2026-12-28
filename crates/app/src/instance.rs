//! One service per profile, as Thunderbird's profile lock: the service holds a lock file in the profile and listens on
//! a local socket named after it. The windows, the commands and a second service all reach it there; two processes
//! would otherwise run two sync engines over one store, and the account's turn only orders one process.
//!
//! A connection carries one request, a line with a verb and what follows a tab:
//!
//! | Verb | What follows | What comes back |
//! | --- | --- | --- |
//! | `show` | nothing | nothing, once the window was asked for |
//! | `run` | a command's arguments, as JSON | the [`Answer`], as JSON |
//! | `call` | a window's call ([`crate::wire`]) | the line `go`, then the reply; or the line `later`, when it was not taken |
//! | `window` | a window's hello | what the service has to tell it, a line each, for as long as both live; or the line `later` |
//! | `session` | the desktop session a login started, as JSON | nothing |
//!
//! Only the profile's owner is answered: an abstract socket has no permissions of its own, and a window's call may send
//! mail.
//!
//! `show` and `run` are as old as the socket: a PMail from before the service had its own process answers them, and
//! closes the others unanswered.

use std::fs::{File, OpenOptions, TryLockError};
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::io::{self, BufRead as _, BufReader, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use interprocess::local_socket::traits::{ListenerExt as _, Stream as _};
use interprocess::local_socket::{
    GenericFilePath, GenericNamespaced, Listener, ListenerOptions, Name, NameType as _, Stream, ToFsName as _,
    ToNsName as _,
};

const LOCK: &str = "pmail.lock";

const SHOW: &str = "show";
const RUN: &str = "run";
const CALL: &str = "call";
const WINDOW: &str = "window";
const SESSION: &str = "session";

/// The service took the call: from here on it may have been done.
const GO: &str = "go";
/// The service is about to end, for a new version to take over: the call was not taken.
const LATER: &str = "later";

/// What the lock file says while a service hands the profile to the next one.
const HANDING: &str = "handing over";

/// How long a handover may take before the profile counts as free: a little over what the next service has to come up
/// ([`crate::update`]).
const HANDOVER: Duration = Duration::from_secs(45);

/// How many times a held lock is tried before it counts as held, and the pause between them: whoever asks whether the
/// profile is free holds its lock for an instant.
const TRIES: u32 = 5;
const BETWEEN_TRIES: Duration = Duration::from_millis(50);

/// What claiming a profile came to.
pub enum Claim {
    /// This process is the profile's service: it keeps the lock while the value lives.
    First(Primary),
    /// Another process has the profile: this one has nothing to do.
    Handed,
}

/// A command's answer from the service.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Answer {
    pub ok: bool,
    pub text: String,
    /// The command was not run, as the service is being replaced by a new version: worth asking again.
    #[serde(default)]
    pub later: bool,
}

/// What the service does with each request. Every one comes on a thread of its own.
pub trait Answers: Send + Sync + 'static {
    /// A launch from before the service had its own process, or a person's, asks for the window.
    fn show(&self);
    /// Runs a command.
    fn run(&self, args: Vec<String>) -> Answer;
    /// Answers a window's call.
    fn call(&self, call: &str) -> String;
    /// Follows the window that said `hello`, telling it what happens on `line` until either goes.
    fn window(&self, hello: &str, line: &mut dyn io::Write);
    /// A login found this service running.
    fn session(&self, session: &str);
}

/// Runs the command `args` in the service of the profile in `folder`; none when none runs.
///
/// # Errors
/// When the service cannot be reached or answers nothing a command answers.
pub fn request(folder: &Path, args: &[String]) -> io::Result<Option<Answer>> {
    let Ok(folder) = folder.canonicalize() else {
        return Ok(None);
    };
    let mut stream = match Stream::connect(name(&folder)?) {
        Ok(stream) => stream,
        Err(_) if !held(&folder)? => return Ok(None),
        Err(error) => return Err(error),
    };
    stream.write_all(format!("{RUN}\t{}\n", serde_json::to_string(args)?).as_bytes())?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer)?;
    if answer.is_empty() {
        return Err(io::Error::other("the running PMail answers no commands: update it"));
    }
    Ok(Some(serde_json::from_str(&answer)?))
}

/// What came of a window's call.
#[derive(Debug, PartialEq, Eq)]
pub enum Called {
    Answered(String),
    /// Nobody took it: it was not done.
    Away,
    /// It was taken and never answered: it may have been done.
    Cut,
}

/// Makes a window's call to the service of the profile in `folder`.
#[must_use]
pub fn call(folder: &Path, call: &str) -> Called {
    let taken = || -> io::Result<Option<BufReader<Stream>>> {
        let mut stream = Stream::connect(name(&folder.canonicalize()?)?)?;
        stream.write_all(format!("{CALL}\t{call}\n").as_bytes())?;
        let mut stream = BufReader::new(stream);
        let mut line = String::new();
        stream.read_line(&mut line)?;
        Ok((line.trim_end() == GO).then_some(stream))
    };
    let Ok(Some(mut stream)) = taken() else {
        return Called::Away;
    };
    let mut reply = String::new();
    match stream.read_to_string(&mut reply) {
        Ok(_) if !reply.is_empty() => Called::Answered(reply),
        _ => Called::Cut,
    }
}

/// Says `hello` to the service of the profile in `folder` for a window; the lines it answers with.
///
/// # Errors
/// When no service listens.
pub fn window(folder: &Path, hello: &str) -> io::Result<BufReader<Stream>> {
    let mut stream = Stream::connect(name(&folder.canonicalize()?)?)?;
    stream.write_all(format!("{WINDOW}\t{hello}\n").as_bytes())?;
    Ok(BufReader::new(stream))
}

/// Asks whoever has the profile in `folder` for its window, and waits for it to be asked.
///
/// # Errors
/// When nobody listens.
pub fn show(folder: &Path) -> io::Result<()> {
    tell(folder, SHOW)
}

/// Tells the service of the profile in `folder` of the desktop session a login started.
///
/// # Errors
/// When nobody listens.
pub fn session(folder: &Path, session: &str) -> io::Result<()> {
    tell(folder, &format!("{SESSION}\t{session}"))
}

/// Sends a request with no answer and waits for the call to be closed. A call closed before the service takes it is
/// lost on Windows (a named pipe the client already left is reset and waited on again).
fn tell(folder: &Path, request: &str) -> io::Result<()> {
    let mut stream = Stream::connect(name(&folder.canonicalize()?)?)?;
    stream.write_all(format!("{request}\n").as_bytes())?;
    let _ = stream.read(&mut [0]);
    Ok(())
}

/// Whether a process has the profile in `folder`.
///
/// # Errors
/// When the lock cannot be asked.
pub fn held(folder: &Path) -> io::Result<bool> {
    let Ok(lock) = File::open(folder.join(LOCK)) else {
        return Ok(false);
    };
    match lock.try_lock_shared() {
        Ok(()) => Ok(false),
        Err(TryLockError::WouldBlock) => Ok(true),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

/// Whether a service just let the profile in `folder` go for the next version to take: one started meanwhile would
/// take its place.
#[must_use]
pub fn handing_over(folder: &Path) -> bool {
    let lock = folder.join(LOCK);
    let recent = std::fs::metadata(&lock)
        .and_then(|about| about.modified())
        .is_ok_and(|at| at.elapsed().is_ok_and(|passed| passed < HANDOVER));
    recent && std::fs::read(&lock).is_ok_and(|text| text == HANDING.as_bytes())
}

/// How many requests are being answered, and whether more are taken: the service ends only between them.
#[derive(Default)]
struct Gate {
    state: Mutex<(usize, bool)>,
    left: Condvar,
}

impl Gate {
    fn state(&self) -> MutexGuard<'_, (usize, bool)> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Goes in, until the value drops; none once the gate is closed.
    fn enter(&self) -> Option<Inside<'_>> {
        let mut state = self.state();
        if state.1 {
            return None;
        }
        state.0 += 1;
        Some(Inside(self))
    }

    /// Waits for everyone to leave, letting others in meanwhile (a request may wait minutes for a person), and closes.
    fn close(&self) {
        let mut state = self.state();
        while state.0 > 0 {
            state = self.left.wait(state).unwrap_or_else(PoisonError::into_inner);
        }
        state.1 = true;
    }
}

struct Inside<'a>(&'a Gate);

impl Drop for Inside<'_> {
    fn drop(&mut self) {
        self.0.state().0 -= 1;
        self.0.left.notify_all();
    }
}

/// The profile's lock and the socket.
pub struct Primary {
    lock: File,
    listener: Listener,
    folder: PathBuf,
}

/// The thread [`Primary::serve`] started.
pub struct Serving {
    lock: File,
    gate: Arc<Gate>,
    stop: Arc<AtomicBool>,
    folder: PathBuf,
    thread: Option<JoinHandle<()>>,
}

impl Primary {
    /// Answers each request on a thread of its own. The profile stays held while the returned value lives: keep it for
    /// as long as the process runs.
    #[must_use = "dropping it lets the profile go"]
    pub fn serve(self, answers: Arc<dyn Answers>) -> Serving {
        let stop = Arc::new(AtomicBool::new(false));
        let gate = Arc::new(Gate::default());
        let (stopping, entering) = (stop.clone(), gate.clone());
        let (listener, folder) = (self.listener, self.folder.clone());
        let thread = std::thread::Builder::new()
            .name("pmail-instance".into())
            .spawn(move || {
                for request in listener.incoming() {
                    if stopping.load(Ordering::Acquire) {
                        break;
                    }
                    match request {
                        Ok(stream) if !owns(&stream, &folder) => {
                            eprintln!("pmail: a request from another user was not answered");
                        }
                        Ok(stream) => {
                            let (answers, gate) = (answers.clone(), entering.clone());
                            if let Err(error) = std::thread::Builder::new()
                                .name("pmail-call".into())
                                .spawn(move || take(stream, &*answers, &gate))
                            {
                                eprintln!("pmail: no thread to answer a request ({error})");
                            }
                        }
                        Err(error) => {
                            eprintln!("pmail: the service hears no more requests ({error})");
                            break;
                        }
                    }
                }
            })
            .map_err(|error| eprintln!("pmail: no thread to hear requests ({error})"))
            .ok();
        Serving {
            lock: self.lock,
            gate,
            stop,
            folder: self.folder,
            thread,
        }
    }
}

/// Whether whoever is at the other end of `stream` is the owner of the profile in `folder`, or the system's
/// administrator.
#[cfg(unix)]
fn owns(stream: &Stream, folder: &Path) -> bool {
    use interprocess::local_socket::traits::StreamCommon as _;
    use std::os::unix::fs::MetadataExt as _;
    let Some(user) = stream.peer_creds().ok().and_then(|peer| peer.euid()) else {
        return false;
    };
    user == 0 || std::fs::metadata(folder).is_ok_and(|about| about.uid() == user)
}

/// A named pipe is writable only by whoever made it and the administrators.
#[cfg(not(unix))]
fn owns(_stream: &Stream, _folder: &Path) -> bool {
    true
}

/// Reads a request's line and answers it; the connection ends when the stream drops.
fn take(stream: Stream, answers: &dyn Answers, gate: &Gate) {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() {
        return;
    }
    let mut stream = reader.into_inner();
    let (verb, rest) = line.trim_end().split_once('\t').unwrap_or((line.trim_end(), ""));
    match verb {
        SHOW => answers.show(),
        SESSION => answers.session(rest),
        // Not counted as under way: it lasts as long as the window.
        WINDOW if gate.enter().is_some() => answers.window(rest, &mut stream),
        WINDOW => {
            let _ = writeln!(stream, "{LATER}");
        }
        CALL => {
            let inside = gate.enter();
            let word = if inside.is_some() { GO } else { LATER };
            if stream.write_all(format!("{word}\n").as_bytes()).is_ok() && inside.is_some() {
                let _ = stream.write_all(answers.call(rest).as_bytes());
            }
            let _ = stream.flush();
        }
        RUN => {
            // Held until the answer is written: a service that ends in between would leave a command done and unanswered.
            let inside = gate.enter();
            let answer = match (&inside, serde_json::from_str(rest)) {
                (None, _) => Answer {
                    ok: false,
                    text: "erro: o PMail está entrando na versão nova; tente de novo".into(),
                    later: true,
                },
                (Some(_), Ok(args)) => answers.run(args),
                (_, Err(error)) => Answer {
                    ok: false,
                    text: format!("erro: pedido ilegível ({error})"),
                    later: false,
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

impl Serving {
    /// Waits for the requests under way, and takes no more.
    pub fn finish(&self) {
        self.gate.close();
    }

    /// Says in the lock file that the next version is about to take the profile, so nobody else does meanwhile.
    pub fn hand_over(&mut self) {
        let written = self
            .lock
            .set_len(0)
            .and_then(|()| io::Seek::rewind(&mut self.lock))
            .and_then(|()| self.lock.write_all(HANDING.as_bytes()));
        if let Err(error) = written {
            eprintln!("pmail: the handover was not announced ({error})");
        }
    }

    /// Ends the thread and lets the profile go.
    pub fn stop(mut self) {
        self.stop.store(true, Ordering::Release);
        // The thread waits in accept: a request of its own wakes it to see the flag.
        let _ = show(&self.folder);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        drop(self.lock);
    }
}

/// Claims the profile in `folder` for this process.
///
/// # Errors
/// When the lock file or the socket cannot be made.
pub fn claim(folder: &Path) -> io::Result<Claim> {
    std::fs::create_dir_all(folder)?;
    let folder = folder.canonicalize()?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(folder.join(LOCK))?;
    for _ in 0..TRIES {
        match lock.try_lock() {
            Ok(()) => {
                // Whatever a handover said, it is over.
                lock.set_len(0)?;
                if !GenericNamespaced::is_supported() {
                    // Held by nobody else: a socket file left there is a crashed launch's.
                    let _ = std::fs::remove_file(socket_file(&folder));
                }
                let listener = ListenerOptions::new().name(name(&folder)?).create_sync()?;
                return Ok(Claim::First(Primary { lock, listener, folder }));
            }
            Err(TryLockError::WouldBlock) => std::thread::sleep(BETWEEN_TRIES),
            Err(TryLockError::Error(error)) => return Err(error),
        }
    }
    Ok(Claim::Handed)
}

/// The socket a profile's service listens on: a name of its own where the system has a namespace for them (an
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

fn socket_file(folder: &Path) -> PathBuf {
    folder.join("pmail.sock")
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{Receiver, Sender, channel};

    use super::*;

    /// Longer than any request here takes: reached only when one hangs.
    const HANGS: Duration = Duration::from_secs(10);

    /// Answers with what it was asked, and says when the window was asked for.
    struct Echo(Mutex<Sender<()>>);

    impl Answers for Echo {
        fn show(&self) {
            let _ = self.0.lock().unwrap().send(());
        }

        fn run(&self, args: Vec<String>) -> Answer {
            Answer {
                ok: true,
                text: args.join("+"),
                later: false,
            }
        }

        fn call(&self, call: &str) -> String {
            format!("={call}")
        }

        fn window(&self, hello: &str, line: &mut dyn io::Write) {
            let _ = writeln!(line, "{hello}");
        }

        fn session(&self, _: &str) {}
    }

    fn first(folder: &Path) -> Primary {
        let Claim::First(first) = claim(folder).unwrap() else {
            panic!("the first launch found the profile taken");
        };
        first
    }

    fn serve(folder: &Path) -> (Serving, Receiver<()>) {
        let (shown, asked) = channel();
        (first(folder).serve(Arc::new(Echo(Mutex::new(shown)))), asked)
    }

    #[test]
    fn a_held_profile_is_not_claimed_again() {
        let folder = tempfile::tempdir().unwrap();
        let _first = first(folder.path());

        assert!(matches!(claim(folder.path()).unwrap(), Claim::Handed));
    }

    #[test]
    fn the_service_answers_every_kind_of_request() {
        let folder = tempfile::tempdir().unwrap();
        let (serving, asked) = serve(folder.path());

        let ran = request(folder.path(), &["buscar".into(), "fatura".into()]);
        let called = call(folder.path(), "pedido");
        let mut said = String::new();
        window(folder.path(), "oi").unwrap().read_line(&mut said).unwrap();
        show(folder.path()).unwrap();
        let shown = asked.recv_timeout(HANGS);

        serving.stop();
        assert_eq!(ran.unwrap().map(|answer| answer.text), Some("buscar+fatura".into()));
        assert_eq!(called, Called::Answered("=pedido".into()));
        assert_eq!(said, "oi\n");
        assert!(shown.is_ok());
    }

    #[test]
    fn a_service_that_finished_takes_nothing_and_says_it_may_be_asked_again() {
        let folder = tempfile::tempdir().unwrap();
        let (serving, _asked) = serve(folder.path());

        serving.finish();
        let ran = request(folder.path(), &["enviar".into()]);
        let called = call(folder.path(), "pedido");

        serving.stop();
        assert!(ran.unwrap().is_some_and(|answer| answer.later && !answer.ok));
        assert_eq!(called, Called::Away);
    }

    #[test]
    fn finishing_waits_for_the_request_under_way() {
        let gate = Arc::new(Gate::default());
        let inside = gate.enter();
        let (closed, wait) = channel();
        let closing = {
            let gate = gate.clone();
            std::thread::spawn(move || {
                gate.close();
                let _ = closed.send(());
            })
        };

        let early = wait.try_recv().is_ok();
        drop(inside);
        let ended = wait.recv_timeout(HANGS);
        closing.join().unwrap();

        assert!(!early && ended.is_ok() && gate.enter().is_none());
    }

    #[test]
    fn nobody_answers_for_a_free_profile() {
        let folder = tempfile::tempdir().unwrap();

        assert_eq!(request(folder.path(), &["listar".into()]).unwrap(), None);
        assert_eq!(call(folder.path(), "pedido"), Called::Away);
    }

    #[test]
    fn a_handover_is_announced_until_the_next_service_takes_the_profile() {
        let folder = tempfile::tempdir().unwrap();
        let (mut serving, _asked) = serve(folder.path());
        serving.hand_over();
        serving.stop();

        let between = handing_over(folder.path());
        let _next = first(folder.path());

        assert!(between && !handing_over(folder.path()));
    }

    #[test]
    fn two_profiles_are_each_their_own() {
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let _first = first(a.path());

        assert!(matches!(claim(b.path()).unwrap(), Claim::First(_)));
    }

    #[test]
    fn a_profile_let_go_is_claimed_again() {
        let folder = tempfile::tempdir().unwrap();
        drop(first(folder.path()));

        assert!(matches!(claim(folder.path()).unwrap(), Claim::First(_)));
    }
}
