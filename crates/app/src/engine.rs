//! The sync engine: one background thread per account keeps the store in step with its server, as Thunderbird's
//! biff, folder updates and autosync do.
//!
//! Each cycle lists the folders, applies every folder's changes since its sync state (the inbox first, the trash
//! last), downloads the bodies of the newest messages so they open at once and without a network, and syncs the
//! account's address book every half hour, pushing first what was changed here. Then the thread sleeps until the
//! account's check interval passes or something wakes it: an act on a message, a new setting, or, for a server
//! that pushes (IMAP IDLE), the server saying the inbox changed, which a second thread waits for.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use pmail_core::sync::Role;
use pmail_store::{BookKind, FolderRow, Store};
use serde::{Deserialize, Serialize};

use crate::remote::{Remote, Synced};

/// How many batches one folder takes per cycle, so one huge first sync does not hold the others back for long.
const BATCHES: usize = 40;
/// Bodies downloaded per cycle: the inbox's newest, then Sent's.
const PREFETCH_INBOX: u32 = 40;
const PREFETCH_OTHER: u32 = 10;
/// Thunderbird's `carddav.syncinterval`.
const CONTACTS_EVERY: Duration = Duration::from_mins(30);
/// How long one IDLE lasts before it is re-armed: under the 29 minutes a server may drop an idle connection after.
const IDLE: Duration = Duration::from_mins(25);
/// How long the IDLE thread rests after its connection failed.
const IDLE_RETRY: Duration = Duration::from_secs(60);

/// What the window shows of an account's sync.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Status {
    /// Why the last cycle failed; none when it did not, or while the next one runs.
    pub error: Option<String>,
}

#[derive(Default)]
struct Flags {
    wake: bool,
    stop: bool,
}

/// What a worker sleeps on.
#[derive(Default)]
struct Signal {
    flags: Mutex<Flags>,
    ring: Condvar,
}

impl Signal {
    fn wake(&self) {
        self.flags.lock().unwrap_or_else(PoisonError::into_inner).wake = true;
        self.ring.notify_all();
    }

    fn stop(&self) {
        self.flags.lock().unwrap_or_else(PoisonError::into_inner).stop = true;
        self.ring.notify_all();
    }

    fn stopped(&self) -> bool {
        self.flags.lock().unwrap_or_else(PoisonError::into_inner).stop
    }

    /// Sleeps until woken, stopped or `timeout` passes (none: until woken or stopped); whether to go on.
    fn sleep(&self, timeout: Option<Duration>) -> bool {
        let mut flags = self.flags.lock().unwrap_or_else(PoisonError::into_inner);
        let deadline = timeout.map(|t| Instant::now() + t);
        while !flags.wake && !flags.stop {
            match deadline {
                Some(at) => {
                    let left = at.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        break;
                    }
                    flags = self
                        .ring
                        .wait_timeout(flags, left)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0;
                }
                None => flags = self.ring.wait(flags).unwrap_or_else(PoisonError::into_inner),
            }
        }
        flags.wake = false;
        !flags.stop
    }
}

struct Worker {
    remote: Arc<dyn Remote>,
    signal: Arc<Signal>,
    contacts_due: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
}

/// Every account's status, and which of its workers may still write it.
#[derive(Default)]
struct Board {
    statuses: HashMap<i64, Status>,
    /// The generation of each account's running worker: one stopped or replaced writes nothing more.
    current: HashMap<i64, u64>,
}

/// What an account's worker threads share.
struct Job {
    store: Arc<Store>,
    account_id: i64,
    remote: Arc<dyn Remote>,
    signal: Arc<Signal>,
    board: Arc<Mutex<Board>>,
    generation: u64,
    turn: Arc<Mutex<()>>,
    contacts_due: Arc<AtomicBool>,
}

impl Job {
    /// Whether this worker is still the account's.
    fn current(&self) -> bool {
        !self.signal.stopped()
            && self
                .board
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .current
                .get(&self.account_id)
                == Some(&self.generation)
    }

    /// Writes the account's status, while this worker is still the account's: a stopped one does not bring back
    /// the status of an account removed meanwhile, nor write over its replacement's.
    fn set(&self, status: Status) {
        let mut board = self.board.lock().unwrap_or_else(PoisonError::into_inner);
        if board.current.get(&self.account_id) == Some(&self.generation) {
            board.statuses.insert(self.account_id, status);
        }
    }

    /// Waits for the account's turn ([`Engine::turn`]).
    fn turn(&self) -> MutexGuard<'_, ()> {
        self.turn.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Every account's worker.
pub struct Engine {
    store: Arc<Store>,
    workers: Mutex<HashMap<i64, Worker>>,
    board: Arc<Mutex<Board>>,
    /// Each account's turn, kept across its workers, so a stopped one still finishing a batch and its replacement
    /// take turns too.
    turns: Mutex<HashMap<i64, Arc<Mutex<()>>>>,
    /// The last generation given to a worker.
    generation: AtomicU64,
    /// The threads of stopped workers, until they end.
    ended: Mutex<Vec<JoinHandle<()>>>,
}

impl Engine {
    #[must_use]
    pub fn new(store: Arc<Store>) -> Self {
        Self {
            store,
            workers: Mutex::new(HashMap::new()),
            board: Arc::new(Mutex::new(Board::default())),
            turns: Mutex::new(HashMap::new()),
            generation: AtomicU64::new(0),
            ended: Mutex::new(Vec::new()),
        }
    }

    /// The account's turn. The sync holds it while it fetches a batch and applies it, and the window while it acts on
    /// the server and writes what it did, so an act never lands between a batch fetched before it and that batch's
    /// write. It only orders them (the store has its own lock); waiting for the server's push does not hold it.
    #[must_use]
    pub fn turn(&self, account_id: i64) -> Arc<Mutex<()>> {
        self.turns
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(account_id)
            .or_default()
            .clone()
    }

    /// Waits for the threads of the stopped workers to end.
    #[cfg(test)]
    pub(crate) fn join_ended(&self) {
        let ended = std::mem::take(&mut *self.ended.lock().unwrap_or_else(PoisonError::into_inner));
        for thread in ended {
            thread.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic));
        }
    }

    #[must_use]
    pub fn store(&self) -> &Arc<Store> {
        &self.store
    }

    fn board(&self) -> MutexGuard<'_, Board> {
        self.board.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Starts syncing an account, replacing its worker if it had one.
    pub fn run(&self, account_id: i64, remote: Arc<dyn Remote>) {
        self.stop(account_id);
        let generation = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        self.board().current.insert(account_id, generation);
        let job = Arc::new(Job {
            store: self.store.clone(),
            account_id,
            remote: remote.clone(),
            signal: Arc::new(Signal::default()),
            board: self.board.clone(),
            generation,
            turn: self.turn(account_id),
            contacts_due: Arc::new(AtomicBool::new(true)),
        });
        let mut threads = Vec::new();
        let cycling = job.clone();
        threads.extend(
            std::thread::Builder::new()
                .name(format!("pmail-sync-{account_id}"))
                .spawn(move || work(&cycling))
                .ok(),
        );
        if remote.pushes() {
            let waiting = job.clone();
            threads.extend(
                std::thread::Builder::new()
                    .name(format!("pmail-idle-{account_id}"))
                    .spawn(move || idle(&waiting))
                    .ok(),
            );
        }
        let worker = Worker {
            remote,
            signal: job.signal.clone(),
            contacts_due: job.contacts_due.clone(),
            threads,
        };
        self.workers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(account_id, worker);
    }

    /// Gives an account its server without a worker thread, for tests that drive the store themselves.
    #[cfg(test)]
    pub(crate) fn attach(&self, account_id: i64, remote: Arc<dyn Remote>) {
        let worker = Worker {
            remote,
            signal: Arc::new(Signal::default()),
            contacts_due: Arc::new(AtomicBool::new(false)),
            threads: Vec::new(),
        };
        self.workers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(account_id, worker);
    }

    /// Stops an account's worker: from now on it writes nothing, and its threads end after the call to the server
    /// they are in.
    pub fn stop(&self, account_id: i64) {
        let worker = self
            .workers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&account_id);
        {
            let mut board = self.board();
            board.current.remove(&account_id);
            board.statuses.remove(&account_id);
        }
        if let Some(worker) = worker {
            worker.signal.stop();
            let mut ended = self.ended.lock().unwrap_or_else(PoisonError::into_inner);
            ended.retain(|thread| !thread.is_finished());
            ended.extend(worker.threads);
        }
    }

    /// Marks an account whose server could not be built (a password not kept, no Google client): it has no worker,
    /// and its status says why until it is run again.
    pub fn fail(&self, account_id: i64, reason: String) {
        self.stop(account_id);
        self.board().statuses.insert(account_id, Status { error: Some(reason) });
    }

    /// Syncs an account now.
    pub fn wake(&self, account_id: i64) {
        self.nudge(Some(account_id), false);
    }

    /// Syncs every account now, address books included.
    pub fn wake_all(&self) {
        self.nudge(None, true);
    }

    /// Syncs an account now, its address book included.
    pub fn sync_contacts(&self, account_id: i64) {
        self.nudge(Some(account_id), true);
    }

    /// Wakes an account's worker, or every one's without an account; with `contacts`, its address book syncs too.
    fn nudge(&self, account_id: Option<i64>, contacts: bool) {
        let workers = self.workers.lock().unwrap_or_else(PoisonError::into_inner);
        let chosen: Vec<&Worker> = match account_id {
            Some(id) => workers.get(&id).into_iter().collect(),
            None => workers.values().collect(),
        };
        for worker in chosen {
            if contacts {
                worker.contacts_due.store(true, Ordering::Release);
            }
            worker.signal.wake();
        }
    }

    /// The account's server.
    #[must_use]
    pub fn remote(&self, account_id: i64) -> Option<Arc<dyn Remote>> {
        self.workers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&account_id)
            .map(|w| w.remote.clone())
    }

    #[must_use]
    pub fn status(&self, account_id: i64) -> Status {
        self.board().statuses.get(&account_id).cloned().unwrap_or_default()
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        for worker in self.workers.lock().unwrap_or_else(PoisonError::into_inner).values() {
            worker.signal.stop();
        }
    }
}

fn work(job: &Job) {
    let mut contacts_at: Option<Instant> = None;
    while job.current() {
        job.set(Status::default());
        let error = guarded(|| cycle(job)).err();
        if !job.current() {
            break;
        }
        if job.contacts_due.swap(false, Ordering::AcqRel) || contacts_at.is_none_or(|at| at.elapsed() >= CONTACTS_EVERY)
        {
            contacts_at = Some(Instant::now());
            // A failed book sync leaves nothing to show: the mail's error stays.
            let _ = guarded(|| {
                sync_book(job);
                Ok(())
            });
        }
        job.set(Status { error });
        // A removed account ends its worker.
        let Ok(account) = job.store.account(job.account_id) else {
            break;
        };
        let every = account
            .check_new
            .then(|| Duration::from_secs(u64::from(account.check_minutes.max(1)) * 60));
        if !job.signal.sleep(every) {
            break;
        }
    }
}

/// Runs one step of a worker, a panic in it (a bug, a message nothing expected) turned into the step's error: the
/// account keeps syncing, and its status says what went wrong.
fn guarded(step: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(step)).unwrap_or_else(|panic| {
        let what = panic
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| panic.downcast_ref::<String>().cloned())
            .unwrap_or_default();
        Err(format!("Erro interno: {what}"))
    })
}

/// The order folders sync in: Thunderbird's autosync priority, inbox first, trash and junk last.
fn priority(folder: &FolderRow) -> u8 {
    match folder.role {
        Some(Role::Inbox) => 0,
        Some(Role::Sent) => 1,
        Some(Role::Drafts) => 2,
        None => 3,
        Some(Role::Archive) => 4,
        Some(Role::All) => 5,
        Some(Role::Junk) => 6,
        Some(Role::Trash) => 7,
    }
}

/// One pass over the account: folders, their changes, the bodies to prefetch. A worker stopped meanwhile leaves at
/// the next step.
fn cycle(job: &Job) -> Result<(), String> {
    let (store, remote) = (&*job.store, &*job.remote);
    let folders = remote.folders()?;
    if !job.current() {
        return Ok(());
    }
    store
        .replace_folders(job.account_id, &folders)
        .map_err(|e| e.to_string())?;
    let mut folders = store.folders(Some(job.account_id)).map_err(|e| e.to_string())?;
    folders.sort_by_key(priority);
    let mut first_error = None;
    for folder in &folders {
        if !job.current() {
            return Ok(());
        }
        if let Err(e) = sync_folder(job, folder) {
            first_error.get_or_insert(format!("{}: {e}", folder.name));
        }
    }
    for folder in &folders {
        let limit = match folder.role {
            Some(Role::Inbox) => PREFETCH_INBOX,
            Some(Role::Sent) => PREFETCH_OTHER,
            _ => continue,
        };
        for message in store.missing_bodies(folder.id, limit).map_err(|e| e.to_string())? {
            if !job.current() {
                return Ok(());
            }
            // A body that fails here opens on demand later.
            if let Ok(opened) = remote.open(folder, &message) {
                let _ = store.put_body(message.id, &opened);
            }
        }
    }
    first_error.map_or(Ok(()), Err)
}

/// Applies a folder's changes until the server has no more (or the cycle's share is spent). Each batch is fetched
/// and applied in the account's turn, and only while the worker is still the account's.
fn sync_folder(job: &Job, folder: &FolderRow) -> Result<(), String> {
    let store = &*job.store;
    let mut state = folder.sync_state.clone();
    // How the folder starts over once the server refused its state: done with the fresh sync's first batch, so the
    // messages kept stay while the server has not answered.
    let mut restart = None;
    let mut reset = false;
    for _ in 0..BATCHES {
        if !job.current() {
            return Ok(());
        }
        let turn = job.turn();
        match job.remote.sync(folder, state.as_deref())? {
            Synced::Batch(batch) => {
                if !job.current() {
                    return Ok(());
                }
                match restart.take() {
                    Some(how) => store.apply_restarted(folder.id, &batch, how),
                    None => store.apply(folder.id, &batch),
                }
                .map_err(|e| e.to_string())?;
                drop(turn);
                if !batch.more {
                    break;
                }
                state = Some(batch.state);
            }
            Synced::Reset(how) if !reset => {
                reset = true;
                restart = Some(how);
                state = None;
            }
            Synced::Reset(_) => return Err("o servidor recusou a sincronização duas vezes".into()),
        }
    }
    // The folder's total came with the folder list this cycle.
    store
        .refresh_older(folder.id, folder.total, false)
        .map_err(|e| e.to_string())
}

/// Pushes the address book's local changes, then applies the server's, while the worker is still the account's.
fn sync_book(job: &Job) {
    let (store, remote) = (&*job.store, &*job.remote);
    let Some(book) = remote.book() else {
        return;
    };
    let kind = if book.writable {
        BookKind::CardDav
    } else {
        BookKind::Exchange
    };
    let Ok(book_id) = store.ensure_book(job.account_id, kind, &book.name, &book.url) else {
        return;
    };
    let result = (|| -> Result<(), String> {
        let (changed, deleted) = store.pending_contacts(book_id).map_err(|e| e.to_string())?;
        for c in changed {
            if !job.current() {
                return Ok(());
            }
            let id = (!c.remote_id.is_empty()).then_some(c.remote_id.as_str());
            let etag = (!c.etag.is_empty()).then_some(c.etag.as_str());
            let (remote_id, etag) = remote.put_contact(&c.contact, id, etag)?;
            store
                .contact_pushed(c.id, c.revision, &remote_id, &etag)
                .map_err(|e| e.to_string())?;
        }
        for c in deleted {
            if !job.current() {
                return Ok(());
            }
            remote.delete_contact(&c.remote_id, (!c.etag.is_empty()).then_some(c.etag.as_str()))?;
            store.contact_purged(c.id, c.revision).map_err(|e| e.to_string())?;
        }
        let mut state = store.book(book_id).map_err(|e| e.to_string())?.sync_state;
        for _ in 0..BATCHES {
            let known = store.known_contacts(book_id).map_err(|e| e.to_string())?;
            let batch = remote.sync_contacts(state.as_deref(), &known)?;
            if !job.current() {
                return Ok(());
            }
            store.apply_contacts(book_id, &batch).map_err(|e| e.to_string())?;
            if !batch.more {
                break;
            }
            state = Some(batch.state);
        }
        Ok(())
    })();
    if job.current() {
        let _ = store.set_book_error(book_id, &result.err().unwrap_or_default());
    }
}

/// Waits on the server's push and wakes the worker when the inbox changes; a stopped worker's wait wakes nothing.
fn idle(job: &Job) {
    while job.current() {
        match job.remote.wait(IDLE) {
            Ok(true) => {
                if job.current() {
                    job.signal.wake();
                }
            }
            Ok(false) => {}
            Err(_) => {
                // A dropped connection rests a minute; stopping still ends it at once.
                let flags = job.signal.flags.lock().unwrap_or_else(PoisonError::into_inner);
                if flags.stop {
                    break;
                }
                drop(job.signal.ring.wait_timeout(flags, IDLE_RETRY));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{Receiver, Sender, channel};

    use pmail_core::sync::{Batch, Change, Header, RemoteFolder};
    use pmail_store::{MessageRow, NewAccount, Opened, Query, Restart, Server as Login};

    use super::*;
    use crate::remote::{Answering, Moves};
    use crate::source::{Act, Draft, Failure, Mailbox as _};
    use crate::stored::Stored;

    /// What the server was asked, and whether the account's turn was taken while it was.
    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Call {
        Sync { state: Option<String>, in_turn: bool },
        Act { in_turn: bool },
        Wait { in_turn: bool },
        Book,
    }

    /// A server driven by the test: each sync waits for the answer the test sends, each push wait until the test
    /// releases it, and every call is reported.
    struct Server {
        answers: Mutex<Receiver<Result<Synced, Failure>>>,
        waits: Mutex<Receiver<bool>>,
        calls: Mutex<Sender<Call>>,
        turn: Arc<Mutex<()>>,
        /// Whether listing the folders fails, so a cycle stops before its first sync.
        folders_fail: bool,
        push: bool,
        /// Whether the next sync panics once its answer comes, as a bug in reading a message would.
        sync_panics: AtomicBool,
    }

    impl Server {
        fn in_turn(&self) -> bool {
            self.turn.try_lock().is_err()
        }

        fn report(&self, call: Call) {
            let _ = self.calls.lock().unwrap().send(call);
        }
    }

    fn inbox_folder() -> RemoteFolder {
        RemoteFolder {
            id: "INBOX".into(),
            parent: None,
            name: "Entrada".into(),
            role: Some(Role::Inbox),
            unread: 0,
            total: 1,
        }
    }

    impl Remote for Server {
        fn check(&self) -> Result<(), Failure> {
            Ok(())
        }
        fn folders(&self) -> Result<Vec<RemoteFolder>, Failure> {
            if self.folders_fail {
                return Err("sem rede".into());
            }
            Ok(vec![inbox_folder()])
        }
        fn sync(&self, _: &FolderRow, state: Option<&str>) -> Result<Synced, Failure> {
            self.report(Call::Sync {
                state: state.map(str::to_owned),
                in_turn: self.in_turn(),
            });
            let answer = self
                .answers
                .lock()
                .unwrap()
                .recv()
                .unwrap_or_else(|_| Err("sem rede".into()));
            assert!(
                !self.sync_panics.swap(false, Ordering::AcqRel),
                "um defeito ao ler a mensagem"
            );
            answer
        }
        fn open(&self, _: &FolderRow, _: &MessageRow) -> Result<Opened, Failure> {
            Err("sem rede".into())
        }
        fn attachment(&self, _: &FolderRow, _: &MessageRow, _: &str) -> Result<Vec<u8>, Failure> {
            Err("sem rede".into())
        }
        fn act(&self, _: &Act, _: &Moves<'_>, ids: &[String]) -> Result<Vec<String>, Failure> {
            self.report(Call::Act {
                in_turn: self.in_turn(),
            });
            Ok(ids.to_vec())
        }
        fn send(&self, _: &Draft, _: Option<&Answering<'_>>) -> Result<(), Failure> {
            Ok(())
        }
        fn folder_new(&self, _: Option<&FolderRow>, _: &str) -> Result<String, Failure> {
            Err("sem rede".into())
        }
        fn folder_rename(&self, _: &FolderRow, _: &str) -> Result<(), Failure> {
            Err("sem rede".into())
        }
        fn folder_delete(&self, _: &FolderRow) -> Result<(), Failure> {
            Err("sem rede".into())
        }
        fn wait(&self, _: Duration) -> Result<bool, Failure> {
            self.report(Call::Wait {
                in_turn: self.in_turn(),
            });
            Ok(self.waits.lock().unwrap().recv().unwrap_or(false))
        }
        fn pushes(&self) -> bool {
            self.push
        }
        fn book(&self) -> Option<crate::remote::RemoteBook> {
            // Asked once per cycle, after the mail: the cycle is over.
            self.report(Call::Book);
            None
        }
    }

    /// An account on a [`Server`] the test drives, with its inbox holding `m1`, unread, synced to `s1`.
    struct Rig {
        store: Arc<Store>,
        engine: Arc<Engine>,
        server: Arc<Server>,
        account: i64,
        inbox: i64,
        answers: Sender<Result<Synced, Failure>>,
        waits: Sender<bool>,
        calls: Receiver<Call>,
    }

    fn header(id: &str, unread: bool) -> Header {
        Header {
            id: id.into(),
            subject: format!("Assunto {id}"),
            from_address: "bia@example.com".into(),
            received: 100,
            unread,
            ..Header::default()
        }
    }

    fn batch(changes: Vec<Change>, state: &str) -> Synced {
        Synced::Batch(Batch {
            changes,
            state: state.into(),
            more: false,
        })
    }

    fn rig(folders_fail: bool, push: bool) -> Rig {
        let store = Arc::new(Store::in_memory().unwrap());
        let engine = Arc::new(Engine::new(store.clone()));
        let endpoint = pmail_store::Endpoint {
            host: "imap.example.com".into(),
            port: 993,
            security: pmail_store::Security::Tls,
            username: "ana".into(),
            oauth: false,
        };
        let account = store
            .add_account(&NewAccount {
                name: "Ana".into(),
                full_name: String::new(),
                email: "ana@example.com".into(),
                server: Login::Imap {
                    incoming: endpoint.clone(),
                    outgoing: endpoint,
                },
            })
            .unwrap();
        store.replace_folders(account, &[inbox_folder()]).unwrap();
        let inbox = store.folder_by_role(account, Role::Inbox).unwrap().unwrap().id;
        store
            .apply(
                inbox,
                &Batch {
                    changes: vec![Change::Upsert(header("m1", true))],
                    state: "s1".into(),
                    more: false,
                },
            )
            .unwrap();
        let (answers, answered) = channel();
        let (waits, waited) = channel();
        let (called, calls) = channel();
        let server = Arc::new(Server {
            answers: Mutex::new(answered),
            waits: Mutex::new(waited),
            calls: Mutex::new(called),
            turn: engine.turn(account),
            folders_fail,
            push,
            sync_panics: AtomicBool::new(false),
        });
        Rig {
            store,
            engine,
            server,
            account,
            inbox,
            answers,
            waits,
            calls,
        }
    }

    impl Rig {
        fn run(&self) {
            self.engine.run(self.account, self.server.clone());
        }

        /// The next call `wanted` matches, the others before it passed over.
        fn next(&self, wanted: impl Fn(&Call) -> bool) -> Call {
            loop {
                let call = self.calls.recv().unwrap();
                if wanted(&call) {
                    return call;
                }
            }
        }

        /// Like [`Rig::next`], failing instead of waiting forever when no such call comes.
        fn next_within(&self, wanted: impl Fn(&Call) -> bool) -> Call {
            loop {
                let call = self
                    .calls
                    .recv_timeout(Duration::from_secs(10))
                    .expect("the worker made no further call");
                if wanted(&call) {
                    return call;
                }
            }
        }

        fn m1(&self) -> MessageRow {
            self.store
                .list(&Query::Folder(self.inbox), false, 10)
                .unwrap()
                .0
                .remove(0)
        }

        /// Stops the account's worker, lets every call it is waiting in end, and joins its threads.
        fn finish(self) -> (Arc<Store>, Arc<Engine>) {
            self.engine.stop(self.account);
            drop((self.answers, self.waits));
            self.engine.join_ended();
            (self.store, self.engine)
        }
    }

    #[test]
    fn a_window_act_is_not_undone_by_a_batch_fetched_before_it() {
        let rig = rig(false, false);
        let m1 = rig.m1().id;
        let stored = Stored::new(rig.engine.clone());
        rig.run();
        rig.next(|c| matches!(c, Call::Sync { .. }));

        // The worst order anything allows: the act lands while the old batch is on its way, unless the sync holds
        // the account's turn.
        let (acted_tx, acted_rx) = channel();
        let acting = std::thread::spawn(move || {
            let acted = stored.act(&Act::Read, &[m1.to_string()]);
            let _ = acted_tx.send(());
            acted
        });
        let free = rig.engine.turn(rig.account).try_lock().is_ok();
        if free {
            acted_rx.recv().unwrap();
        }
        rig.answers
            .send(Ok(batch(vec![Change::Upsert(header("m1", true))], "s2")))
            .unwrap();
        let acted = acting.join().unwrap();
        rig.next(|c| *c == Call::Book);
        let unread = rig.m1().unread;
        rig.finish();

        assert_eq!((acted.is_ok(), unread), (true, false));
    }

    #[test]
    fn a_window_act_holds_the_accounts_turn_on_the_server() {
        let rig = rig(false, false);
        let m1 = rig.m1().id;
        rig.engine.attach(rig.account, rig.server.clone());

        Stored::new(rig.engine.clone())
            .act(&Act::Read, &[m1.to_string()])
            .unwrap();

        let call = rig.next(|c| matches!(c, Call::Act { .. }));
        rig.finish();
        assert_eq!(call, Call::Act { in_turn: true });
    }

    #[test]
    fn waiting_for_the_servers_push_leaves_the_accounts_turn_free() {
        let rig = rig(true, true);
        rig.run();

        let call = rig.next(|c| matches!(c, Call::Wait { .. }));

        rig.finish();
        assert_eq!(call, Call::Wait { in_turn: false });
    }

    #[test]
    fn a_batch_a_stopped_worker_fetched_is_not_applied() {
        let rig = rig(false, false);
        rig.run();
        rig.next(|c| matches!(c, Call::Sync { .. }));

        rig.engine.stop(rig.account);
        rig.answers
            .send(Ok(batch(vec![Change::Upsert(header("m2", true))], "s2")))
            .unwrap();

        let inbox = rig.inbox;
        let (store, _) = rig.finish();
        assert_eq!(store.count(inbox).unwrap(), 1);
    }

    #[test]
    fn a_stopped_worker_does_not_bring_its_accounts_status_back() {
        let rig = rig(false, false);
        // Nothing to prefetch, so the cycle ends with the sync's failure.
        rig.store.put_body(rig.m1().id, &Opened::default()).unwrap();
        rig.run();
        rig.next(|c| matches!(c, Call::Sync { .. }));

        rig.engine.stop(rig.account);
        rig.answers.send(Err("o servidor caiu".into())).unwrap();

        let account = rig.account;
        let (_, engine) = rig.finish();
        assert_eq!(engine.status(account), Status::default());
    }

    #[test]
    fn a_folder_starting_over_keeps_its_messages_until_the_server_answers() {
        let rig = rig(false, false);
        rig.run();
        rig.next(|c| matches!(c, Call::Sync { .. }));
        rig.answers.send(Ok(Synced::Reset(Restart::NewIds))).unwrap();
        let fresh = rig.next(|c| matches!(c, Call::Sync { .. }));

        rig.answers.send(Err("sem rede".into())).unwrap();

        rig.next(|c| *c == Call::Book);
        let inbox = rig.inbox;
        let (store, _) = rig.finish();
        assert_eq!(
            (fresh, store.count(inbox).unwrap()),
            (
                Call::Sync {
                    state: None,
                    in_turn: true
                },
                1
            )
        );
    }

    #[test]
    fn a_panic_in_a_cycle_does_not_end_the_accounts_sync() {
        let rig = rig(false, false);
        rig.server.sync_panics.store(true, Ordering::Release);
        rig.run();
        rig.next(|c| matches!(c, Call::Sync { .. }));
        rig.answers.send(Err("sem rede".into())).unwrap();
        rig.next_within(|c| *c == Call::Book);

        rig.engine.wake(rig.account);
        let again = rig.next_within(|c| matches!(c, Call::Sync { .. }));
        rig.answers.send(Err("sem rede".into())).unwrap();

        rig.finish();
        assert!(matches!(again, Call::Sync { .. }));
    }
}
