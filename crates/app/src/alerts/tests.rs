use std::sync::Mutex;

use pmail_core::Terms;
use pmail_core::sync::{Batch, Change, Header, RemoteFolder, Role};
use pmail_store::{NewAccount, NewAlert, Server};

use super::*;

/// The server of every account: what it says of any message, or why it does not answer.
struct Servers(Mutex<Result<Origin, Failure>>);

impl Origins for Servers {
    fn origin(&self, _: &MessageRow) -> Result<Origin, Failure> {
        self.0.lock().unwrap().clone()
    }
}

/// A program that is told of messages, or fails.
#[derive(Default)]
struct Told {
    lines: Mutex<Vec<Notice>>,
    broken: Mutex<bool>,
}

impl Deliver for Told {
    fn deliver(&self, _: &Target, notice: &Notice) -> Result<(), Untold> {
        if *self.broken.lock().unwrap() {
            return Err(Untold::Refused("sessão\nfora".into()));
        }
        self.lines.lock().unwrap().push(notice.clone());
        Ok(())
    }
}

impl Told {
    fn count(&self) -> usize {
        self.lines.lock().unwrap().len()
    }
}

struct World {
    alerts: Alerts,
    servers: Arc<Servers>,
    account: i64,
    folder: i64,
    told: Told,
    watch: Watch,
}

/// Long after any test runs, as the account is added at the real time.
const NOW: i64 = 32_000_000_000;

fn world() -> World {
    let store = Arc::new(Store::in_memory().unwrap());
    let account = store
        .add_account(&NewAccount {
            name: "Trabalho".into(),
            full_name: "Ana".into(),
            email: "ana@example.com".into(),
            server: Server::Exchange {
                url: "https://mail.example.com/EWS/Exchange.asmx".into(),
                username: "ana".into(),
            },
        })
        .unwrap();
    let inbox = RemoteFolder {
        id: "in".into(),
        parent: None,
        name: "Entrada".into(),
        role: Some(Role::Inbox),
        unread: 0,
        total: 0,
    };
    store.replace_folders(account, &[inbox]).unwrap();
    let folder = store.folder_by_role(account, Role::Inbox).unwrap().unwrap().id;
    let servers = Arc::new(Servers(Mutex::new(Ok(Origin {
        from: "bia@example.com".into(),
        to: "time@example.com".into(),
        ..Origin::default()
    }))));
    let world = World {
        alerts: Alerts::new(store, servers.clone()),
        servers,
        account,
        folder,
        told: Told::default(),
        watch: Watch::default(),
    };
    world.arrive(&[]);
    world
}

impl World {
    fn alert(&self, when: Terms, once: bool) -> i64 {
        self.alerts
            .store()
            .add_alert(&NewAlert {
                account_id: Some(self.account),
                name: "Pedidos".into(),
                conditions: Conditions {
                    when,
                    ..Conditions::default()
                },
                target: Target::Hangar { session: "loja".into() },
                once,
                created: NOW,
            })
            .unwrap()
    }

    /// A sync brings messages: each one's id, sender's address and time.
    fn arrive(&self, messages: &[(&str, &str, i64)]) {
        let changes = messages
            .iter()
            .map(|&(id, from, received)| {
                Change::Upsert(Header {
                    id: id.into(),
                    message_id: format!("{id}@example.com"),
                    from_name: "Bia".into(),
                    from_address: from.into(),
                    subject: "Pedido novo".into(),
                    received,
                    ..Header::default()
                })
            })
            .collect();
        let batch = Batch {
            changes,
            state: "s".into(),
            more: false,
        };
        self.alerts.store().apply(self.folder, &batch).unwrap();
    }

    fn pass(&mut self, now: i64) -> Option<i64> {
        self.watch.pass(&self.alerts, &self.told, &|| now)
    }
}

fn subject(word: &str) -> Terms {
    Terms {
        subject: vec![word.into()],
        ..Terms::default()
    }
}

#[test]
fn a_message_the_alert_is_for_is_told_once() {
    let mut world = world();
    let alert = world.alert(subject("pedido"), false);
    world.arrive(&[("a", "bia@example.com", NOW + 5)]);

    assert_eq!(world.pass(NOW + 10), None);
    world.pass(NOW + 20);

    let told = world.told.lines.lock().unwrap();
    assert_eq!(told.len(), 1);
    assert_eq!((told[0].alert, told[0].account.as_str()), (alert, "Trabalho"));
}

#[test]
fn a_message_no_alert_is_for_tells_nobody() {
    let mut world = world();
    world.alert(subject("fatura"), false);
    world.arrive(&[("a", "bia@example.com", NOW + 5)]);

    assert_eq!(world.pass(NOW + 10), None);
    assert_eq!(world.told.count(), 0);
}

#[test]
fn a_message_from_before_the_alert_moved_to_a_folder_is_not_told() {
    let mut world = world();
    world.alert(subject("pedido"), false);
    world.arrive(&[("a", "bia@example.com", NOW - 86_400)]);

    world.pass(NOW + 10);

    assert_eq!(world.told.count(), 0);
}

#[test]
fn a_one_time_alert_tells_of_one_message() {
    let mut world = world();
    world.alert(subject("pedido"), true);
    world.arrive(&[("a", "bia@example.com", NOW + 5), ("b", "bia@example.com", NOW + 6)]);

    world.pass(NOW + 10);
    world.pass(NOW + 20);

    assert_eq!(world.told.count(), 1);
}

#[test]
fn what_the_sync_leaves_out_is_asked_of_the_server() {
    let mut world = world();
    let terms = Terms {
        from: vec!["bia@example.com".into()],
        to: vec!["time@example.com".into()],
        ..Terms::default()
    };
    world.alert(terms, false);
    world.arrive(&[("a", "", NOW + 5)]);

    world.pass(NOW + 10);

    assert_eq!(world.told.lines.lock().unwrap()[0].from_address, "bia@example.com");
}

#[test]
fn a_server_that_does_not_answer_is_asked_again_and_the_message_still_told() {
    let mut world = world();
    world.alert(
        Terms {
            to: vec!["time@example.com".into()],
            ..Terms::default()
        },
        false,
    );
    world.arrive(&[("a", "", NOW + 5)]);
    let answer = std::mem::replace(&mut *world.servers.0.lock().unwrap(), Err("sem rede".into()));

    let again = world.pass(NOW + 10).unwrap();
    assert_eq!(world.told.count(), 0);
    *world.servers.0.lock().unwrap() = answer;
    world.pass(again);

    assert_eq!(world.told.count(), 1);
}

#[test]
fn a_message_that_could_not_be_checked_shows_in_the_alert() {
    let mut world = world();
    world.alert(
        Terms {
            to: vec!["time@example.com".into()],
            ..Terms::default()
        },
        false,
    );
    world.arrive(&[("a", "", NOW + 5)]);
    *world.servers.0.lock().unwrap() = Err("sem rede".into());

    let mut next = Some(NOW + 10);
    while let Some(now) = next {
        next = world.pass(now);
    }

    assert_eq!(world.told.count(), 0);
    assert!(world.alerts.store().alerts().unwrap()[0].error.contains("sem rede"));
}

#[test]
fn a_known_match_is_told_though_the_server_never_describes_it() {
    let mut world = world();
    world.alert(subject("pedido"), false);
    world.arrive(&[("a", "bia@example.com", NOW + 5)]);
    *world.servers.0.lock().unwrap() = Err("sem rede".into());

    let mut next = Some(NOW + 10);
    while let Some(now) = next {
        next = world.pass(now);
    }

    let told = world.told.lines.lock().unwrap();
    assert_eq!((told.len(), &told[0].authentication), (1, &Authentication::default()));
}

#[test]
fn a_delivery_that_fails_is_tried_for_a_while_then_given_up_in_sight() {
    let mut world = world();
    let alert = world.alert(subject("pedido"), false);
    world.arrive(&[("a", "bia@example.com", NOW + 5)]);
    *world.told.broken.lock().unwrap() = true;

    let mut next = world.pass(NOW + 10);
    assert!(next.is_some());
    let mut last = NOW;
    while let Some(now) = next {
        last = now;
        next = world.pass(now);
    }

    let record = world.alerts.store().alert_record(alert).unwrap();
    assert_eq!((record.failed, record.waiting), (1, 0));
    assert_eq!(record.error, "sessão fora");
    assert!(last - NOW < 2 * 3600);
}

#[test]
fn a_program_that_comes_back_is_told_what_it_missed() {
    let mut world = world();
    world.alert(subject("pedido"), false);
    world.arrive(&[("a", "bia@example.com", NOW + 5)]);
    *world.told.broken.lock().unwrap() = true;
    let again = world.pass(NOW + 10).unwrap();
    *world.told.broken.lock().unwrap() = false;

    assert_eq!(world.pass(again), None);
    assert_eq!(world.told.count(), 1);
}

#[test]
fn the_accounts_own_mail_is_news_only_in_the_inbox() {
    let mut world = world();
    world.alert(subject("pedido"), false);
    *world.servers.0.lock().unwrap() = Ok(Origin {
        from: "Ana@example.com".into(),
        ..Origin::default()
    });
    world.arrive(&[("to-self", "", NOW + 5)]);
    world.pass(NOW + 10);
    assert_eq!(world.told.count(), 1);

    let filed = RemoteFolder {
        id: "filed".into(),
        parent: None,
        name: "Clientes".into(),
        role: None,
        unread: 0,
        total: 0,
    };
    let store = world.alerts.store();
    store.replace_folders(world.account, &[filed]).unwrap();
    world.folder = store.folders(Some(world.account)).unwrap()[0].id;
    world.arrive(&[]);
    world.arrive(&[("reply", "", NOW + 20)]);
    world.pass(NOW + 30);

    assert_eq!(world.told.count(), 1);
}

mod commands {
    use super::*;
    use crate::cli::alerts::{changes, run};

    fn say(world: &World, args: &[&str]) -> crate::cli::Reply {
        let args: Vec<String> = args.iter().map(|&w| w.to_owned()).collect();
        run(&args, &world.alerts, NOW)
    }

    /// A program that is there on every system the tests run on: this one.
    fn program() -> String {
        std::env::current_exe().unwrap().to_string_lossy().into_owned()
    }

    #[test]
    fn an_alert_is_created_with_its_program_listed_and_removed() {
        let world = world();
        let program = program();

        let made = say(
            &world,
            &[
                "aviso",
                "criar",
                "--conta",
                "trabalho",
                "--de",
                "@example.com",
                "--exceto-assunto",
                "Re:",
                "--uma-vez",
                "--comando",
                &program,
                "--de",
                "x y",
            ],
        );

        assert!(made.ok, "{}", made.text);
        let kept = world.alerts.store().alerts().unwrap().remove(0);
        assert_eq!(kept.alert.conditions.when.from, ["@example.com"]);
        assert_eq!(kept.alert.conditions.unless.subject, ["Re:"]);
        assert_eq!((kept.alert.account_id, kept.alert.once), (Some(world.account), true));
        let argv = vec![program, "--de".into(), "x y".into()];
        assert_eq!(kept.alert.target, Target::Command { argv });
        let id = kept.id.to_string();
        assert!(
            say(&world, &["avisos"])
                .text
                .lines()
                .any(|l| l.starts_with(&format!("{id}\t")))
        );
        assert!(say(&world, &["aviso", "apagar", &id]).ok);
        assert_eq!(world.alerts.store().alerts().unwrap(), []);
    }

    #[test]
    fn an_alert_that_would_do_other_than_asked_is_refused() {
        let world = world();
        let program = program();
        let refused: [&[&str]; 9] = [
            &["aviso", "criar", "--comando", &program],
            &["aviso", "criar", "--de", "a@x.com"],
            &["aviso", "criar", "--de", "a@x.com", "--comando"],
            &["aviso", "criar", "--de", "a@x.com", "--comando", "/no/such/program"],
            &[
                "aviso",
                "criar",
                "--de",
                "a@x.com",
                "--hangar",
                "loja",
                "--comando",
                &program,
            ],
            &["aviso", "criar", "--de", "a@x.com", "--hangar", "-x"],
            &["aviso", "criar", "--remetente", "a@x.com", "--comando", &program],
            &[
                "aviso",
                "criar",
                "--conta",
                "outra",
                "--de",
                "a@x.com",
                "--comando",
                &program,
            ],
            &["aviso", "apagar", "9"],
        ];
        for args in refused {
            assert!(!say(&world, args).ok, "{args:?}");
        }
        assert_eq!(world.alerts.store().alerts().unwrap(), []);
    }

    #[test]
    fn trying_an_alert_shows_what_it_would_take_and_tells_nobody() {
        let mut world = world();
        let alert = world.alert(subject("pedido"), false).to_string();
        world.arrive(&[("a", "", 1_000)]);
        let id = world.alerts.store().received(None, 1).unwrap()[0].id;
        let shown = |reply: &crate::cli::Reply| reply.text.lines().any(|l| l.starts_with(&format!("{id}\t")));

        assert!(shown(&say(&world, &["aviso", "testar", &alert])));
        assert!(shown(&say(&world, &["aviso", "testar", "--para", "time@example.com"])));
        assert!(!shown(&say(
            &world,
            &["aviso", "testar", "--para", "outro@example.com"]
        )));
        world.pass(NOW + 10);
        assert_eq!(world.told.count(), 0);
    }

    #[test]
    fn trying_an_alert_leaves_out_the_accounts_own_mail_as_the_service_does() {
        let mut world = world();
        let folder = |id: &str, role| RemoteFolder {
            id: id.into(),
            parent: None,
            name: id.into(),
            role,
            unread: 0,
            total: 0,
        };
        let store = world.alerts.store();
        store.replace_folders(world.account, &[folder("filed", None)]).unwrap();
        world.folder = store.folders(Some(world.account)).unwrap()[0].id;
        world.arrive(&[("reply", "ana@example.com", 1_000)]);

        assert_eq!(
            say(&world, &["aviso", "testar", "--assunto", "pedido"])
                .text
                .lines()
                .count(),
            1
        );
    }

    #[test]
    fn a_failed_delivery_shows_in_the_list() {
        let mut world = world();
        world.alert(subject("pedido"), false);
        world.arrive(&[("a", "bia@example.com", NOW + 5)]);
        *world.told.broken.lock().unwrap() = true;
        world.pass(NOW + 10);

        assert!(say(&world, &["avisos"]).text.contains("sessão fora"));
    }

    #[test]
    fn making_an_alert_is_a_change_and_listing_is_not() {
        let asks = |words: &[&str]| changes(&words.iter().map(|&w| w.to_owned()).collect::<Vec<_>>());

        assert!(asks(&["aviso", "criar"]) && asks(&["aviso", "--conta", "x", "criar"]));
        assert!(!asks(&["avisos"]) && !asks(&["filtro", "criar"]));
    }
}
