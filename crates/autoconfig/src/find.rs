//! The lookups, run at once on threads, and the ranking of what they found.
//!
//! Each lookup is a blocking call on its own thread; a phase waits for its threads on a channel until their
//! priority settles or its deadline passes, and leaves the stragglers behind to end on their own timeouts.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use crate::autodiscover::{self, Answer, Step};
use crate::config::{self, Config, Offer};
use crate::dns::{self, Kind};
use crate::domain::{self, Address};
use crate::net::{Credentials, Net, Service, SignInError};
use crate::{Endpoint, Error, Found, Security, Source};

/// When the lookups (autoconfig, the ISP database, MX, Autodiscover) are given up on.
const LOOKUPS: Duration = Duration::from_secs(13);
/// When the guess, which runs only after the lookups found nothing, is given up on.
const GUESS: Duration = Duration::from_secs(19);

/// Thunderbird's timeout for its ISP database.
const ISPDB_TIMEOUT: Duration = Duration::from_secs(10);
/// Thunderbird's timeout for everything else; the DNS and probe timeouts follow it.
const TIMEOUT: Duration = Duration::from_secs(5);

const ISPDB: &str = "https://live.thunderbird.net/autoconfig/v1.1/";
const XML: &str = "application/xml,text/xml,*/*";
/// Gmail's own domains: Google without asking anyone.
const GOOGLE_DOMAINS: &[&str] = &["gmail.com", "googlemail.com"];
/// Where Google Workspace's MX records point.
const GOOGLE_MX: &[&str] = &["google.com", "googlemail.com"];

/// A cheap EWS request that needs a signed-in user: the inbox's id.
const EWS_PROBE: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"
    xmlns:t="http://schemas.microsoft.com/exchange/services/2006/types"
    xmlns:m="http://schemas.microsoft.com/exchange/services/2006/messages">
  <soap:Header><t:RequestServerVersion Version="Exchange2010_SP2"/></soap:Header>
  <soap:Body><m:GetFolder><m:FolderShape><t:BaseShape>IdOnly</t:BaseShape></m:FolderShape>
    <m:FolderIds><t:DistinguishedFolderId Id="inbox"/></m:FolderIds></m:GetFolder></soap:Body>
</soap:Envelope>"#;

/// Every way found to set the account up, best first (the order the app offers them): Exchange from Autodiscover
/// when it signed in with this password, Google, the IMAP configurations by source (the ISP's own file, the ISP
/// database, the MX's), then what the guess found. Blocks for 19 seconds at most.
///
/// # Errors
/// [`Error::InvalidAddress`] when `email` is not an address, [`Error::PopOnly`] when the provider offers only
/// POP3, [`Error::NotFound`] when nothing answered.
pub fn find(email: &str, password: &str) -> Result<Vec<Found>, Error> {
    let start = Instant::now();
    let deadlines = Deadlines {
        lookups: Arc::new(At(start + LOOKUPS)),
        guess: Arc::new(At(start + GUESS)),
    };
    discover(
        email,
        password,
        &(Arc::new(crate::net::Web) as Arc<dyn Net>),
        &deadlines,
    )
}

/// The moment a phase is given up on.
pub(crate) trait Deadline: Send + Sync {
    /// Calls `wake` once the deadline has passed, at once if it already has.
    fn notify(&self, wake: Box<dyn FnOnce() + Send>);
}

/// A deadline on the real clock.
struct At(Instant);

impl Deadline for At {
    fn notify(&self, wake: Box<dyn FnOnce() + Send>) {
        let at = self.0;
        thread::spawn(move || {
            thread::sleep(at.saturating_duration_since(Instant::now()));
            wake();
        });
    }
}

/// When each phase is given up on.
#[derive(Clone)]
pub(crate) struct Deadlines {
    pub lookups: Arc<dyn Deadline>,
    pub guess: Arc<dyn Deadline>,
}

pub(crate) fn discover(
    email: &str,
    password: &str,
    net: &Arc<dyn Net>,
    deadlines: &Deadlines,
) -> Result<Vec<Found>, Error> {
    let address = domain::split(email).ok_or_else(|| Error::InvalidAddress(email.trim().to_owned()))?;
    if GOOGLE_DOMAINS.contains(&address.domain.as_str()) {
        return Ok(vec![Found::Google]);
    }
    let names = Arc::new(names(&address, password));
    let mut findings = lookups(net, &address, &names, &deadlines.lookups);
    if let Ok(found) = rank(&address.domain, &findings) {
        return Ok(found);
    }
    let names = if findings.refused { Arc::new(Vec::new()) } else { names };
    findings.guessed = guess(net, &address, &names, &deadlines.guess);
    rank(&address.domain, &findings)
}

/// The NTLM user names Windows servers commonly take, in the order tried: the bare name, the address, then the
/// name in the domain's `NetBIOS` domain. None without a password: a sign-in that cannot work would only count
/// against the account.
fn names(address: &Address, password: &str) -> Vec<Credentials> {
    if password.is_empty() {
        return Vec::new();
    }
    let credentials = |username: String, domain: String| Credentials {
        username,
        domain,
        password: password.into(),
    };
    vec![
        credentials(address.local.clone(), String::new()),
        credentials(address.email(), String::new()),
        credentials(address.local.clone(), domain::netbios(&address.domain)),
    ]
}

/// A user name as `pmail-ews` takes it: `DOMAIN\user` when the domain is not left to the server.
fn qualified(credentials: &Credentials) -> String {
    if credentials.domain.is_empty() {
        credentials.username.clone()
    } else {
        format!("{}\\{}", credentials.domain, credentials.username)
    }
}

/// What a lookup of the first phase answered.
enum Lookup {
    Configs(Vec<(Source, Config)>),
    MxHost(Option<String>),
    /// Refused when Autodiscover refused the password.
    Exchange(Result<Found, SignInError>),
}

/// The first phase, all at once: autoconfig, the ISP database and MX (first success by priority), the MX host
/// itself (for Google), and Autodiscover.
fn lookups(
    net: &Arc<dyn Net>,
    address: &Address,
    names: &Arc<Vec<Credentials>>,
    deadline: &Arc<dyn Deadline>,
) -> Findings {
    let (mx_sender, mx_host) = mpsc::channel();
    let tasks: Vec<Task<Lookup>> = vec![
        {
            let (net, address, deadline) = (net.clone(), address.clone(), deadline.clone());
            Box::new(move || Ok(Lookup::Configs(configs(&net, &address, mx_host, &deadline))))
        },
        {
            let (net, domain) = (net.clone(), address.domain.clone());
            Box::new(move || {
                let host = resolve(net.as_ref(), &domain, Kind::Mx, dns::mx_hosts)
                    .ok()
                    .and_then(|hosts| hosts.into_iter().next());
                // The MX lookup of `configs` waits for it; gone when it ended first.
                let _ = mx_sender.send(host.clone());
                Ok(Lookup::MxHost(host))
            })
        },
        {
            let (net, address, names, deadline) = (net.clone(), address.clone(), names.clone(), deadline.clone());
            Box::new(move || Ok(Lookup::Exchange(exchange(&net, &address, &names, &deadline, 0))))
        },
    ];
    let mut findings = Findings::default();
    for (_, lookup) in gather(tasks, deadline.as_ref(), |slots| !slots.contains(&Slot::Pending)) {
        match lookup {
            Lookup::Configs(configs) => findings.configs = configs,
            Lookup::MxHost(host) => {
                findings.google = host.is_some_and(|host| GOOGLE_MX.contains(&domain::base_domain(&host).as_str()));
            }
            Lookup::Exchange(Ok(exchange)) => findings.exchange = Some(exchange),
            Lookup::Exchange(Err(SignInError::Refused)) => findings.refused = true,
            Lookup::Exchange(Err(SignInError::Failed(_))) => {}
        }
    }
    findings
}

/// Autoconfig, the ISP database and MX, by Thunderbird's priority: the first that answers once those before it
/// failed, with whichever others had answered by then.
fn configs(
    net: &Arc<dyn Net>,
    address: &Address,
    mx_host: Receiver<Option<String>>,
    deadline: &Arc<dyn Deadline>,
) -> Vec<(Source, Config)> {
    let domain = address.domain.clone();
    let tasks: Vec<Task<Config>> = vec![
        isp(net, address, &domain, true, deadline),
        ispdb(net, address, &domain),
        {
            let (net, address, deadline) = (net.clone(), address.clone(), deadline.clone());
            Box::new(move || {
                let host = mx_host.recv().ok().flatten().ok_or("sem registro MX")?;
                by_mx(&net, &address, &host, &deadline)
            })
        },
    ];
    let sources = [Source::Isp, Source::Ispdb, Source::Mx];
    first_by_priority(tasks, deadline.as_ref())
        .into_iter()
        .map(|(i, config)| (sources[i], config))
        .collect()
}

/// The provider's own file: `autoconfig.<domain>`, then, when `optional`, the domain's `.well-known` path; over
/// HTTPS, then over HTTP unless the lookup is by MX.
fn isp(
    net: &Arc<dyn Net>,
    address: &Address,
    domain: &str,
    optional: bool,
    deadline: &Arc<dyn Deadline>,
) -> Task<Config> {
    let query = format!("?emailaddress={}", encode(&address.email()));
    let mut paths = vec![format!("autoconfig.{domain}/mail/config-v1.1.xml{query}")];
    if optional {
        paths.push(format!("{domain}/.well-known/autoconfig/mail/config-v1.1.xml{query}"));
    }
    let mut urls: Vec<String> = paths.iter().map(|path| format!("https://{path}")).collect();
    if optional {
        urls.extend(paths.iter().map(|path| format!("http://{path}")));
    }
    let (net, address, deadline) = (net.clone(), address.clone(), deadline.clone());
    Box::new(move || {
        let tasks: Vec<Task<Config>> = urls
            .into_iter()
            .map(|url| {
                let (net, address) = (net.clone(), address.clone());
                Box::new(move || fetch_config(net.as_ref(), &url, TIMEOUT, &address)) as Task<Config>
            })
            .collect();
        first(
            first_by_priority(tasks, deadline.as_ref()),
            "o provedor não publica configuração",
        )
    })
}

/// Thunderbird's ISP database.
fn ispdb(net: &Arc<dyn Net>, address: &Address, domain: &str) -> Task<Config> {
    let (net, address, url) = (net.clone(), address.clone(), format!("{ISPDB}{domain}"));
    Box::new(move || fetch_config(net.as_ref(), &url, ISPDB_TIMEOUT, &address))
}

/// The lookups for the domain the MX host belongs to, and that domain with one label more first, when it differs
/// from the address's own.
fn by_mx(net: &Arc<dyn Net>, address: &Address, host: &str, deadline: &Arc<dyn Deadline>) -> Result<Config, String> {
    let base = domain::base_domain(host);
    if base == address.domain {
        return Err("o MX é do próprio domínio".into());
    }
    let mut tasks = Vec::new();
    if let Some(deeper) = domain::next_subdomain(host).filter(|deeper| *deeper != base) {
        tasks.push(isp(net, address, &deeper, false, deadline));
        tasks.push(ispdb(net, address, &deeper));
    }
    tasks.push(isp(net, address, &base, false, deadline));
    tasks.push(ispdb(net, address, &base));
    first(first_by_priority(tasks, deadline.as_ref()), "nada para o domínio do MX")
}

fn fetch_config(net: &dyn Net, url: &str, timeout: Duration, address: &Address) -> Result<Config, String> {
    let reply = net.get(url, XML, timeout)?;
    if reply.status != 200 {
        return Err(format!("HTTP {}", reply.status));
    }
    config::parse(&reply.body, address)
}

/// A DNS lookup over HTTPS, from Google's resolver or else Cloudflare's.
fn resolve<T>(net: &dyn Net, name: &str, kind: Kind, parse: fn(&str) -> Result<T, String>) -> Result<T, String> {
    let mut failure = String::new();
    for (url, accept) in dns::urls(name, kind) {
        match net.get(&url, accept, TIMEOUT) {
            Ok(reply) if reply.status == 200 => match parse(&reply.body) {
                Ok(records) => return Ok(records),
                Err(e) => failure = e,
            },
            Ok(reply) => failure = format!("HTTP {}", reply.status),
            Err(e) => failure = e,
        }
    }
    Err(failure)
}

/// Exchange Autodiscover for an address, `hop` redirects deep.
///
/// Every address is first knocked on without credentials, at once; then the best that asked for them is signed in
/// to with each user name in turn. A password refused there ends the lookup: trying it on every server would
/// count several failed sign-ins against an account that locks after a few.
fn exchange(
    net: &Arc<dyn Net>,
    address: &Address,
    names: &Arc<Vec<Credentials>>,
    deadline: &Arc<dyn Deadline>,
    hop: u8,
) -> Result<Found, SignInError> {
    let body: Arc<str> = autodiscover::request(&address.email()).into();
    let [first_url, second_url, plain_url] = autodiscover::urls(&address.domain);
    let knock_at = |url: String, secure: bool| -> Task<Step> {
        let (net, body, domain) = (net.clone(), body.clone(), address.domain.clone());
        Box::new(move || knock(net.as_ref(), &url, secure, &body, &domain))
    };
    let srv: Task<Step> = {
        let (net, body, domain) = (net.clone(), body.clone(), address.domain.clone());
        Box::new(move || {
            let name = format!("_autodiscover._tcp.{domain}");
            let target = resolve(net.as_ref(), &name, Kind::Srv, dns::srv_records)?
                .into_iter()
                .next()
                .ok_or("sem registro SRV")?
                .target;
            knock(net.as_ref(), &autodiscover::srv_url(&target), true, &body, &domain)
        })
    };
    let tasks = vec![
        knock_at(first_url, true),
        knock_at(second_url, true),
        knock_at(plain_url, false),
        srv,
    ];
    for (_, step) in first_by_priority(tasks, deadline.as_ref()) {
        let (xml, username) = match step {
            Step::Answer(xml) => (xml, address.email()),
            Step::SignIn(url) => match sign_in(net.as_ref(), &url, &body, names) {
                Ok(signed) => signed,
                Err(SignInError::Refused) => return Err(SignInError::Refused),
                Err(SignInError::Failed(_)) => continue,
            },
            Step::Follow(_) | Step::Nothing => continue,
        };
        match autodiscover::parse(&xml) {
            Ok(Answer::Settings { ews_url, display_name }) => {
                return Ok(Found::Exchange {
                    ews_url,
                    username,
                    display_name,
                    source: Source::Autodiscover,
                });
            }
            Ok(Answer::Redirect(to)) if hop < 2 => {
                if let Some(next) = domain::split(&to) {
                    return exchange(net, &next, names, deadline, hop + 1);
                }
            }
            Ok(Answer::Redirect(_)) | Err(_) => {}
        }
    }
    Err(SignInError::Failed("nenhum Autodiscover respondeu".into()))
}

/// An unauthenticated post to an Autodiscover address, following one redirect; plain HTTP counts only when it
/// redirects to HTTPS.
fn knock(net: &dyn Net, url: &str, secure: bool, body: &str, domain: &str) -> Result<Step, String> {
    let reply = net.post(url, body, TIMEOUT)?;
    let (url, step) = match autodiscover::classify(url, &reply, domain) {
        Step::Follow(target) => {
            let reply = net.post(&target, body, TIMEOUT)?;
            let step = autodiscover::classify(&target, &reply, domain);
            (target, step)
        }
        step if secure => (url.to_owned(), step),
        _ => return Err(format!("{url} não leva a HTTPS")),
    };
    match step {
        Step::SignIn(_) | Step::Answer(_) => Ok(step),
        Step::Follow(_) | Step::Nothing => Err(format!("{url} não é um Autodiscover")),
    }
}

/// Signs in with each user name in turn: the reply and the user name that got it.
fn sign_in(net: &dyn Net, url: &str, body: &str, names: &[Credentials]) -> Result<(String, String), SignInError> {
    for credentials in names {
        match net.post_ntlm(url, body, credentials) {
            Ok(reply) => return Ok((reply, qualified(credentials))),
            Err(SignInError::Refused) => {}
            Err(failed @ SignInError::Failed(_)) => return Err(failed),
        }
    }
    Err(SignInError::Refused)
}

/// What a probe of the guess found.
enum Guessed {
    Incoming(Endpoint),
    Outgoing(Endpoint),
    Exchange(Found),
}

/// The second phase, when nothing else answered: the usual host names, TLS before STARTTLS, never plain; and the
/// usual EWS addresses.
fn guess(
    net: &Arc<dyn Net>,
    address: &Address,
    names: &Arc<Vec<Credentials>>,
    deadline: &Arc<dyn Deadline>,
) -> Vec<Found> {
    let domain = &address.domain;
    let hosts = |prefix: &str| [format!("{prefix}.{domain}"), format!("mail.{domain}"), domain.clone()];
    let probes = |service, hosts: [String; 3], ports: [(u16, Security); 2]| -> Task<Guessed> {
        let (net, deadline, username) = (net.clone(), deadline.clone(), address.email());
        Box::new(move || {
            let tasks: Vec<Task<Endpoint>> = hosts
                .iter()
                .flat_map(|host| ports.map(|(port, security)| (host.clone(), port, security)))
                .map(|(host, port, security)| {
                    let (net, username) = (net.clone(), username.clone());
                    Box::new(move || {
                        net.probe(&host, port, service, security, TIMEOUT)?;
                        Ok(Endpoint {
                            host,
                            port,
                            security,
                            username,
                            oauth: false,
                        })
                    }) as Task<Endpoint>
                })
                .collect();
            let endpoint = first(first_by_priority(tasks, deadline.as_ref()), "nenhum servidor respondeu")?;
            Ok(match service {
                Service::Imap => Guessed::Incoming(endpoint),
                Service::Smtp => Guessed::Outgoing(endpoint),
            })
        })
    };
    let tasks = vec![
        probes(
            Service::Imap,
            hosts("imap"),
            [(993, Security::Tls), (143, Security::StartTls)],
        ),
        probes(
            Service::Smtp,
            hosts("smtp"),
            [(465, Security::Tls), (587, Security::StartTls)],
        ),
        ews(net, address, names, deadline),
    ];
    let (mut incoming, mut outgoing, mut found) = (None, None, Vec::new());
    for (_, guessed) in gather(tasks, deadline.as_ref(), |slots| !slots.contains(&Slot::Pending)) {
        match guessed {
            Guessed::Incoming(endpoint) => incoming = Some(endpoint),
            Guessed::Outgoing(endpoint) => outgoing = Some(endpoint),
            Guessed::Exchange(exchange) => found.push(exchange),
        }
    }
    if let (Some(incoming), Some(outgoing)) = (incoming, outgoing) {
        found.push(Found::Imap {
            incoming,
            outgoing,
            source: Source::Guess,
        });
    }
    found
}

/// EWS at `mail.<domain>` or `<domain>`: a 401 offering Windows sign-in marks Exchange, and a sign-in that works
/// names the user; when none does, the address is the likeliest name.
fn ews(
    net: &Arc<dyn Net>,
    address: &Address,
    names: &Arc<Vec<Credentials>>,
    deadline: &Arc<dyn Deadline>,
) -> Task<Guessed> {
    let (net, address, names, deadline) = (net.clone(), address.clone(), names.clone(), deadline.clone());
    Box::new(move || {
        let urls = [
            format!("https://mail.{}", address.domain),
            format!("https://{}", address.domain),
        ];
        let tasks: Vec<Task<String>> = urls
            .into_iter()
            .map(|base| {
                let net = net.clone();
                Box::new(move || {
                    let url = format!("{base}/EWS/Exchange.asmx");
                    let reply = net.post(&url, "", TIMEOUT)?;
                    if autodiscover::is_ews(&reply) {
                        Ok(url)
                    } else {
                        Err(format!("{url} não é EWS"))
                    }
                }) as Task<String>
            })
            .collect();
        let ews_url = first(first_by_priority(tasks, deadline.as_ref()), "sem EWS")?;
        let username =
            sign_in(net.as_ref(), &ews_url, EWS_PROBE, &names).map_or_else(|_| address.email(), |(_, name)| name);
        Ok(Guessed::Exchange(Found::Exchange {
            ews_url,
            username,
            display_name: String::new(),
            source: Source::Guess,
        }))
    })
}

/// A blocking lookup run on its own thread.
type Task<T> = Box<dyn FnOnce() -> Result<T, String> + Send>;

/// What a waiting phase hears.
enum Event<T> {
    Done(usize, Result<T, String>),
    Expired,
}

/// Runs the tasks at once and answers, in priority order, the results in by the time the first success settled
/// (see [`settle`]) or the deadline passed.
fn first_by_priority<T: Send + 'static>(tasks: Vec<Task<T>>, deadline: &dyn Deadline) -> Vec<(usize, T)> {
    gather(tasks, deadline, |slots| settle(slots) != Settle::Waiting)
}

/// Runs the tasks at once until `enough` says so or the deadline passes, and answers the successes in order.
fn gather<T: Send + 'static>(
    tasks: Vec<Task<T>>,
    deadline: &dyn Deadline,
    enough: impl Fn(&[Slot]) -> bool,
) -> Vec<(usize, T)> {
    let (sender, events) = mpsc::channel();
    let mut slots = vec![Slot::Pending; tasks.len()];
    let mut results: Vec<Option<T>> = tasks.iter().map(|_| None).collect();
    for (index, task) in tasks.into_iter().enumerate() {
        let sender: Sender<Event<T>> = sender.clone();
        thread::spawn(move || {
            // Gone when the phase ended first.
            let _ = sender.send(Event::Done(index, task()));
        });
    }
    let expiry = sender.clone();
    deadline.notify(Box::new(move || {
        let _ = expiry.send(Event::Expired);
    }));
    drop(sender);
    while !enough(&slots) {
        match events.recv() {
            Ok(Event::Done(index, result)) => record(&mut slots, &mut results, index, result),
            Ok(Event::Expired) | Err(_) => break,
        }
    }
    // Whatever else is already in counts too.
    while let Ok(event) = events.try_recv() {
        if let Event::Done(index, result) = event {
            record(&mut slots, &mut results, index, result);
        }
    }
    results
        .into_iter()
        .enumerate()
        .filter_map(|(i, result)| result.map(|value| (i, value)))
        .collect()
}

fn record<T>(slots: &mut [Slot], results: &mut [Option<T>], index: usize, result: Result<T, String>) {
    match result {
        Ok(value) => {
            slots[index] = Slot::Done;
            results[index] = Some(value);
        }
        Err(_) => slots[index] = Slot::Failed,
    }
}

/// The best of a priority queue's results.
fn first<T>(results: Vec<(usize, T)>, nothing: &str) -> Result<T, String> {
    results
        .into_iter()
        .next()
        .map(|(_, value)| value)
        .ok_or_else(|| nothing.to_owned())
}

/// Percent-encodes a query value.
fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => char::from(b).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// A task of a priority queue, as the orchestration sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Slot {
    Pending,
    Failed,
    Done,
}

/// Where a priority queue stands (Thunderbird's `promiseFirstSuccessful`): the first success wins once every task
/// before it has failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Settle {
    Winner(usize),
    AllFailed,
    Waiting,
}

pub(crate) fn settle(slots: &[Slot]) -> Settle {
    for (index, slot) in slots.iter().enumerate() {
        match slot {
            Slot::Failed => {}
            Slot::Done => return Settle::Winner(index),
            Slot::Pending => return Settle::Waiting,
        }
    }
    Settle::AllFailed
}

/// What the lookups found, to be ranked.
#[derive(Debug, Default)]
pub(crate) struct Findings {
    pub exchange: Option<Found>,
    /// Autodiscover refused the password: the guess signs in to nothing, not to count more failures.
    pub refused: bool,
    pub google: bool,
    pub configs: Vec<(Source, Config)>,
    pub guessed: Vec<Found>,
}

/// Orders the findings, best first, dropping duplicates and, for a Google account, Gmail's IMAP.
pub(crate) fn rank(domain: &str, findings: &Findings) -> Result<Vec<Found>, Error> {
    let mut ranked: Vec<Found> = findings.exchange.iter().cloned().collect();
    if findings.google {
        ranked.push(Found::Google);
    }
    let mut pop_only = None;
    let offers = findings
        .configs
        .iter()
        .filter_map(|(source, config)| match config.offer(*source) {
            Offer::Found(found) => Some(found),
            Offer::PopOnly(host) => {
                pop_only.get_or_insert(host);
                None
            }
            Offer::Incomplete => None,
        });
    for found in offers
        .collect::<Vec<_>>()
        .into_iter()
        .chain(findings.guessed.iter().cloned())
    {
        let gmail = matches!(&found, Found::Imap { incoming, .. }
            if incoming.host.ends_with("gmail.com") || incoming.host.ends_with("googlemail.com"));
        if (!findings.google || !gmail) && !ranked.iter().any(|kept| same(kept, &found)) {
            ranked.push(found);
        }
    }
    if ranked.is_empty() {
        return Err(pop_only.map_or_else(|| Error::NotFound(domain.to_owned()), Error::PopOnly));
    }
    Ok(ranked)
}

/// The same servers, whatever the source.
fn same(a: &Found, b: &Found) -> bool {
    match (a, b) {
        (
            Found::Imap {
                incoming: i1,
                outgoing: o1,
                ..
            },
            Found::Imap {
                incoming: i2,
                outgoing: o2,
                ..
            },
        ) => i1 == i2 && o1 == o2,
        (
            Found::Exchange {
                ews_url: u1,
                username: n1,
                ..
            },
            Found::Exchange {
                ews_url: u2,
                username: n2,
                ..
            },
        ) => u1 == u2 && n1 == n2,
        (Found::Google, Found::Google) => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};
    use std::sync::Mutex;

    use super::*;
    use crate::config::{Protocol, Server};
    use crate::net::{Credentials, Reply, Service, SignInError};
    use crate::{Endpoint, Security};

    const ISPDB_OUTLOOK: &str = include_str!("testdata/ispdb-outlook.com.xml");
    const AUTODISCOVER: &str = include_str!("testdata/autodiscover-settings.xml");

    /// A network that answers from tables and records what it was asked.
    #[derive(Default)]
    struct Fake {
        gets: HashMap<String, Reply>,
        posts: HashMap<String, Reply>,
        sign_ins: HashMap<(String, String, String), Result<String, SignInError>>,
        servers: HashSet<(String, u16)>,
        /// Every request blocks for good, as a server that never answers.
        hang: bool,
        asked: Mutex<Vec<(String, Duration)>>,
        signed: Mutex<Vec<(String, String, String)>>,
    }

    impl Fake {
        fn get(mut self, url: &str, status: u16, body: &str) -> Self {
            self.gets.insert(
                url.into(),
                Reply {
                    status,
                    body: body.into(),
                    ..Reply::default()
                },
            );
            self
        }

        fn mx(self, domain: &str, host: &str) -> Self {
            let json =
                format!(r#"{{"Status":0,"Answer":[{{"name":"{domain}.","type":15,"TTL":1,"data":"10 {host}."}}]}}"#);
            self.get(&format!("https://dns.google/resolve?name={domain}&type=MX"), 200, &json)
        }

        fn post(mut self, url: &str, reply: Reply) -> Self {
            self.posts.insert(url.into(), reply);
            self
        }

        fn sign_in(mut self, url: &str, user: &str, domain: &str, result: Result<&str, SignInError>) -> Self {
            self.sign_ins
                .insert((url.into(), user.into(), domain.into()), result.map(str::to_owned));
            self
        }

        fn server(mut self, host: &str, port: u16) -> Self {
            self.servers.insert((host.into(), port));
            self
        }

        fn block_if_hanging(&self) {
            if self.hang {
                loop {
                    std::thread::park();
                }
            }
        }

        fn timeout_of(&self, url: &str) -> Option<Duration> {
            self.asked
                .lock()
                .unwrap()
                .iter()
                .find(|(u, _)| u == url)
                .map(|(_, t)| *t)
        }

        fn asked(&self) -> Vec<String> {
            self.asked.lock().unwrap().iter().map(|(u, _)| u.clone()).collect()
        }
    }

    impl Net for Fake {
        fn get(&self, url: &str, _accept: &str, timeout: Duration) -> Result<Reply, String> {
            self.block_if_hanging();
            self.asked.lock().unwrap().push((url.into(), timeout));
            self.gets.get(url).cloned().ok_or_else(|| "unreachable".into())
        }

        fn post(&self, url: &str, _body: &str, timeout: Duration) -> Result<Reply, String> {
            self.block_if_hanging();
            self.asked.lock().unwrap().push((url.into(), timeout));
            self.posts.get(url).cloned().ok_or_else(|| "unreachable".into())
        }

        fn post_ntlm(&self, url: &str, _body: &str, credentials: &Credentials) -> Result<String, SignInError> {
            self.block_if_hanging();
            let key = (url.to_owned(), credentials.username.clone(), credentials.domain.clone());
            self.signed.lock().unwrap().push(key.clone());
            self.sign_ins.get(&key).cloned().unwrap_or(Err(SignInError::Refused))
        }

        fn probe(&self, host: &str, port: u16, _: Service, _: Security, timeout: Duration) -> Result<(), String> {
            self.block_if_hanging();
            self.asked.lock().unwrap().push((format!("{host}:{port}"), timeout));
            if self.servers.contains(&(host.to_owned(), port)) {
                Ok(())
            } else {
                Err("refused".into())
            }
        }
    }

    /// A deadline that never comes: the fakes answer at once, so every lookup ends on its own.
    struct Never;

    impl Deadline for Never {
        fn notify(&self, _wake: Box<dyn FnOnce() + Send>) {}
    }

    /// A deadline already past.
    struct Passed;

    impl Deadline for Passed {
        fn notify(&self, wake: Box<dyn FnOnce() + Send>) {
            wake();
        }
    }

    fn run(fake: Fake, email: &str, password: &str) -> (Result<Vec<Found>, Error>, Arc<Fake>) {
        let fake = Arc::new(fake);
        let never = Deadlines {
            lookups: Arc::new(Never),
            guess: Arc::new(Never),
        };
        let net: Arc<dyn Net> = fake.clone();
        (discover(email, password, &net, &never), fake)
    }

    fn unauthorized() -> Reply {
        Reply {
            status: 401,
            authenticate: vec!["Negotiate".into()],
            ..Reply::default()
        }
    }

    const AD1: &str = "https://autodiscover.example.com/autodiscover/autodiscover.xml";
    const AD2: &str = "https://example.com/autodiscover/autodiscover.xml";
    const AD3: &str = "http://autodiscover.example.com/autodiscover/autodiscover.xml";

    fn exchange(username: &str) -> Found {
        Found::Exchange {
            ews_url: "https://mail.example.com/EWS/Exchange.asmx".into(),
            username: username.into(),
            display_name: "Ana Souza".into(),
            source: Source::Autodiscover,
        }
    }

    #[test]
    fn autodiscover_signs_in_with_the_bare_user_name_first() {
        let fake = Fake::default()
            .post(AD1, unauthorized())
            .sign_in(AD1, "ana", "", Ok(AUTODISCOVER))
            .mx("example.com", "mx.mailhost.net");
        let (found, fake) = run(fake, "ana@example.com", "secret");
        assert_eq!(found, Ok(vec![exchange("ana")]));
        assert_eq!(fake.signed.lock().unwrap().len(), 1);
    }

    #[test]
    fn autodiscover_then_tries_the_address_and_the_domain_qualified_name() {
        let fake = Fake::default()
            .post(AD1, unauthorized())
            .sign_in(AD1, "ana@example.com", "", Ok(AUTODISCOVER));
        assert_eq!(
            run(fake, "ana@example.com", "secret").0,
            Ok(vec![exchange("ana@example.com")])
        );

        let fake = Fake::default()
            .post(AD2, unauthorized())
            .sign_in(AD2, "ana", "EXAMPLE", Ok(AUTODISCOVER));
        let (found, fake) = run(fake, "ana@example.com", "secret");
        assert_eq!(found, Ok(vec![exchange("EXAMPLE\\ana")]));
        assert_eq!(
            *fake.signed.lock().unwrap(),
            [
                (AD2.to_owned(), "ana".to_owned(), String::new()),
                (AD2.to_owned(), "ana@example.com".to_owned(), String::new()),
                (AD2.to_owned(), "ana".to_owned(), "EXAMPLE".to_owned()),
            ]
        );
    }

    #[test]
    fn a_refused_password_costs_three_sign_ins_whatever_the_number_of_servers() {
        let fake = Fake::default().post(AD1, unauthorized()).post(AD2, unauthorized());
        let (found, fake) = run(fake, "ana@example.com", "wrong");
        assert_eq!(found, Err(Error::NotFound("example.com".into())));
        assert_eq!(fake.signed.lock().unwrap().len(), 3);
    }

    #[test]
    fn a_password_autodiscover_refused_is_not_tried_again_on_ews() {
        let ews = "https://mail.example.com/EWS/Exchange.asmx";
        let fake = Fake::default().post(AD1, unauthorized()).post(ews, unauthorized());
        let (found, fake) = run(fake, "ana@example.com", "wrong");
        assert!(matches!(
            &found.unwrap()[0],
            Found::Exchange {
                source: Source::Guess,
                ..
            }
        ));
        assert_eq!(fake.signed.lock().unwrap().len(), 3);
    }

    #[test]
    fn without_a_password_nothing_is_signed_in_to() {
        let ews = "https://mail.example.com/EWS/Exchange.asmx";
        let fake = Fake::default().post(AD1, unauthorized()).post(ews, unauthorized());
        let (found, fake) = run(fake, "ana@example.com", "");
        assert!(
            matches!(&found.unwrap()[0], Found::Exchange { username, source: Source::Guess, .. } if username == "ana@example.com")
        );
        assert_eq!(*fake.signed.lock().unwrap(), []);
    }

    #[test]
    fn plain_http_autodiscover_is_only_followed_to_https() {
        let secure = "https://mail.example.com/autodiscover/autodiscover.xml";
        let redirect = Reply {
            status: 302,
            location: Some(secure.into()),
            ..Reply::default()
        };
        let fake = Fake::default()
            .post(AD3, redirect)
            .post(secure, unauthorized())
            .sign_in(secure, "ana", "", Ok(AUTODISCOVER));
        assert_eq!(run(fake, "ana@example.com", "secret").0, Ok(vec![exchange("ana")]));

        let fake = Fake::default().post(AD3, unauthorized());
        let (found, fake) = run(fake, "ana@example.com", "secret");
        assert!(found.is_err());
        assert_eq!(*fake.signed.lock().unwrap(), []);
    }

    #[test]
    fn autodiscover_follows_the_srv_record() {
        let srv = r#"{"Status":0,"Answer":[{"name":"_autodiscover._tcp.example.com.","type":33,"TTL":1,"data":"0 0 443 ad.host.net."}]}"#;
        let target = "https://ad.host.net/autodiscover/autodiscover.xml";
        let fake = Fake::default()
            .get(
                "https://dns.google/resolve?name=_autodiscover._tcp.example.com&type=SRV",
                200,
                srv,
            )
            .post(target, unauthorized())
            .sign_in(target, "ana", "", Ok(AUTODISCOVER));
        assert_eq!(run(fake, "ana@example.com", "secret").0, Ok(vec![exchange("ana")]));
    }

    #[test]
    fn autodiscover_follows_redirect_addr_two_hops_at_most() {
        let redirect = |to: &str| {
            format!(
                "<Autodiscover><Response><Account><Action>redirectAddr</Action>\
                 <RedirectAddr>{to}</RedirectAddr></Account></Response></Autodiscover>"
            )
        };
        let hop = |domain: &str| format!("https://autodiscover.{domain}/autodiscover/autodiscover.xml");
        let chain = |hops: &[&str]| {
            let mut fake = Fake::default().post(AD1, unauthorized());
            let mut url = AD1.to_owned();
            for domain in hops {
                fake = fake
                    .sign_in(&url, "ana", "", Ok(&redirect(&format!("ana@{domain}"))))
                    .post(&hop(domain), unauthorized());
                url = hop(domain);
            }
            fake.sign_in(&url, "ana", "", Ok(AUTODISCOVER))
        };
        assert_eq!(
            run(chain(&["one.net", "two.net"]), "ana@example.com", "secret").0,
            Ok(vec![exchange("ana")])
        );
        assert!(
            run(chain(&["one.net", "two.net", "three.net"]), "ana@example.com", "secret")
                .0
                .is_err()
        );
    }

    #[test]
    fn the_isp_database_answers_and_each_lookup_has_its_timeout() {
        let ispdb = "https://live.thunderbird.net/autoconfig/v1.1/outlook.com";
        let isp = "https://autoconfig.outlook.com/mail/config-v1.1.xml?emailaddress=someone%40outlook.com";
        let fake = Fake::default().get(ispdb, 200, ISPDB_OUTLOOK).get(isp, 404, "");
        let (found, fake) = run(fake, "someone@outlook.com", "");
        let found = found.unwrap();
        assert!(
            matches!(&found[0], Found::Imap { incoming, source: Source::Ispdb, .. } if incoming.host == "outlook.office365.com")
        );
        assert_eq!(fake.timeout_of(ispdb), Some(Duration::from_secs(10)));
        assert_eq!(fake.timeout_of(isp), Some(Duration::from_secs(5)));
        assert_eq!(
            fake.timeout_of("https://dns.google/resolve?name=outlook.com&type=MX"),
            Some(Duration::from_secs(5))
        );
        assert_eq!(
            fake.timeout_of("https://autodiscover.outlook.com/autodiscover/autodiscover.xml"),
            Some(Duration::from_secs(5))
        );
    }

    #[test]
    fn the_isps_own_file_goes_before_the_database() {
        let isp = "https://example.com/.well-known/autoconfig/mail/config-v1.1.xml?emailaddress=ana%40example.com";
        let fake = Fake::default().get(isp, 200, ISPDB_OUTLOOK).get(
            "https://live.thunderbird.net/autoconfig/v1.1/example.com",
            200,
            ISPDB_OUTLOOK,
        );
        let found = run(fake, "ana@example.com", "").0.unwrap();
        assert!(matches!(
            &found[0],
            Found::Imap {
                source: Source::Isp,
                ..
            }
        ));
        assert_eq!(found.len(), 1, "the same servers are offered once");
    }

    #[test]
    fn the_mx_domain_is_looked_up_one_label_deeper_first() {
        let fake = Fake::default().mx("example.com", "mx1.eu.mailhost.net").get(
            "https://live.thunderbird.net/autoconfig/v1.1/mailhost.net",
            200,
            ISPDB_OUTLOOK,
        );
        let (found, fake) = run(fake, "ana@example.com", "");
        assert!(matches!(&found.unwrap()[0], Found::Imap { source: Source::Mx, .. }));
        let asked = fake.asked();
        assert!(asked.contains(&"https://live.thunderbird.net/autoconfig/v1.1/eu.mailhost.net".to_owned()));
        assert!(asked.contains(
            &"https://autoconfig.eu.mailhost.net/mail/config-v1.1.xml?emailaddress=ana%40example.com".to_owned()
        ));
    }

    #[test]
    fn the_mx_falls_back_to_cloudflare() {
        let json = r#"{"Status":0,"Answer":[{"name":"example.com","type":15,"TTL":1,"data":"1 aspmx.l.google.com."}]}"#;
        let fake = Fake::default().get(
            "https://cloudflare-dns.com/dns-query?name=example.com&type=MX",
            200,
            json,
        );
        assert_eq!(run(fake, "ana@example.com", "").0, Ok(vec![Found::Google]));
    }

    #[test]
    fn google_workspace_is_known_by_its_mx() {
        let gmail = ISPDB_OUTLOOK.replace("outlook.office365.com", "imap.gmail.com");
        let fake = Fake::default().mx("example.com", "aspmx.l.google.com").get(
            "https://live.thunderbird.net/autoconfig/v1.1/google.com",
            200,
            &gmail,
        );
        assert_eq!(run(fake, "ana@example.com", "").0, Ok(vec![Found::Google]));
    }

    #[test]
    fn gmail_is_google_without_asking_anyone() {
        let (found, fake) = run(Fake::default(), "someone@gmail.com", "");
        assert_eq!(found, Ok(vec![Found::Google]));
        assert_eq!(fake.asked(), [] as [String; 0]);
        assert_eq!(
            run(Fake::default(), "someone@googlemail.com", "").0,
            Ok(vec![Found::Google])
        );
    }

    #[test]
    fn the_guess_probes_the_usual_hosts_tls_first() {
        let fake = Fake::default()
            .server("imap.example.com", 143)
            .server("mail.example.com", 993)
            .server("smtp.example.com", 587)
            .server("example.com", 465);
        let (found, fake) = run(fake, "ana@example.com", "secret");
        let endpoint = |host: &str, port, security| Endpoint {
            host: host.into(),
            port,
            security,
            username: "ana@example.com".into(),
            oauth: false,
        };
        assert_eq!(
            found,
            Ok(vec![Found::Imap {
                incoming: endpoint("imap.example.com", 143, Security::StartTls),
                outgoing: endpoint("smtp.example.com", 587, Security::StartTls),
                source: Source::Guess,
            }])
        );
        // Probes past the winner are left behind unfinished, so only those that must fail before it are checked:
        // each host's TLS port, then its STARTTLS port.
        assert_eq!(fake.timeout_of("imap.example.com:993"), Some(Duration::from_secs(5)));
        assert_eq!(fake.timeout_of("smtp.example.com:465"), Some(Duration::from_secs(5)));
    }

    #[test]
    fn the_guess_finds_exchange_web_services() {
        let ews = "https://mail.example.com/EWS/Exchange.asmx";
        let challenge = Reply {
            status: 401,
            authenticate: vec!["Negotiate".into(), "NTLM".into()],
            ..Reply::default()
        };
        let fake = Fake::default()
            .post(ews, challenge.clone())
            .sign_in(ews, "ana", "", Ok("<Envelope/>"))
            .server("imap.example.com", 993)
            .server("smtp.example.com", 465);
        let found = run(fake, "ana@example.com", "secret").0.unwrap();
        assert_eq!(
            found[0],
            Found::Exchange {
                ews_url: ews.into(),
                username: "ana".into(),
                display_name: String::new(),
                source: Source::Guess
            }
        );
        assert!(matches!(
            found[1],
            Found::Imap {
                source: Source::Guess,
                ..
            }
        ));

        // A refused password still marks the server; the address is the likeliest user name.
        let fake = Fake::default().post("https://example.com/EWS/Exchange.asmx", challenge);
        let found = run(fake, "ana@example.com", "wrong").0.unwrap();
        assert!(matches!(&found[0], Found::Exchange { username, .. } if username == "ana@example.com"));
    }

    #[test]
    fn a_pop_only_provider_is_an_error() {
        let pop = ISPDB_OUTLOOK.replace(r#"type="imap""#, r#"type="pop3""#);
        let fake = Fake::default().get("https://live.thunderbird.net/autoconfig/v1.1/example.com", 200, &pop);
        assert_eq!(
            run(fake, "ana@example.com", "").0,
            Err(Error::PopOnly("outlook.office365.com".into()))
        );
    }

    #[test]
    fn a_bad_address_is_refused_before_any_lookup() {
        let (found, fake) = run(Fake::default(), "not an address", "");
        assert_eq!(found, Err(Error::InvalidAddress("not an address".into())));
        assert_eq!(fake.asked(), [] as [String; 0]);
    }

    #[test]
    fn lookups_still_running_at_the_deadline_are_left_behind() {
        let fake = Arc::new(Fake {
            hang: true,
            ..Fake::default()
        });
        let passed = Deadlines {
            lookups: Arc::new(Passed),
            guess: Arc::new(Passed),
        };
        assert_eq!(
            discover("ana@example.com", "", &(fake as Arc<dyn Net>), &passed),
            Err(Error::NotFound("example.com".into()))
        );
    }

    #[test]
    fn settles_on_the_first_success_once_everything_before_it_failed() {
        use Slot::{Done, Failed, Pending};
        assert_eq!(settle(&[Pending, Done]), Settle::Waiting);
        assert_eq!(settle(&[Failed, Done, Pending]), Settle::Winner(1));
        assert_eq!(settle(&[Done, Pending]), Settle::Winner(0));
        assert_eq!(settle(&[Failed, Failed]), Settle::AllFailed);
        assert_eq!(settle(&[Failed, Pending]), Settle::Waiting);
        assert_eq!(settle(&[]), Settle::AllFailed);
    }

    fn imap(host: &str, oauth: bool) -> Config {
        let endpoint = |host: &str, port| Endpoint {
            host: host.into(),
            port,
            security: Security::Tls,
            username: "a@b.com".into(),
            oauth,
        };
        Config {
            incoming: vec![Server {
                protocol: Protocol::Imap,
                endpoint: endpoint(host, 993),
            }],
            outgoing: vec![Server {
                protocol: Protocol::Smtp,
                endpoint: endpoint("smtp.b.com", 465),
            }],
        }
    }

    #[test]
    fn ranks_exchange_then_google_then_imap_by_source_then_the_guess() {
        let findings = Findings {
            exchange: Some(exchange("ana")),
            refused: false,
            google: true,
            configs: vec![
                (Source::Isp, imap("imap.b.com", false)),
                (Source::Ispdb, imap("imap.b.com", false)),
                (Source::Mx, imap("imap.gmail.com", true)),
                (Source::Mx, imap("imap.c.com", false)),
            ],
            guessed: vec![exchange("guess")],
        };
        let ranked = rank("b.com", &findings).unwrap();
        assert_eq!(ranked.len(), 5);
        assert_eq!(ranked[0], exchange("ana"));
        assert_eq!(ranked[1], Found::Google);
        assert!(
            matches!(&ranked[2], Found::Imap { incoming, source: Source::Isp, .. } if incoming.host == "imap.b.com")
        );
        assert!(
            matches!(&ranked[3], Found::Imap { incoming, source: Source::Mx, .. } if incoming.host == "imap.c.com")
        );
        assert_eq!(ranked[4], exchange("guess"));
    }

    #[test]
    fn nothing_ranked_is_not_found() {
        assert_eq!(
            rank("b.com", &Findings::default()),
            Err(Error::NotFound("b.com".into()))
        );
    }
}
