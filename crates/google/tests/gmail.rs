//! Gmail over IMAP: its folders as labels, what a page of the list asks for, and the IMAP commands each action
//! becomes, wherever the message sits.

use chrono::{DateTime, FixedOffset, TimeZone};
use pmail_core::Section;
use pmail_google::gmail::{self, Act, Box_, Found, Listed, Name, Special, Step};
use pmail_google::mime::Head;

fn name(raw: &str, specials: &[Special]) -> Name {
    Name {
        raw: raw.into(),
        delimiter: Some("/".into()),
        specials: specials.to_vec(),
    }
}

fn names() -> Vec<Name> {
    vec![
        name("INBOX", &[]),
        name("[Gmail]", &[Special::NoSelect]),
        name("[Gmail]/Todos os e-mails", &[Special::All]),
        name("[Gmail]/E-mails enviados", &[Special::Sent]),
        name("[Gmail]/Lixeira", &[Special::Trash]),
        name("[Gmail]/Spam", &[Special::Junk]),
        name("[Gmail]/Rascunhos", &[Special::Drafts]),
        name("[Gmail]/Com estrela", &[Special::Flagged]),
        name("Fam&AO0-lia", &[]),
        name("Projetos", &[]),
        name("Projetos/PMail", &[]),
    ]
}

#[test]
fn the_special_folders_are_found_by_their_use_whatever_their_language() {
    let boxes = gmail::sort(&names()).unwrap().0;

    assert_eq!(
        (boxes.all.as_str(), boxes.sent.as_str(), boxes.trash.as_str()),
        (
            "[Gmail]/Todos os e-mails",
            "[Gmail]/E-mails enviados",
            "[Gmail]/Lixeira"
        )
    );
}

#[test]
fn the_persons_labels_are_the_folders_with_their_names_decoded() {
    let labels = gmail::sort(&names()).unwrap().1;
    let shown: Vec<(&str, &str, u32)> = labels
        .iter()
        .map(|l| (l.raw.as_str(), l.name.as_str(), l.depth))
        .collect();

    assert_eq!(
        shown,
        [
            ("Fam&AO0-lia", "Família", 0),
            ("Projetos", "Projetos", 0),
            ("Projetos/PMail", "PMail", 1)
        ]
    );
}

#[test]
fn a_parent_gmail_keeps_unselectable_still_holds_its_labels() {
    let mut list = names();
    list.push(name("Dev", &[Special::NoSelect]));
    list.push(name("Dev/GitHub", &[]));
    let labels = gmail::sort(&list).unwrap().1;
    let shown: Vec<(&str, u32, bool)> = labels
        .iter()
        .filter(|l| l.raw.starts_with("Dev"))
        .map(|l| (l.name.as_str(), l.depth, l.selectable))
        .collect();

    assert_eq!(shown, [("Dev", 0, false), ("GitHub", 1, true)]);
}

#[test]
fn a_server_without_an_all_mail_folder_is_not_gmail() {
    assert!(gmail::sort(&[name("INBOX", &[])]).is_err());
}

#[test]
fn a_page_of_the_list_asks_for_the_newest_messages() {
    assert_eq!(gmail::range(120, 50), Some(("71:120".into(), true)));
}

#[test]
fn a_short_folder_lists_all_of_it() {
    assert_eq!(gmail::range(10, 50), Some(("1:10".into(), false)));
}

#[test]
fn an_empty_folder_asks_for_nothing() {
    assert_eq!(gmail::range(0, 50), None);
}

#[test]
fn a_message_is_found_by_its_message_id() {
    assert_eq!(
        gmail::find("abc.123@example.com"),
        r#"X-GM-RAW "rfc822msgid:abc.123@example.com""#
    );
}

#[test]
fn a_quote_in_a_message_id_cannot_end_the_search() {
    assert_eq!(gmail::find(r#"a"b@x"#), r#"X-GM-RAW "rfc822msgid:a\"b@x""#);
}

fn boxes() -> gmail::Boxes {
    gmail::sort(&names()).unwrap().0
}

#[test]
fn reading_a_message_sets_its_seen_flag() {
    assert_eq!(
        gmail::steps(&Act::Read, Box_::All, &boxes()),
        [Step::Store("+FLAGS (\\Seen)".into())]
    );
}

#[test]
fn archiving_takes_the_inbox_label_off() {
    assert_eq!(
        gmail::steps(&Act::Archive, Box_::All, &boxes()),
        [Step::Store("-X-GM-LABELS (\\Inbox)".into())]
    );
}

#[test]
fn trashing_moves_to_the_trash() {
    assert_eq!(
        gmail::steps(&Act::Trash, Box_::All, &boxes()),
        [Step::Move("[Gmail]/Lixeira".into())]
    );
}

#[test]
fn back_to_the_inbox_from_the_trash_moves_it_there() {
    assert_eq!(
        gmail::steps(&Act::ToInbox, Box_::Trash, &boxes()),
        [Step::Move("INBOX".into())]
    );
}

#[test]
fn back_to_the_inbox_from_the_archive_puts_the_label_back() {
    assert_eq!(
        gmail::steps(&Act::ToInbox, Box_::All, &boxes()),
        [Step::Store("+X-GM-LABELS (\\Inbox)".into())]
    );
}

#[test]
fn moving_into_a_label_files_it_there_and_out_of_the_inbox() {
    assert_eq!(
        gmail::steps(&Act::Move("Projetos/PMail".into()), Box_::All, &boxes()),
        [
            Step::Store("+X-GM-LABELS (\"Projetos/PMail\")".into()),
            Step::Store("-X-GM-LABELS (\\Inbox)".into())
        ]
    );
}

#[test]
fn deleting_at_once_goes_through_the_trash_and_expunges_there() {
    assert_eq!(
        gmail::steps(&Act::Delete, Box_::All, &boxes()),
        [
            Step::Move("[Gmail]/Lixeira".into()),
            Step::Find,
            Step::Store("+FLAGS (\\Deleted)".into()),
            Step::Expunge
        ]
    );
}

#[test]
fn deleting_from_the_trash_expunges_there() {
    assert_eq!(
        gmail::steps(&Act::Delete, Box_::Trash, &boxes()),
        [Step::Store("+FLAGS (\\Deleted)".into()), Step::Expunge]
    );
}

fn now() -> DateTime<FixedOffset> {
    FixedOffset::west_opt(3 * 3600)
        .unwrap()
        .with_ymd_and_hms(2026, 12, 13, 10, 0, 0)
        .unwrap()
}

fn listed(message_id: Option<&str>) -> Listed {
    Listed {
        uid: 42,
        mailbox: "INBOX".into(),
        head: Head {
            message_id: message_id.map(Into::into),
            from_name: "Ana".into(),
            from_address: "ana@example.com".into(),
            subject: "Oi".into(),
            preview: "tudo bem?".into(),
            ..Head::default()
        },
        seen: false,
        flagged: true,
        received: Some(
            FixedOffset::east_opt(0)
                .unwrap()
                .with_ymd_and_hms(2026, 12, 13, 12, 30, 0)
                .unwrap(),
        ),
        attachment: Some(("fatura.pdf".into(), "284 KB".into())),
    }
}

#[test]
fn a_listed_message_is_known_by_its_message_id() {
    assert_eq!(gmail::message(listed(Some("m1@x")), "eu@gmail.com", &now()).id, "m1@x");
}

#[test]
fn a_message_without_a_message_id_is_known_by_its_folder_and_uid() {
    assert_eq!(
        gmail::message(listed(None), "eu@gmail.com", &now()).id,
        "uid:INBOX\u{1f}42"
    );
}

#[test]
fn a_listed_message_without_the_seen_flag_is_unread() {
    let m = gmail::message(listed(Some("m1@x")), "eu@gmail.com", &now());

    assert!(m.unread && m.flagged);
}

#[test]
fn a_listed_message_arrived_today_in_local_time() {
    let m = gmail::message(listed(Some("m1@x")), "eu@gmail.com", &now());

    assert_eq!(
        (m.section, m.time.as_str(), m.received),
        (Section::Today, "09:30", 1_797_165_000)
    );
}

#[test]
fn a_listed_attachment_is_fetched_by_the_message_and_its_name() {
    let m = gmail::message(listed(Some("m1@x")), "eu@gmail.com", &now());

    assert_eq!(m.attachment.unwrap().id, "m1@x\u{1f}fatura.pdf");
}

#[test]
fn an_attachment_id_splits_back_into_message_and_name() {
    assert_eq!(
        gmail::attachment_id("m1@x\u{1f}fatura.pdf"),
        Some(("m1@x", "fatura.pdf"))
    );
}

#[test]
fn found_in_the_trash_is_told_apart() {
    assert_eq!(gmail::place_of("[Gmail]/Lixeira", &boxes()), Box_::Trash);
}

#[test]
fn a_uid_id_names_its_folder() {
    assert_eq!(
        gmail::uid_id("uid:INBOX\u{1f}42"),
        Some(Found {
            mailbox: "INBOX".into(),
            uid: 42
        })
    );
}

#[test]
fn an_answer_goes_to_the_reply_to_address() {
    let mut l = listed(Some("m1@x"));
    l.head.reply_to = "lista@example.com".into();

    assert_eq!(gmail::message(l, "eu@gmail.com", &now()).reply_to, "lista@example.com");
}

#[test]
fn an_answer_to_ones_own_message_goes_to_its_recipients() {
    let mut l = listed(Some("m1@x"));
    l.head.from_address = "Eu@Gmail.com".into();
    l.head.to = "bia@example.com, caio@example.com".into();

    assert_eq!(
        gmail::message(l, "eu@gmail.com", &now()).reply_to,
        "bia@example.com, caio@example.com"
    );
}
