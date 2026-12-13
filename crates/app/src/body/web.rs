//! What a body loads from outside itself (pictures, stylesheets, fonts), for Blitz to lay it out with.
//!
//! Laying out never waits on the network: what is already here (a `data:` address, or something fetched before)
//! is handed over at once, and the rest is fetched in the background while the body shows without it. Once those
//! fetches end, laying the body out again finds them here.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use blitz_traits::net::{Bytes, NetHandler, NetProvider, Request};

/// How many fetches run at once.
const WORKERS: usize = 6;
/// How much fetched data stays, in bytes; the oldest goes first past it.
const KEPT: usize = 256 * 1024 * 1024;
/// How long an address that failed stays failed before it is fetched again: the network may be back.
const RETRY: Duration = Duration::from_secs(60);

/// Fetches an address's bytes; an error says why it could not.
pub type Fetch = dyn Fn(&str) -> Result<Vec<u8>, String> + Send + Sync;

/// The fetched resources of every body, shared by the bodies of a window.
#[derive(Clone)]
pub struct Web(Arc<Shared>);

struct Shared {
    fetch: Option<Box<Fetch>>,
    state: Mutex<State>,
    /// Signalled whenever a fetch ends.
    ended: Condvar,
}

struct State {
    done: HashMap<String, Bytes>,
    /// The addresses whose fetch failed, why and when.
    failed: HashMap<String, (String, Instant)>,
    retry: Duration,
    /// The fetched addresses, oldest first.
    order: VecDeque<String>,
    kept: usize,
    queued: VecDeque<String>,
    /// Queued or being fetched.
    asked: HashSet<String>,
    workers: usize,
}

impl Web {
    /// Fetches with `fetch`, in the background.
    pub fn new(fetch: impl Fn(&str) -> Result<Vec<u8>, String> + Send + Sync + 'static) -> Self {
        Self::with(Some(Box::new(fetch)))
    }

    /// Fetches over HTTP(S), as a browser would load a page's pictures and stylesheets.
    #[must_use]
    pub fn online() -> Self {
        Self::new(get)
    }

    /// Fetches nothing: only `data:` addresses load.
    #[must_use]
    pub fn offline() -> Self {
        Self::with(None)
    }

    fn with(fetch: Option<Box<Fetch>>) -> Self {
        let state = State {
            done: HashMap::new(),
            failed: HashMap::new(),
            retry: RETRY,
            order: VecDeque::new(),
            kept: 0,
            queued: VecDeque::new(),
            asked: HashSet::new(),
            workers: 0,
        };
        Self(Arc::new(Shared {
            fetch,
            state: Mutex::new(state),
            ended: Condvar::new(),
        }))
    }

    /// Fetches again an address that failed once `wait` has passed since.
    #[must_use]
    pub fn retry_after(self, wait: Duration) -> Self {
        self.state().retry = wait;
        self
    }

    /// Waits until the fetches of `urls` have ended.
    pub fn settle(&self, urls: &[String]) {
        let mut state = self.state();
        while urls.iter().any(|url| state.asked.contains(url)) {
            state = self.0.ended.wait(state).unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// A provider for one layout, which tells `watch` what it hands over and what it leaves out.
    pub(super) fn provider(&self, watch: Arc<Watch>) -> Arc<dyn NetProvider> {
        Arc::new(Provider {
            web: self.clone(),
            watch,
        })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Queues `url` unless it is already asked for, and starts a worker when fewer than [`WORKERS`] run.
    fn ask(&self, url: &str) {
        let mut state = self.state();
        if !state.asked.insert(url.to_owned()) {
            return;
        }
        state.queued.push_back(url.to_owned());
        if state.workers < WORKERS {
            state.workers += 1;
            drop(state);
            let web = self.clone();
            let started = std::thread::Builder::new()
                .name("pmail-web".into())
                .spawn(move || web.work());
            if started.is_err() {
                // No thread: the address stays unfetched, as if it had failed.
                let mut state = self.state();
                state.workers -= 1;
                state.queued.retain(|u| u != url);
                state.asked.remove(url);
                drop(state);
                self.0.ended.notify_all();
            }
        }
    }

    /// Fetches queued addresses until none is left.
    fn work(&self) {
        loop {
            let Some(url) = ({
                let mut state = self.state();
                let next = state.queued.pop_front();
                if next.is_none() {
                    state.workers -= 1;
                }
                next
            }) else {
                return;
            };
            let got = match &self.0.fetch {
                Some(fetch) => fetch(&url).map(Bytes::from),
                None => Err("offline".to_owned()),
            };
            let mut state = self.state();
            match got {
                Ok(bytes) => {
                    state.failed.remove(&url);
                    state.kept += bytes.len();
                    state.done.insert(url.clone(), bytes);
                    state.order.push_back(url.clone());
                    while state.kept > KEPT {
                        let Some(oldest) = state.order.pop_front() else { break };
                        if let Some(bytes) = state.done.remove(&oldest) {
                            state.kept -= bytes.len();
                        }
                    }
                }
                Err(error) => {
                    state.failed.insert(url.clone(), (error, Instant::now()));
                }
            }
            state.asked.remove(&url);
            drop(state);
            self.0.ended.notify_all();
        }
    }
}

/// The most a fetched resource may weigh: a mail's picture is rarely past a few megabytes.
const LARGEST: u64 = 32 * 1024 * 1024;

/// Fetches `url` over HTTP(S); a status other than 2xx is an error.
fn get(url: &str) -> Result<Vec<u8>, String> {
    use ureq::Agent;
    use ureq::tls::{TlsConfig, TlsProvider};

    static AGENT: std::sync::OnceLock<Agent> = std::sync::OnceLock::new();
    let agent = AGENT.get_or_init(|| {
        Agent::config_builder()
            .user_agent("PMail")
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_global(Some(Duration::from_secs(30)))
            .tls_config(
                TlsConfig::builder()
                    .provider(TlsProvider::Rustls)
                    .unversioned_rustls_crypto_provider(Arc::new(ring()))
                    .build(),
            )
            .build()
            .into()
    });
    agent
        .get(url)
        .call()
        .map_err(|e| e.to_string())?
        .body_mut()
        .with_config()
        .limit(LARGEST)
        .read_to_vec()
        .map_err(|e| e.to_string())
}

/// rustls's *ring* provider, deprecated for lacking post-quantum key exchange; aws-lc-rs needs cmake and a C
/// toolchain at build, which the Windows cross-build avoids (as `pmail-ews` does).
#[expect(deprecated, reason = "the only provider that builds without a C toolchain")]
fn ring() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

/// What a layout's provider did: how many resources it handed over, and which it left out to fetch first.
#[derive(Default)]
pub(super) struct Watch {
    delivered: AtomicUsize,
    missed: Mutex<Vec<String>>,
}

impl Watch {
    /// How many resources were handed over so far: one more means the layout has something new to take in.
    pub(super) fn delivered(&self) -> usize {
        self.delivered.load(Ordering::Acquire)
    }

    /// The addresses left out, each once.
    pub(super) fn missed(&self) -> Vec<String> {
        let mut missed = self.missed.lock().unwrap_or_else(PoisonError::into_inner).clone();
        missed.sort_unstable();
        missed.dedup();
        missed
    }

    fn deliver(&self) {
        self.delivered.fetch_add(1, Ordering::AcqRel);
    }
}

struct Provider {
    web: Web,
    watch: Arc<Watch>,
}

impl NetProvider for Provider {
    fn fetch(&self, _doc_id: usize, request: Request, handler: Box<dyn NetHandler>) {
        let url = request.url;
        let address = url.as_str().to_owned();
        match url.scheme() {
            "data" => match data_url::DataUrl::process(&address)
                .ok()
                .and_then(|d| d.decode_to_vec().ok())
            {
                Some((bytes, _)) => {
                    self.watch.deliver();
                    handler.bytes(address, Bytes::from(bytes));
                }
                None => handler.error(address, "a data address that does not decode".into()),
            },
            "http" | "https" if self.web.0.fetch.is_some() => {
                let known = {
                    let state = self.web.state();
                    match state.done.get(&address) {
                        Some(bytes) => Some(Ok(bytes.clone())),
                        None => state
                            .failed
                            .get(&address)
                            .filter(|(_, when)| when.elapsed() < state.retry)
                            .map(|(error, _)| Err(error.clone())),
                    }
                };
                match known {
                    Some(Ok(bytes)) => {
                        self.watch.deliver();
                        handler.bytes(address, bytes);
                    }
                    Some(Err(error)) => handler.error(address, error),
                    None => {
                        self.web.ask(&address);
                        self.watch
                            .missed
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .push(address);
                    }
                }
            }
            _ => handler.error(address, "not loaded".into()),
        }
    }
}
