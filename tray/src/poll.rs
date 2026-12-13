//! The inbox watch: a worker thread that looks at the inbox every minute, and at once on request, never on the tray's
//! thread. Each look reads the newest [`NEWEST`] messages through `pmail-ews`'s library.

use crate::cycle::Cycle;
use crate::inbox::{Message, NEWEST};
use crate::notify::Notifier;
use crate::status::Status;
use pmail_ews::transport::Session;
use pmail_ews::{config, soap};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

/// Time between looks.
pub const INTERVAL: Duration = Duration::from_secs(60);

/// Looks at the inbox until `check` closes: at once, after each [`INTERVAL`] and whenever `check` receives. Each new
/// status goes to `on_status`, each notification to `notifier`.
pub fn run(check: &Receiver<()>, on_status: impl Fn(Status), notifier: Option<&Notifier>) {
    let mut cycle = Cycle::default();
    let mut session = None;
    loop {
        let look = look(&mut session);
        if let Err(error) = &look
            && !matches!(error, pmail_ews::Error::Unconfigured(_))
        {
            eprintln!("pmail-tray: the inbox look failed ({}): {error}", error.kind());
        }
        let outcome = cycle.step(look);
        if let Some(status) = outcome.status {
            on_status(status);
        }
        for notice in &outcome.notices {
            match notifier {
                Some(notifier) => {
                    if let Err(e) = notifier.send(notice) {
                        eprintln!("pmail-tray: notification not sent: {e}");
                    }
                }
                None => eprintln!("pmail-tray: no notification server for: {}", notice.title),
            }
        }
        match check.recv_timeout(INTERVAL) {
            // Clicks queued meanwhile make one look.
            Ok(()) => while check.try_recv().is_ok() {},
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// One look. The account is read once and its session kept; a refused password reads the account again next time.
/// Without an account file nothing reaches the server.
fn look(session: &mut Option<Session>) -> Result<Vec<Message>, pmail_ews::Error> {
    let current = match session {
        Some(current) => current,
        None => session.insert(Session::new(config::load()?)),
    };
    let found = newest(current);
    if matches!(found, Err(pmail_ews::Error::Auth)) {
        *session = None;
    }
    found
}

fn newest(session: &Session) -> Result<Vec<Message>, pmail_ews::Error> {
    let page = soap::parse_find(&session.post(&soap::find(&soap::Place::Known("inbox"), NEWEST))?)?;
    if page.ids.is_empty() {
        return Ok(Vec::new());
    }
    let items = soap::parse_items(&session.post(&soap::get_items(&page.ids))?)?;
    Ok(items.into_iter().map(Message::from).collect())
}
