//! The calls that cross from the window to the service, over the loopback: what each side means is what the other
//! reads, and what the window goes on with when nobody answers.

mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

use common::{FakeAccounts, PASSWORD, google_url, today};
use pmail_app::accounts::Profile;
use pmail_app::organization::SampleOrganizations;
use pmail_app::prefs::Prefs;
use pmail_app::source::{AccountServer, Accounts, Act, Mailbox, NewAccount, Place, Sample};
use pmail_app::wire::{Carrier, Down, Loopback, Remote, Served};

fn served(accounts: Arc<FakeAccounts>) -> Served {
    let store = pmail_store::Store::in_memory().expect("an in-memory store");
    Served::new(
        Arc::new(Sample::new(today())),
        accounts,
        Arc::new(Profile::over(Arc::new(store))),
        Arc::new(SampleOrganizations::new()),
    )
}

/// The window's side over fake accounts.
fn remote() -> (Remote, Arc<FakeAccounts>) {
    let accounts = Arc::new(FakeAccounts::default());
    (Remote::new(Arc::new(Loopback(served(accounts.clone())))), accounts)
}

fn ana() -> NewAccount {
    NewAccount {
        name: "Trabalho".into(),
        full_name: "Ana Lima".into(),
        email: "ana@exemplo.com.br".into(),
        server: AccountServer::Exchange {
            url: "https://mail.exemplo.com.br/EWS/Exchange.asmx".into(),
            username: "ana".into(),
        },
    }
}

#[test]
fn an_account_crosses_whole_and_so_does_a_refusal() {
    let (remote, accounts) = remote();

    let refused = remote.add(&ana(), "errada");
    let id = remote.add(&ana(), PASSWORD).expect("the password is right");
    let mut account = Accounts::list(&remote).remove(0);
    account.signature = "Ana\nLima".into();
    remote.update(&account, None).expect("kept");

    assert_eq!(refused, Err("o servidor recusou o usuário ou a senha".to_owned()));
    assert_eq!((account.id, account.server.clone()), (id, ana().server));
    assert_eq!(*accounts.accounts.lock().expect("the lock"), [account]);
}

#[test]
fn the_settings_cross_whole() {
    let (remote, accounts) = remote();
    let mut prefs = Prefs {
        read_seconds: 9,
        ..Prefs::default()
    };
    prefs.agents.send = true;

    remote.save_prefs(&prefs).expect("kept");

    assert_eq!(remote.prefs(), prefs);
    assert_eq!(accounts.prefs(), prefs);
}

#[test]
fn a_google_sign_in_is_waited_for_and_cancelled_in_the_service() {
    let (remote, _) = remote();

    let sign_in = remote
        .google_begin("Pessoal", "Ana Lima", "ana@gmail.com", None)
        .expect("begun");
    let url = sign_in.url;
    (sign_in.cancel)();
    // Polled once, with no executor: the call blocks until the service's own wait ends.
    let mut done = sign_in.done;
    let ended = done.as_mut().poll(&mut Context::from_waker(Waker::noop()));

    assert_eq!(url, google_url("ana@gmail.com"));
    assert_eq!(ended, Poll::Ready(Err("o login com o Google foi cancelado".to_owned())));
}

#[test]
fn an_attachment_crosses_byte_by_byte() {
    let (remote, _) = remote();

    let file = remote.attachment("1#0").expect("the sample has every file");

    assert_eq!(file, "Anexo de exemplo: 1#0".as_bytes());
}

#[test]
fn a_method_the_service_does_not_know_is_refused_in_words() {
    let service = served(Arc::new(FakeAccounts::default()));

    let reply = service.answer(r#"{"method":"mailbox.novidade","args":[]}"#);

    assert!(reply.starts_with('!') && reply.contains("mailbox.novidade"), "{reply}");
}

/// The loopback, until the service goes away.
struct Going {
    service: Loopback,
    away: AtomicBool,
    /// Whether each call made while it was away would have waited for it.
    patient: Mutex<Vec<bool>>,
}

impl Carrier for Going {
    fn carry(&self, call: &str, patient: bool) -> Result<String, Down> {
        if self.away.load(Ordering::Acquire) {
            self.patient.lock().expect("the lock").push(patient);
            return Err(Down::Away);
        }
        self.service.carry(call, patient)
    }
}

#[test]
fn with_the_service_away_the_window_keeps_what_it_knew_without_waiting() {
    let accounts = Arc::new(FakeAccounts::default());
    accounts.keep(&ana());
    let going = Arc::new(Going {
        service: Loopback(served(accounts)),
        away: AtomicBool::new(false),
        patient: Mutex::default(),
    });
    let remote = Remote::new(going.clone());
    let known = (Accounts::list(&remote), remote.identities());

    going.away.store(true, Ordering::Release);
    let kept = (Accounts::list(&remote), remote.identities());
    let listed = Mailbox::list(&remote, &Place::Inbox, 10);
    let moved = remote.act(&Act::Trash, &["1".into()]);

    assert_eq!(kept, known);
    assert_eq!(
        (listed, moved),
        (Err(Down::Away.to_string()), Err(Down::Away.to_string()))
    );
    assert_eq!(*going.patient.lock().expect("the lock"), [false, false, true, true]);
}
