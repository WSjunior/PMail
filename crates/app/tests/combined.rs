//! Two accounts in one window: their mail merged by arrival, and every id, folder and event taken back to the account
//! it came from.

use std::sync::{Arc, Mutex};

use chrono::{NaiveDate, NaiveDateTime};
use pmail_app::combined::Combined;
use pmail_app::source::{Act, Draft, Event, Failure, Folder, Listing, Mailbox, NewEvent, Place, Respond};
use pmail_core::Message;

/// An account that answers from what it was given and writes down what it was asked.
#[derive(Default)]
struct Fake {
    name: String,
    /// Each message's id and arrival.
    inbox: Vec<(String, i64)>,
    folders: Vec<Folder>,
    events: Vec<Event>,
    fails: bool,
    asked: Mutex<Vec<String>>,
}

impl Fake {
    fn new(name: &str, inbox: &[(&str, i64)]) -> Arc<Self> {
        Arc::new(Self {
            name: name.into(),
            inbox: inbox.iter().map(|(id, at)| ((*id).to_owned(), *at)).collect(),
            ..Self::default()
        })
    }

    fn note(&self, what: String) {
        self.asked.lock().expect("the lock").push(what);
    }

    fn up(&self) -> Result<(), Failure> {
        if self.fails {
            return Err(format!("{} fora do ar", self.name));
        }
        Ok(())
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().expect("the lock").clone()
    }
}

impl Mailbox for Fake {
    fn accounts(&self) -> Vec<String> {
        vec![self.name.clone()]
    }

    fn live(&self) -> bool {
        true
    }

    fn folders(&self) -> Result<Vec<Folder>, Failure> {
        self.up()?;
        Ok(self.folders.clone())
    }

    fn list(&self, place: &Place, _limit: u32) -> Result<Listing, Failure> {
        self.up()?;
        self.note(format!("list {place:?}"));
        let messages = self
            .inbox
            .iter()
            .map(|(id, at)| Message {
                id: id.clone(),
                received: *at,
                account: self.name.clone(),
                ..Message::default()
            })
            .collect();
        Ok(Listing { messages, more: false })
    }

    fn body(&self, id: &str) -> Result<String, Failure> {
        self.note(format!("body {id}"));
        Ok(format!("{} {id}", self.name))
    }

    fn attachment(&self, id: &str) -> Result<Vec<u8>, Failure> {
        self.note(format!("attachment {id}"));
        Ok(Vec::new())
    }

    fn act(&self, act: &Act, ids: &[String]) -> Result<Vec<String>, Failure> {
        self.up()?;
        self.note(format!("act {act:?} {ids:?}"));
        Ok(ids.iter().map(|id| format!("{id}'")).collect())
    }

    fn send(&self, draft: &Draft) -> Result<(), Failure> {
        self.note(format!("send {:?}", draft.answers));
        Ok(())
    }

    fn events(&self, _from: NaiveDateTime, _to: NaiveDateTime) -> Result<Vec<Event>, Failure> {
        self.up()?;
        Ok(self.events.clone())
    }

    fn create_event(&self, event: &NewEvent) -> Result<String, Failure> {
        self.note(format!("create {}", event.title));
        Ok("novo".into())
    }

    fn delete_event(&self, id: &str) -> Result<(), Failure> {
        self.note(format!("delete {id}"));
        Ok(())
    }

    fn folder_new(&self, parent: Option<&str>, name: &str) -> Result<String, Failure> {
        self.note(format!("folder_new {parent:?} {name}"));
        Ok("nova".into())
    }

    fn folder_rename(&self, id: &str, name: &str) -> Result<(), Failure> {
        self.note(format!("folder_rename {id} {name}"));
        Ok(())
    }

    fn folder_delete(&self, id: &str) -> Result<(), Failure> {
        self.note(format!("folder_delete {id}"));
        Ok(())
    }
}

fn two() -> (Arc<Fake>, Arc<Fake>, Combined) {
    let work = Fake::new("eu@empresa.com", &[("w1", 300), ("w2", 100)]);
    let home = Fake::new("ana@gmail.com", &[("g1", 200)]);
    let both = Combined::new(vec![work.clone(), home.clone()]);
    (work, home, both)
}

fn ids(listing: &Listing) -> Vec<&str> {
    listing.messages.iter().map(|m| m.id.as_str()).collect()
}

#[test]
fn the_inbox_merges_both_accounts_newest_first() {
    let (_, _, both) = two();

    assert_eq!(
        ids(&both.list(&Place::Inbox, 50).expect("listed")),
        ["0:w1", "1:g1", "0:w2"]
    );
}

#[test]
fn the_sidebar_lists_both_accounts() {
    let (_, _, both) = two();

    assert_eq!(both.accounts(), ["eu@empresa.com", "ana@gmail.com"]);
}

#[test]
fn an_accounts_own_inbox_asks_only_that_account() {
    let (work, home, both) = two();

    let listed = both.list(&Place::Account("ana@gmail.com".into()), 50).expect("listed");

    assert_eq!(
        (ids(&listed), work.asked().len(), home.asked().len()),
        (vec!["1:g1"], 0, 1)
    );
}

#[test]
fn an_account_that_fails_leaves_the_other_listed() {
    let work = Arc::new(Fake {
        name: "eu@empresa.com".into(),
        fails: true,
        ..Fake::default()
    });
    let home = Fake::new("ana@gmail.com", &[("g1", 200)]);
    let both = Combined::new(vec![work, home]);

    assert_eq!(ids(&both.list(&Place::Inbox, 50).expect("listed")), ["1:g1"]);
}

#[test]
fn every_account_failing_says_why() {
    let down = |name: &str| {
        Arc::new(Fake {
            name: name.into(),
            fails: true,
            ..Fake::default()
        })
    };
    let both = Combined::new(vec![down("a"), down("b")]);

    assert_eq!(both.list(&Place::Inbox, 50), Err("a fora do ar".to_owned()));
}

#[test]
fn a_body_is_read_from_the_account_it_came_from() {
    let (_, _, both) = two();

    assert_eq!(both.body("1:g1").as_deref(), Ok("ana@gmail.com g1"));
}

#[test]
fn an_attachment_id_keeps_its_account() {
    let (_, home, both) = two();

    both.attachment("1:g1|fatura.pdf").expect("read");

    assert_eq!(home.asked(), ["attachment g1|fatura.pdf"]);
}

#[test]
fn acting_on_both_accounts_reaches_each_with_its_own_ids() {
    let (work, home, both) = two();

    let after = both
        .act(&Act::Read, &["0:w1".into(), "1:g1".into(), "0:w2".into()])
        .expect("done");

    assert_eq!(
        (after, work.asked(), home.asked()),
        (
            vec!["0:w1'".to_owned(), "1:g1'".to_owned(), "0:w2'".to_owned()],
            vec!["act Read [\"w1\", \"w2\"]".to_owned()],
            vec!["act Read [\"g1\"]".to_owned()]
        )
    );
}

#[test]
fn each_accounts_folders_sit_under_its_name() {
    let folder = |id: &str, depth| Folder {
        id: id.into(),
        name: id.into(),
        depth,
        unread: 0,
    };
    let work = Arc::new(Fake {
        name: "eu@empresa.com".into(),
        folders: vec![folder("Projetos", 0), folder("PMail", 1)],
        ..Fake::default()
    });
    let home = Arc::new(Fake {
        name: "ana@gmail.com".into(),
        folders: vec![folder("Viagem", 0)],
        ..Fake::default()
    });
    let both = Combined::new(vec![work, home]);

    let shown: Vec<(String, String, u32)> = both
        .folders()
        .expect("listed")
        .into_iter()
        .map(|f| (f.id, f.name, f.depth))
        .collect();

    assert_eq!(
        shown,
        [
            ("0:".to_owned(), "eu@empresa.com".to_owned(), 0),
            ("0:Projetos".to_owned(), "Projetos".to_owned(), 1),
            ("0:PMail".to_owned(), "PMail".to_owned(), 2),
            ("1:".to_owned(), "ana@gmail.com".to_owned(), 0),
            ("1:Viagem".to_owned(), "Viagem".to_owned(), 1),
        ]
    );
}

#[test]
fn an_accounts_heading_lists_its_inbox() {
    let (_, home, both) = two();

    both.list(&Place::Folder("1:".into()), 50).expect("listed");

    assert_eq!(home.asked(), ["list Inbox"]);
}

#[test]
fn moving_into_another_accounts_folder_is_refused() {
    let (_, _, both) = two();

    assert!(both.act(&Act::Move("1:Viagem".into()), &["0:w1".into()]).is_err());
}

#[test]
fn moving_into_a_folder_of_the_same_account_names_it_there() {
    let (_, home, both) = two();

    both.act(&Act::Move("1:Viagem".into()), &["1:g1".into()])
        .expect("moved");

    assert_eq!(home.asked(), ["act Move(\"Viagem\") [\"g1\"]"]);
}

#[test]
fn an_answer_goes_from_the_account_of_the_message_it_answers() {
    let (work, home, both) = two();

    both.send(&Draft {
        to: "bia@x.com".into(),
        answers: Some(("1:g1".into(), Respond::Reply)),
        ..Draft::default()
    })
    .expect("sent");

    assert_eq!(
        (work.asked().len(), home.asked()),
        (0, vec!["send Some((\"g1\", Reply))".to_owned()])
    );
}

#[test]
fn a_new_message_goes_from_the_first_account() {
    let (work, home, both) = two();

    both.send(&Draft {
        to: "bia@x.com".into(),
        ..Draft::default()
    })
    .expect("sent");

    assert_eq!((work.asked().len(), home.asked().len()), (1, 0));
}

#[test]
fn a_new_folder_at_the_top_of_an_account_goes_to_that_account() {
    let (_, home, both) = two();

    let id = both.folder_new(Some("1:"), "Recibos").expect("created");

    assert_eq!(
        (id, home.asked()),
        ("1:nova".to_owned(), vec!["folder_new None Recibos".to_owned()])
    );
}

#[test]
fn the_calendar_shows_both_accounts_events_by_start() {
    let at = |day| {
        NaiveDate::from_ymd_opt(2026, 12, day)
            .and_then(|d| d.and_hms_opt(9, 0, 0))
            .expect("date")
    };
    let event = |id: &str, day| Event {
        id: id.into(),
        title: id.into(),
        start: at(day),
        end: at(day),
        location: String::new(),
        all_day: false,
    };
    let work = Arc::new(Fake {
        name: "w".into(),
        events: vec![event("reunião", 15)],
        ..Fake::default()
    });
    let home = Arc::new(Fake {
        name: "h".into(),
        events: vec![event("dentista", 14)],
        ..Fake::default()
    });
    let both = Combined::new(vec![work, home.clone()]);

    let shown: Vec<String> = both
        .events(at(1), at(31))
        .expect("listed")
        .into_iter()
        .map(|e| e.id)
        .collect();
    both.delete_event("1:dentista").expect("deleted");

    assert_eq!(
        (shown, home.asked()),
        (
            vec!["1:dentista".to_owned(), "0:reunião".to_owned()],
            vec!["delete dentista".to_owned()]
        )
    );
}

fn down_and_up() -> (Arc<Fake>, Combined) {
    let at = NaiveDate::from_ymd_opt(2026, 12, 14)
        .and_then(|d| d.and_hms_opt(9, 0, 0))
        .expect("date");
    let work = Arc::new(Fake {
        name: "eu@empresa.com".into(),
        fails: true,
        ..Fake::default()
    });
    let home = Arc::new(Fake {
        name: "ana@gmail.com".into(),
        folders: vec![Folder {
            id: "Viagem".into(),
            name: "Viagem".into(),
            depth: 0,
            unread: 0,
        }],
        events: vec![Event {
            id: "dentista".into(),
            title: "dentista".into(),
            start: at,
            end: at,
            location: String::new(),
            all_day: false,
        }],
        ..Fake::default()
    });
    (home.clone(), Combined::new(vec![work, home]))
}

#[test]
fn an_account_that_fails_leaves_the_others_folders() {
    let (_, both) = down_and_up();

    let ids: Vec<String> = both.folders().expect("listed").into_iter().map(|f| f.id).collect();

    assert_eq!(ids, ["0:", "1:", "1:Viagem"]);
}

#[test]
fn an_account_that_fails_leaves_the_others_events() {
    let (_, both) = down_and_up();
    let day = |d| {
        NaiveDate::from_ymd_opt(2026, 12, d)
            .and_then(|d| d.and_hms_opt(0, 0, 0))
            .expect("date")
    };

    let ids: Vec<String> = both
        .events(day(1), day(31))
        .expect("listed")
        .into_iter()
        .map(|e| e.id)
        .collect();

    assert_eq!(ids, ["1:dentista"]);
}

#[test]
fn an_account_that_fails_still_lets_the_other_act() {
    let (home, both) = down_and_up();

    let done = both.act(&Act::Read, &["0:w1".into(), "1:g1".into()]);

    assert_eq!(
        (done.is_err(), home.asked()),
        (true, vec!["act Read [\"g1\"]".to_owned()])
    );
}
