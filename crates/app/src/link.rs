//! The window's end of the service: starts it when none runs, makes the window's calls to it ([`Link`] is their
//! [`Carrier`]) and hears what it has to tell ([`News`]), through every restart of the service into a new version.

use std::io::BufRead as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::desktop::autostart;
use crate::desktop::session::Session;
use crate::instance::{self, Called};
use crate::source::{Draft, Failure};
use crate::update::{self, Stage};
use crate::wire::{Carrier, Down, PROTOCOL, Remote};

/// How long a service just started may take to answer: it moves an older profile in before it does.
pub const START_WAIT: Duration = Duration::from_secs(30);

/// How long a call waits for a service that is away: a new version takes its place in a second or two.
const AWAY: Duration = Duration::from_secs(20);

/// The pause between two looks for the service.
pub const LOOK: Duration = Duration::from_millis(100);

/// What a window says as it arrives.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hello {
    pub version: String,
    pub protocol: u32,
    /// The window's binary: a service of the same file and an older version steps into the one on disk.
    pub exe: PathBuf,
    /// The window's first hello; the next ones follow the service's restarts.
    pub first: bool,
    /// Whether the window is in front, so new mail needs no notification.
    pub front: bool,
    pub session: Session,
}

/// What the service answers a hello with.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Welcome {
    /// Another window is open, and was brought forward: this one has nothing to do.
    pub taken: bool,
    /// What the window calls itself from here on.
    pub id: u64,
    pub version: String,
    pub protocol: u32,
    pub exe: PathBuf,
    /// Where a newer version stands.
    pub stage: Option<Stage>,
}

impl Welcome {
    /// Whether the window is behind this service and restarting it brings them together: a newer version is already in
    /// the window's own file.
    #[must_use]
    pub fn ahead_of(&self, version: &str, exe: &Path) -> bool {
        update::newer(&self.version, version) && same_file(&self.exe, exe)
    }

    /// Whether the two speak the same language.
    #[must_use]
    pub fn understands(&self) -> bool {
        self.protocol == PROTOCOL
    }
}

/// What the service tells a window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum News {
    /// Nothing: writing it is how the service learns that a window is gone.
    Still,
    /// Come forward, on this message when there is one.
    Open(Option<i64>),
    /// Come forward with the compose sheet on this draft.
    Compose(Draft),
    /// A newer version moved on.
    Stage(Option<Stage>),
    /// PMail ends.
    Quit,
    /// The service answered this window's hello: again after each restart. It is the window's own link that says so.
    #[serde(skip)]
    Welcome(Welcome),
}

/// Whether two paths name one file, however each is written.
#[must_use]
pub fn same_file(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// Starts the service: `exe` in the background, outliving whoever asked and its terminal.
///
/// # Errors
/// When the process does not start.
pub fn start_service(exe: &Path) -> std::io::Result<Child> {
    let mut start = Command::new(exe);
    start
        .arg(autostart::BACKGROUND)
        // A terminal that closes would leave the service writing to nothing.
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        // The sign of life is whoever's that was restarted, not its service's.
        .env_remove(update::ALIVE_ENV);
    detach(&mut start);
    start.spawn()
}

/// Lets what `start` runs outlive the terminal it was started from.
pub fn detach(start: &mut Command) {
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(start, 0);
    #[cfg(windows)]
    {
        /// `DETACHED_PROCESS`: no console of its own nor the starter's.
        const DETACHED: u32 = 0x8;
        std::os::windows::process::CommandExt::creation_flags(start, DETACHED);
    }
}

/// Looks after the profile's service: starts one when nobody has the profile, once per absence.
struct Starter<'a> {
    folder: &'a Path,
    exe: &'a Path,
    started: Option<Child>,
}

impl Starter<'_> {
    /// Starts the service unless one is there, coming up or about to take over.
    fn ensure(&mut self) -> Result<(), Failure> {
        if let Some(child) = &mut self.started {
            return match child.try_wait() {
                Ok(Some(status)) if !status.success() => {
                    self.started = None;
                    Err(format!("o serviço do PMail não abriu ({status})"))
                }
                _ => Ok(()),
            };
        }
        if instance::handing_over(self.folder) || instance::held(self.folder).unwrap_or(true) {
            return Ok(());
        }
        self.started =
            Some(start_service(self.exe).map_err(|error| format!("o serviço do PMail não abriu ({error})"))?);
        Ok(())
    }
}

/// Runs a command in the profile's service, starting it when none runs.
///
/// # Errors
/// When the service does not start or does not answer.
pub fn command(folder: &Path, args: &[String]) -> Result<instance::Answer, Failure> {
    let exe = std::env::current_exe().map_err(|error| format!("o PMail não se achou ({error})"))?;
    let mut starter = Starter {
        folder,
        exe: &exe,
        started: None,
    };
    let until = Instant::now() + START_WAIT;
    loop {
        match instance::request(folder, args) {
            Ok(Some(answer)) if !answer.later || Instant::now() > until => return Ok(answer),
            Ok(None) => starter.ensure()?,
            // The lock comes before the socket: a request in between finds nobody to answer. A service that was there
            // from the start and does not answer is another matter.
            Err(error) if starter.started.is_none() => return Err(error.to_string()),
            // Another version is taking the service's place, or the one started is coming up.
            Ok(Some(_)) | Err(_) => {}
        }
        if Instant::now() > until {
            return Err("o serviço do PMail não respondeu".into());
        }
        std::thread::sleep(LOOK);
    }
}

/// What opening the link came to.
pub enum Opened {
    /// This is the profile's window: its calls go through the link, and the news come by the channel.
    Window(Arc<Link>, async_channel::Receiver<News>),
    /// Another window is open, and came forward.
    Shown,
}

/// The window's link to the service.
pub struct Link {
    folder: PathBuf,
    exe: PathBuf,
    /// What the service calls this window; 0 before it does.
    id: AtomicU64,
    front: AtomicBool,
    /// The service speaks another language: nothing is asked of it.
    foreign: AtomicBool,
    /// The window let the service go: the connection closing is no news.
    left: AtomicBool,
    news: async_channel::Sender<News>,
    /// The words with no answer, in the order they were said.
    words: mpsc::Sender<String>,
}

impl Link {
    /// Reaches the service of the profile in `folder`, starting it with `exe` when none runs.
    ///
    /// # Errors
    /// When the service does not start or does not answer.
    pub fn open(folder: &Path, exe: &Path) -> Result<Opened, Failure> {
        let (news, heard) = async_channel::unbounded();
        let (words, said) = mpsc::channel();
        let link = Arc::new(Self {
            folder: folder.to_owned(),
            exe: exe.to_owned(),
            id: AtomicU64::new(0),
            front: AtomicBool::new(true),
            foreign: AtomicBool::new(false),
            left: AtomicBool::new(false),
            news,
            words,
        });
        std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
        // The window already open, if there is one, comes forward in this launch's place.
        crate::desktop::yield_front();
        if !link.join(true)? {
            return Ok(Opened::Shown);
        }
        let speaking = link.clone();
        std::thread::Builder::new()
            .name("pmail-words".into())
            .spawn(move || {
                while let Ok(word) = said.recv() {
                    let _ = instance::call(&speaking.folder, &word);
                }
            })
            .map_err(|error| error.to_string())?;
        Ok(Opened::Window(link, heard))
    }

    /// The window's traits, answered by the service.
    #[must_use]
    pub fn remote(self: &Arc<Self>) -> Arc<Remote> {
        Arc::new(Remote::new(self.clone()))
    }

    /// Says hello until the service answers, and follows it on a thread of its own; whether it takes this window.
    fn join(self: &Arc<Self>, first: bool) -> Result<bool, Failure> {
        self.left.store(false, Ordering::Release);
        let mut starter = Starter {
            folder: &self.folder,
            exe: &self.exe,
            started: None,
        };
        let until = Instant::now() + START_WAIT;
        loop {
            let hello = Hello {
                version: update::CURRENT.into(),
                protocol: PROTOCOL,
                exe: self.exe.clone(),
                first,
                front: self.front.load(Ordering::Acquire),
                session: Session::here(),
            };
            let hello = serde_json::to_string(&hello).map_err(|error| error.to_string())?;
            if let Ok(mut line) = instance::window(&self.folder, &hello) {
                let mut welcome = String::new();
                match line.read_line(&mut welcome) {
                    Ok(read) if read > 0 => {
                        // Not a welcome: the service is about to end, and the next one will answer.
                        let Ok(welcome) = serde_json::from_str::<Welcome>(&welcome) else {
                            std::thread::sleep(LOOK);
                            continue;
                        };
                        if welcome.taken {
                            return Ok(false);
                        }
                        // An older service of this same file, which just heard so and is stepping into it: the window
                        // opens over the one that understands it.
                        if !welcome.understands()
                            && update::newer(update::CURRENT, &welcome.version)
                            && same_file(&welcome.exe, &self.exe)
                            && Instant::now() < until
                        {
                            std::thread::sleep(LOOK);
                            continue;
                        }
                        self.id.store(welcome.id, Ordering::Release);
                        self.foreign.store(!welcome.understands(), Ordering::Release);
                        let _ = self.news.send_blocking(News::Welcome(welcome));
                        self.follow(line)?;
                        return Ok(true);
                    }
                    // A PMail from before the service had its own process, still running: it has a window of its own.
                    _ if first
                        && instance::held(&self.folder).unwrap_or(false)
                        && !instance::handing_over(&self.folder)
                        && instance::show(&self.folder).is_ok() =>
                    {
                        return Ok(false);
                    }
                    _ => {}
                }
            }
            starter.ensure()?;
            if Instant::now() > until {
                return Err("o serviço do PMail não respondeu".into());
            }
            std::thread::sleep(LOOK);
        }
    }

    /// Passes the service's news on until it goes, and then joins the next one.
    fn follow(self: &Arc<Self>, said: impl std::io::BufRead + Send + 'static) -> Result<(), Failure> {
        let link = self.clone();
        std::thread::Builder::new()
            .name("pmail-news".into())
            .spawn(move || {
                for line in said.lines().map_while(Result::ok) {
                    // What a newer service says and this window does not know is not for it.
                    let Ok(news) = serde_json::from_str::<News>(&line) else {
                        continue;
                    };
                    if news == News::Quit {
                        link.left.store(true, Ordering::Release);
                    }
                    if news != News::Still && link.news.send_blocking(news).is_err() {
                        return;
                    }
                }
                while !link.left.load(Ordering::Acquire) {
                    match link.join(false) {
                        Ok(_) => return,
                        Err(error) => {
                            eprintln!("pmail: {error}");
                            std::thread::sleep(AWAY);
                        }
                    }
                }
            })
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    /// Joins the service again after [`Link::leave`].
    ///
    /// # Errors
    /// As [`Link::open`].
    pub fn rejoin(self: &Arc<Self>) -> Result<(), Failure> {
        self.join(false).map(|_| ())
    }

    /// Lets the service go: the person closed the window (`closed`), or another takes its place.
    pub fn leave(&self, closed: bool) {
        self.left.store(true, Ordering::Release);
        let _ = instance::call(
            &self.folder,
            &word("window.leave", (self.id.load(Ordering::Acquire), closed)),
        );
    }

    /// Says whether the window is in front.
    pub fn front(&self, front: bool) {
        self.front.store(front, Ordering::Release);
        let id = self.id.load(Ordering::Acquire);
        let _ = self.words.send(word("window.front", (id, front)));
    }

    /// Asks the service to install the version it found.
    pub fn install(&self) {
        let _ = self.words.send(word("window.install", ()));
    }
}

/// A call to the service itself, rather than to one of the traits it answers.
fn word(method: &str, args: impl Serialize) -> String {
    serde_json::json!({ "method": method, "args": args }).to_string()
}

impl Carrier for Link {
    fn carry(&self, call: &str, patient: bool) -> Result<String, Down> {
        if self.foreign.load(Ordering::Acquire) {
            return Err(Down::Versions);
        }
        let until = Instant::now() + AWAY;
        loop {
            match instance::call(&self.folder, call) {
                Called::Answered(reply) => return Ok(reply),
                Called::Cut => return Err(Down::Cut),
                Called::Away if !patient || Instant::now() > until => return Err(Down::Away),
                Called::Away => std::thread::sleep(LOOK),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn welcome(version: &str, exe: &Path) -> Welcome {
        Welcome {
            version: version.into(),
            protocol: PROTOCOL,
            exe: exe.to_owned(),
            ..Welcome::default()
        }
    }

    #[test]
    fn a_window_behind_the_service_of_its_own_file_is_to_restart() {
        let exe = Path::new("/opt/pmail");

        assert!(welcome("0.1.0.9", exe).ahead_of("0.1.0.8", exe));
        assert!(!welcome("0.1.0.8", exe).ahead_of("0.1.0.8", exe));
        assert!(!welcome("0.1.0.7", exe).ahead_of("0.1.0.8", exe));
    }

    #[test]
    fn a_service_of_another_file_does_not_restart_the_window() {
        let service = welcome("0.1.0.9", Path::new("/opt/pmail"));

        assert!(!service.ahead_of("0.1.0.8", Path::new("/home/ana/pmail")));
    }

    #[test]
    fn a_service_from_before_the_protocol_had_a_number_is_foreign() {
        let old: Welcome = serde_json::from_str(r#"{"version":"0.1.0.9"}"#).unwrap();

        assert!(!old.understands());
    }

    #[test]
    fn news_survive_the_crossing() {
        let news = News::Compose(Draft {
            to: "ana@exemplo.com.br".into(),
            ..Draft::default()
        });

        let crossed: News = serde_json::from_str(&serde_json::to_string(&news).unwrap()).unwrap();

        assert_eq!(crossed, news);
    }
}
