use std::collections::VecDeque;
use std::sync::Arc;

use pmail_core::sync::{Change, Header, Role};

use super::*;
use crate::fake::{Fake, Probe, Step, literal, step};
use crate::sync::State;
use crate::uids::Uids;

const HEADS: &str = "(UID FLAGS INTERNALDATE RFC822.SIZE BODYSTRUCTURE \
     BODY.PEEK[HEADER.FIELDS (MESSAGE-ID FROM TO CC REPLY-TO SUBJECT)])";

fn password() -> Auth {
    Auth::Password {
        user: "ana".into(),
        password: "segredo".into(),
    }
}

/// The sign-in every connection starts with, on a server with `caps`.
fn login(caps: &str) -> Vec<Step> {
    vec![
        step("LOGIN \"ana\" \"segredo\"", &["T OK logged in"]),
        step("CAPABILITY", &[&format!("* CAPABILITY IMAP4rev1 {caps}"), "T OK"]),
    ]
}

/// An account whose connections follow `scripts`, one per connection, in order.
fn account(auth: Auth, scripts: Vec<Vec<Step>>) -> (Imap, Vec<Probe>) {
    let mut wires = VecDeque::new();
    let mut probes = Vec::new();
    for script in scripts {
        let (wire, probe) = Fake::start(script);
        wires.push_back(wire);
        probes.push(probe);
    }
    let wires = Mutex::new(wires);
    let imap = Imap::over(
        auth,
        Box::new(move || {
            wires
                .lock()
                .unwrap()
                .pop_front()
                .map(|w| (w, false))
                .ok_or_else(|| Error::Network("refused".into()))
        }),
    );
    (imap, probes)
}

fn script(caps: &str, steps: Vec<Step>) -> Vec<Step> {
    let mut all = login(caps);
    all.extend(steps);
    all
}

fn finished(probes: &[Probe]) {
    for probe in probes {
        probe.finished();
    }
}

fn examine(exists: u32, validity: u32, next: u32, modseq: Option<u64>) -> Step {
    let exists = format!("* {exists} EXISTS");
    let validity = format!("* OK [UIDVALIDITY {validity}] UIDs valid");
    let next = format!("* OK [UIDNEXT {next}] Predicted next UID");
    let modseq = modseq.map(|m| format!("* OK [HIGHESTMODSEQ {m}]"));
    let mut lines = vec![exists.as_str(), validity.as_str(), next.as_str()];
    if let Some(m) = &modseq {
        lines.push(m);
    }
    lines.push("T OK [READ-ONLY] EXAMINE completed");
    step("EXAMINE \"INBOX\"", &lines)
}

/// A header fetch's answer for one message, a plain text one.
fn fetched(seq: u32, uid: u32, flags: &str) -> String {
    let head = format!(
        "Message-ID: <m{uid}@x.com>\r\nFrom: =?utf-8?q?Jo=C3=A3o?= <joao@x.com>\r\nTo: ana@x.com, bia@x.com\r\n\
         Subject: =?utf-8?q?Reuni=C3=A3o?= {uid}\r\n\r\n"
    );
    format!(
        "* {seq} FETCH (UID {uid} FLAGS ({flags}) INTERNALDATE \"01-Dec-2026 10:00:00 +0000\" RFC822.SIZE 1234 \
         BODYSTRUCTURE (\"TEXT\" \"PLAIN\" (\"CHARSET\" \"utf-8\") NIL NIL \"7BIT\" 20 1 NIL NIL NIL) \
         BODY[HEADER.FIELDS (MESSAGE-ID FROM TO CC REPLY-TO SUBJECT)] {})",
        literal(&head)
    )
}

fn texts(messages: &[(u32, u32)]) -> String {
    messages
        .iter()
        .map(|&(seq, uid)| {
            format!(
                "* {seq} FETCH (UID {uid} BODY[1]<0> {})",
                literal(&format!("Texto {uid}\r\n"))
            )
        })
        .collect::<Vec<_>>()
        .join("\r\n")
}

fn header(uid: u32, unread: bool) -> Header {
    Header {
        id: uid.to_string(),
        message_id: format!("m{uid}@x.com"),
        from_name: "João".into(),
        from_address: "joao@x.com".into(),
        to: "ana@x.com, bia@x.com".into(),
        cc: String::new(),
        reply_to: String::new(),
        subject: format!("Reunião {uid}"),
        preview: format!("Texto {uid}"),
        received: chrono::DateTime::parse_from_rfc3339("2026-12-01T10:00:00Z")
            .unwrap()
            .timestamp(),
        unread,
        flagged: false,
        has_attachment: false,
        size: 1234,
    }
}

fn state(lo: u32, hi: u32, known: &str, unread: &str, modseq: Option<u64>) -> String {
    serde_json::to_string(&State {
        validity: 7,
        lo,
        hi,
        known: Uids::parse(known).unwrap(),
        unread: Uids::parse(unread).unwrap(),
        flagged: Uids::default(),
        modseq,
        todo: 0,
    })
    .unwrap()
}

fn read_state(text: &str) -> State {
    serde_json::from_str(text).unwrap()
}

#[test]
fn a_first_sync_fetches_the_newest_window_newest_first() {
    let (imap, probes) = account(
        password(),
        vec![script(
            "CONDSTORE",
            vec![
                examine(5, 7, 21, Some(100)),
                step(
                    &format!("FETCH 3:5 {HEADS}"),
                    &[
                        &fetched(3, 16, "\\Seen"),
                        &fetched(4, 18, ""),
                        &fetched(5, 20, ""),
                        "T OK",
                    ],
                ),
                step(
                    "UID FETCH 16,18,20 BODY.PEEK[1]<0.2048>",
                    &[&texts(&[(3, 16), (4, 18), (5, 20)]), "T OK"],
                ),
            ],
        )],
    );

    let batch = imap.sync("INBOX", None, 3).unwrap();

    finished(&probes);
    assert_eq!(
        batch.changes,
        [
            Change::Upsert(header(20, true)),
            Change::Upsert(header(18, true)),
            Change::Upsert(header(16, false))
        ]
    );
    assert!(!batch.more);
    let state = read_state(&batch.state);
    assert_eq!((state.validity, state.lo, state.hi), (7, 16, 20));
    assert_eq!(state.known.to_string(), "16,18,20");
    assert_eq!(state.unread.to_string(), "18,20");
    assert_eq!(state.modseq, Some(100));
}

#[test]
fn a_sync_with_nothing_changed_brings_no_changes() {
    let (imap, probes) = account(
        password(),
        vec![script(
            "CONDSTORE",
            vec![
                examine(5, 7, 21, Some(100)),
                step("UID SEARCH UID 16:*", &["* SEARCH 16 18 20", "T OK"]),
            ],
        )],
    );
    let before = state(16, 20, "16,18,20", "18,20", Some(100));

    let batch = imap.sync("INBOX", Some(&before), 50).unwrap();

    finished(&probes);
    assert_eq!(batch.changes, []);
    assert!(!batch.more);
    assert_eq!(read_state(&batch.state), read_state(&before));
}

#[test]
fn new_messages_come_by_uid_above_the_highest_seen() {
    let (imap, probes) = account(
        password(),
        vec![script(
            "CONDSTORE",
            vec![
                examine(7, 7, 24, Some(100)),
                step("UID SEARCH UID 16:*", &["* SEARCH 16 18 20 22 23", "T OK"]),
                step(
                    &format!("UID FETCH 21:* {HEADS}"),
                    &[&fetched(6, 22, ""), &fetched(7, 23, ""), "T OK"],
                ),
                step(
                    "UID FETCH 22:23 BODY.PEEK[1]<0.2048>",
                    &[&texts(&[(6, 22), (7, 23)]), "T OK"],
                ),
            ],
        )],
    );

    let batch = imap
        .sync("INBOX", Some(&state(16, 20, "16,18,20", "", Some(100))), 50)
        .unwrap();

    finished(&probes);
    assert_eq!(
        batch.changes,
        [Change::Upsert(header(23, true)), Change::Upsert(header(22, true))]
    );
    let state = read_state(&batch.state);
    assert_eq!((state.lo, state.hi), (16, 23));
    assert_eq!(state.known.to_string(), "16,18,20,22:23");
}

#[test]
fn a_message_gone_from_the_server_is_removed() {
    let (imap, probes) = account(
        password(),
        vec![script(
            "CONDSTORE",
            vec![
                examine(4, 7, 21, Some(101)),
                step("UID SEARCH UID 16:*", &["* SEARCH 16 20", "T OK"]),
                step("UID FETCH 16:20 (UID FLAGS) (CHANGEDSINCE 100)", &["T OK"]),
            ],
        )],
    );

    let batch = imap
        .sync("INBOX", Some(&state(16, 20, "16,18,20", "18", Some(100))), 50)
        .unwrap();

    finished(&probes);
    assert_eq!(batch.changes, [Change::Remove("18".into())]);
    let state = read_state(&batch.state);
    assert_eq!(state.known.to_string(), "16,20");
    assert_eq!(state.unread.to_string(), "");
    assert_eq!(state.modseq, Some(101));
}

#[test]
fn flag_changes_come_by_changedsince_when_the_server_has_condstore() {
    let (imap, probes) = account(
        password(),
        vec![script(
            "CONDSTORE",
            vec![
                examine(5, 7, 21, Some(105)),
                step("UID SEARCH UID 16:*", &["* SEARCH 16 18 20", "T OK"]),
                step(
                    "UID FETCH 16:20 (UID FLAGS) (CHANGEDSINCE 100)",
                    &[
                        "* 4 FETCH (UID 18 FLAGS (\\Seen \\Flagged) MODSEQ (104))",
                        "* 5 FETCH (UID 20 FLAGS () MODSEQ (103))",
                        "T OK",
                    ],
                ),
            ],
        )],
    );

    let batch = imap
        .sync("INBOX", Some(&state(16, 20, "16,18,20", "18,20", Some(100))), 50)
        .unwrap();

    finished(&probes);
    assert_eq!(
        batch.changes,
        [Change::Flags {
            id: "18".into(),
            unread: false,
            flagged: Some(true)
        }]
    );
    let state = read_state(&batch.state);
    assert_eq!(state.unread.to_string(), "20");
    assert_eq!(state.flagged.to_string(), "18");
    assert_eq!(state.modseq, Some(105));
}

#[test]
fn without_condstore_the_flags_of_the_kept_range_are_compared_with_the_state() {
    let (imap, probes) = account(
        password(),
        vec![script(
            "IDLE",
            vec![
                examine(5, 7, 21, None),
                step("UID SEARCH UID 16:*", &["* SEARCH 16 18 20", "T OK"]),
                step(
                    "UID FETCH 16:20 (UID FLAGS)",
                    &[
                        "* 3 FETCH (UID 16 FLAGS (\\Seen))",
                        "* 4 FETCH (UID 18 FLAGS ())",
                        "* 5 FETCH (UID 20 FLAGS ())",
                        "T OK",
                    ],
                ),
            ],
        )],
    );

    let batch = imap
        .sync("INBOX", Some(&state(16, 20, "16,18,20", "16,18,20", None)), 50)
        .unwrap();

    finished(&probes);
    assert_eq!(
        batch.changes,
        [Change::Flags {
            id: "16".into(),
            unread: false,
            flagged: Some(false)
        }]
    );
}

#[test]
fn a_changed_uidvalidity_asks_for_the_folder_to_be_read_again() {
    let (imap, probes) = account(password(), vec![script("", vec![examine(5, 8, 21, None)])]);

    let result = imap.sync("INBOX", Some(&state(16, 20, "16,18,20", "", None)), 50);

    finished(&probes);
    assert!(matches!(result, Err(Error::Reset)));
}

#[test]
fn older_brings_the_messages_just_below_the_lowest_kept() {
    let (imap, probes) = account(
        password(),
        vec![script(
            "",
            vec![
                examine(6, 7, 21, None),
                step("UID SEARCH UID 16:*", &["* SEARCH 16 18 20", "T OK"]),
                step(
                    &format!("FETCH 2:3 {HEADS}"),
                    &[&fetched(2, 9, "\\Seen"), &fetched(3, 12, "\\Seen"), "T OK"],
                ),
                step(
                    "UID FETCH 9,12 BODY.PEEK[1]<0.2048>",
                    &[&texts(&[(2, 9), (3, 12)]), "T OK"],
                ),
            ],
        )],
    );

    let batch = imap.older("INBOX", &state(16, 20, "16,18,20", "", None), 2).unwrap();

    finished(&probes);
    assert_eq!(
        batch.changes,
        [Change::Upsert(header(12, false)), Change::Upsert(header(9, false))]
    );
    assert!(!batch.more);
    let state = read_state(&batch.state);
    assert_eq!((state.lo, state.hi), (9, 20));
    assert_eq!(state.known.to_string(), "9,12,16,18,20");
}

/// The answer lines of a header fetch of messages `seqs`, each with the UID twice its sequence number.
fn heads(seqs: std::ops::RangeInclusive<u32>) -> Vec<String> {
    let mut lines: Vec<String> = seqs.map(|seq| fetched(seq, seq * 2, "\\Seen")).collect();
    lines.push("T OK".into());
    lines
}

fn previews(seqs: std::ops::RangeInclusive<u32>) -> Step {
    let pairs: Vec<(u32, u32)> = seqs.map(|seq| (seq, seq * 2)).collect();
    let set = pairs.iter().map(|p| p.1.to_string()).collect::<Vec<_>>().join(",");
    step(
        &format!("UID FETCH {set} BODY.PEEK[1]<0.2048>"),
        &[&texts(&pairs), "T OK"],
    )
}

fn lines(all: &[String]) -> Vec<&str> {
    all.iter().map(String::as_str).collect()
}

#[test]
fn a_window_larger_than_a_batch_comes_in_batches_of_200() {
    let search = format!(
        "* SEARCH {}",
        (51..=250)
            .map(|seq| (seq * 2).to_string())
            .collect::<Vec<_>>()
            .join(" ")
    );
    let mut flags: Vec<String> = (51..=250)
        .map(|seq| format!("* {seq} FETCH (UID {} FLAGS (\\Seen))", seq * 2))
        .collect();
    flags.push("T OK".into());
    let (first, second) = (heads(51..=250), heads(1..=50));
    let (imap, probes) = account(
        password(),
        vec![script(
            "",
            vec![
                examine(250, 7, 501, None),
                step(&format!("FETCH 51:250 {HEADS}"), &lines(&first)),
                previews(51..=250),
                examine(250, 7, 501, None),
                step("UID SEARCH UID 102:*", &[&search, "T OK"]),
                step("UID FETCH 102:500 (UID FLAGS)", &lines(&flags)),
                step(&format!("FETCH 1:50 {HEADS}"), &lines(&second)),
                previews(1..=50),
            ],
        )],
    );

    let one = imap.sync("INBOX", None, 250).unwrap();
    let two = imap.sync("INBOX", Some(&one.state), 250).unwrap();

    finished(&probes);
    assert_eq!((one.changes.len(), one.more), (200, true));
    assert_eq!((two.changes.len(), two.more), (50, false));
    let state = read_state(&two.state);
    assert_eq!((state.lo, state.hi, state.known.len(), state.todo), (2, 500, 250, 0));
}

#[test]
fn folders_come_with_their_counts_from_list_status_when_the_server_has_it() {
    let (imap, probes) = account(
        password(),
        vec![script(
            "LIST-STATUS SPECIAL-USE X-GM-EXT-1",
            vec![step(
                "LIST \"\" \"*\" RETURN (STATUS (MESSAGES UNSEEN) SPECIAL-USE)",
                &[
                    "* LIST (\\HasNoChildren) \"/\" \"INBOX\"",
                    "* STATUS \"INBOX\" (MESSAGES 120 UNSEEN 4)",
                    "* LIST (\\HasChildren \\Noselect) \"/\" \"[Gmail]\"",
                    "* LIST (\\All \\HasNoChildren) \"/\" \"[Gmail]/All Mail\"",
                    "* STATUS \"[Gmail]/All Mail\" (MESSAGES 900 UNSEEN 10)",
                    "* LIST (\\HasNoChildren \\Sent) \"/\" \"[Gmail]/Sent Mail\"",
                    "* STATUS \"[Gmail]/Sent Mail\" (MESSAGES 300 UNSEEN 0)",
                    "* LIST (\\HasNoChildren \\Trash) \"/\" \"[Gmail]/Trash\"",
                    "* STATUS \"[Gmail]/Trash\" (MESSAGES 5 UNSEEN 1)",
                    "T OK",
                ],
            )],
        )],
    );

    let folders = imap.folders().unwrap();

    finished(&probes);
    let seen: Vec<(&str, &str, Option<Role>, u32, u32)> = folders
        .iter()
        .map(|f| (f.id.as_str(), f.name.as_str(), f.role, f.unread, f.total))
        .collect();
    assert_eq!(
        seen,
        [
            ("INBOX", "INBOX", Some(Role::Inbox), 4, 120),
            ("[Gmail]/All Mail", "All Mail", Some(Role::All), 10, 900),
            ("[Gmail]/Sent Mail", "Sent Mail", Some(Role::Sent), 0, 300),
            ("[Gmail]/Trash", "Trash", Some(Role::Trash), 1, 5),
        ]
    );
    assert!(imap.is_gmail().unwrap());
}

#[test]
fn without_list_status_each_selectable_folder_is_counted_by_status() {
    let (imap, probes) = account(
        password(),
        vec![script(
            "",
            vec![
                step(
                    "LIST \"\" *",
                    &[
                        "* LIST () \".\" \"INBOX\"",
                        "* LIST (\\Noselect) \".\" \"Old\"",
                        "* LIST () \".\" \"INBOX.Enviados\"",
                        "T OK",
                    ],
                ),
                step(
                    "STATUS \"INBOX\" (MESSAGES UNSEEN)",
                    &["* STATUS \"INBOX\" (MESSAGES 3 UNSEEN 2)", "T OK"],
                ),
                step(
                    "STATUS \"INBOX.Enviados\" (MESSAGES UNSEEN)",
                    &["* STATUS \"INBOX.Enviados\" (MESSAGES 7 UNSEEN 0)", "T OK"],
                ),
            ],
        )],
    );

    let folders = imap.folders().unwrap();

    finished(&probes);
    let seen: Vec<(&str, Option<Role>, u32, u32)> = folders
        .iter()
        .map(|f| (f.id.as_str(), f.role, f.unread, f.total))
        .collect();
    assert_eq!(
        seen,
        [
            ("INBOX", Some(Role::Inbox), 2, 3),
            ("INBOX.Enviados", Some(Role::Sent), 0, 7)
        ]
    );
}

fn select(exists: u32) -> Step {
    step(
        "SELECT \"INBOX\"",
        &[
            &format!("* {exists} EXISTS"),
            "* OK [UIDVALIDITY 7]",
            "T OK [READ-WRITE] SELECT completed",
        ],
    )
}

#[test]
fn moving_uses_move_and_reads_the_new_uids_from_copyuid() {
    let (imap, probes) = account(
        password(),
        vec![script(
            "MOVE UIDPLUS",
            vec![
                select(3),
                step(
                    "UID MOVE 4,7:8 \"Arquivo\"",
                    &[
                        "* OK [COPYUID 9 4,7 100:101] Moved",
                        "* 1 EXPUNGE",
                        "* 2 EXPUNGE",
                        "T OK done",
                    ],
                ),
            ],
        )],
    );

    let moved = imap
        .move_to("INBOX", &["7".into(), "4".into(), "8".into()], "Arquivo")
        .unwrap();

    finished(&probes);
    assert_eq!(moved, ["101", "100", ""]);
}

#[test]
fn without_move_a_message_is_copied_marked_deleted_and_expunged_by_uid() {
    let (imap, probes) = account(
        password(),
        vec![script(
            "UIDPLUS",
            vec![
                select(3),
                step("UID COPY 4 \"Arquivo\"", &["T OK [COPYUID 9 4 55] done"]),
                step("UID STORE 4 +FLAGS.SILENT (\\Deleted)", &["T OK"]),
                step("UID EXPUNGE 4", &["* 2 EXPUNGE", "T OK"]),
            ],
        )],
    );

    let moved = imap.move_to("INBOX", &["4".into()], "Arquivo").unwrap();

    finished(&probes);
    assert_eq!(moved, ["55"]);
}

#[test]
fn deleting_without_uidplus_expunges_the_folder() {
    let (imap, probes) = account(
        password(),
        vec![script(
            "",
            vec![
                select(3),
                step("UID STORE 4:5 +FLAGS.SILENT (\\Deleted)", &["T OK"]),
                step("EXPUNGE", &["* 2 EXPUNGE", "* 2 EXPUNGE", "T OK"]),
            ],
        )],
    );

    imap.delete("INBOX", &["5".into(), "4".into()]).unwrap();

    finished(&probes);
}

#[test]
fn flagging_marks_read_and_unflags_in_the_open_folder() {
    let (imap, probes) = account(
        password(),
        vec![script(
            "",
            vec![
                select(3),
                step("UID STORE 4,9 +FLAGS.SILENT (\\Seen)", &["T OK"]),
                step("UID STORE 4,9 -FLAGS.SILENT (\\Flagged)", &["T OK"]),
                step("UID STORE 9 -FLAGS.SILENT (\\Seen)", &["T OK"]),
            ],
        )],
    );

    imap.flag("INBOX", &["4".into(), "9".into()], Some(true), Some(false))
        .unwrap();
    imap.flag("INBOX", &["9".into()], Some(false), None).unwrap();

    finished(&probes);
}

#[test]
fn the_whole_message_is_peeked_so_it_stays_unread() {
    let raw = "Subject: Oi\r\n\r\nCorpo\r\n";
    let (imap, probes) = account(
        password(),
        vec![script(
            "",
            vec![
                examine(3, 7, 9, None),
                step(
                    "UID FETCH 7 (UID BODY.PEEK[])",
                    &[&format!("* 3 FETCH (UID 7 BODY[] {})", literal(raw)), "T OK"],
                ),
                step("UID FETCH 8 (UID BODY.PEEK[])", &["T OK"]),
            ],
        )],
    );

    let got = imap.raw("INBOX", "7").unwrap();
    let gone = imap.raw("INBOX", "8");

    finished(&probes);
    assert_eq!(got, raw.as_bytes());
    assert!(matches!(gone, Err(Error::NotFound)));
}

#[test]
fn a_messages_origin_is_read_from_its_headers_alone() {
    let raw = "Authentication-Results: mx.google.com;\r\n dmarc=pass header.from=x.com\r\n\
        Received: from a by b\r\nFrom: Ana <ana@x.com>\r\nTo: bia@x.com\r\nCc: caio@x.com\r\n\r\n";
    let (imap, probes) = account(
        password(),
        vec![script(
            "",
            vec![
                examine(3, 7, 9, None),
                step(
                    "UID FETCH 7 (UID BODY.PEEK[HEADER])",
                    &[&format!("* 3 FETCH (UID 7 BODY[HEADER] {})", literal(raw)), "T OK"],
                ),
            ],
        )],
    );

    let headers = imap.headers("INBOX", "7").unwrap();

    finished(&probes);
    let origin = crate::origin(&headers, pmail_core::Checker::Gmail);
    assert_eq!(
        (origin.from.as_str(), origin.to.as_str(), origin.cc.as_str()),
        ("ana@x.com", "bia@x.com", "caio@x.com")
    );
    assert_eq!(origin.authentication.dmarc.as_deref(), Some("pass"));
}

#[test]
fn a_sent_message_is_appended_as_read() {
    let raw = "Subject: Oi\r\n\r\nCorpo";
    let (imap, probes) = account(
        password(),
        vec![script(
            "",
            vec![
                step(&format!("APPEND \"Sent\" (\\Seen) {{{}}}", raw.len()), &["+ go ahead"]),
                step(raw, &["T OK [APPENDUID 9 12] done"]),
            ],
        )],
    );

    imap.append("Sent", raw.as_bytes(), true).unwrap();

    finished(&probes);
}

#[test]
fn a_folder_is_created_and_renamed_under_its_parent_with_the_servers_delimiter() {
    let (imap, probes) = account(
        password(),
        vec![script(
            "",
            vec![
                step("LIST \"\" \"Work\"", &["* LIST () \".\" \"Work\"", "T OK"]),
                step("CREATE \"Work.Reuni&APU-es\"", &["T OK"]),
                step(
                    "LIST \"\" \"Work.Reuni&APU-es\"",
                    &["* LIST () \".\" \"Work.Reuni&APU-es\"", "T OK"],
                ),
                step("RENAME \"Work.Reuni&APU-es\" \"Work.Atas\"", &["T OK"]),
            ],
        )],
    );

    let created = imap.create_folder(Some("Work"), "Reuniões").unwrap();
    let renamed = imap.rename_folder(&created, "Atas").unwrap();

    finished(&probes);
    assert_eq!((created.as_str(), renamed.as_str()), ("Work.Reuni&APU-es", "Work.Atas"));
}

fn idling(after: &[&str]) -> Vec<Step> {
    let mut lines = vec!["+ idling"];
    lines.extend_from_slice(after);
    script(
        "IDLE",
        vec![
            examine(3, 7, 9, None),
            step("IDLE", &lines),
            step("DONE", &["T OK IDLE terminated"]),
        ],
    )
}

#[test]
fn idle_says_so_when_the_server_reports_new_mail() {
    let (imap, probes) = account(password(), vec![login("IDLE"), idling(&["* 4 EXISTS"])]);

    let mut opened = 0;
    let changed = imap
        .idle("INBOX", Duration::from_secs(600), &mut || opened += 1)
        .unwrap();

    finished(&probes);
    assert_eq!((changed, opened), (true, 1));
}

#[test]
fn idle_returns_false_when_the_wait_times_out() {
    let (imap, probes) = account(password(), vec![login("IDLE"), idling(&["* OK Still here"])]);

    let changed = imap.idle("INBOX", Duration::from_secs(1), &mut || {}).unwrap();

    finished(&probes);
    assert!(!changed);
}

#[test]
fn idle_without_the_capability_returns_false_at_once() {
    let (imap, probes) = account(password(), vec![login("")]);

    let changed = imap.idle("INBOX", Duration::from_secs(600), &mut || {}).unwrap();

    finished(&probes);
    assert!(!changed);
}

#[test]
fn a_connection_the_server_dropped_is_opened_again_for_the_call() {
    let (imap, probes) = account(
        password(),
        vec![
            script("", vec![crate::fake::hangup()]),
            script(
                "",
                vec![select(3), step("UID STORE 4 +FLAGS.SILENT (\\Seen)", &["T OK"])],
            ),
        ],
    );
    imap.check().unwrap();

    imap.flag("INBOX", &["4".into()], Some(true), None).unwrap();

    finished(&probes);
}

#[test]
fn a_refused_password_is_a_sign_in_error() {
    let (imap, probes) = account(
        password(),
        vec![vec![step(
            "LOGIN \"ana\" \"segredo\"",
            &["T NO [AUTHENTICATIONFAILED] Invalid credentials"],
        )]],
    );

    let result = imap.check();

    finished(&probes);
    assert!(
        matches!(result, Err(Error::Auth(ref text)) if text.contains("Invalid credentials")),
        "{result:?}"
    );
}

#[test]
fn oauth2_asks_the_token_source_for_a_fresh_token_at_every_connection() {
    use base64::Engine as _;
    let calls = Arc::new(Mutex::new(0));
    let counted = calls.clone();
    let auth = Auth::OAuth2 {
        user: "ana@gmail.com".into(),
        token: Arc::new(move || {
            let mut calls = counted.lock().unwrap();
            *calls += 1;
            Ok(format!("ya29.{calls}"))
        }),
    };
    let answer = |n: u32| {
        base64::engine::general_purpose::STANDARD.encode(format!("user=ana@gmail.com\x01auth=Bearer ya29.{n}\x01\x01"))
    };
    let signed = |n: u32, then: Vec<Step>| {
        let mut steps = vec![
            step("AUTHENTICATE XOAUTH2", &["+ "]),
            step(&answer(n), &["T OK signed in"]),
            step("CAPABILITY", &["* CAPABILITY IMAP4rev1", "T OK"]),
        ];
        steps.extend(then);
        steps
    };
    let (imap, probes) = account(
        auth,
        vec![
            signed(1, vec![crate::fake::hangup()]),
            signed(2, vec![step("LIST \"\" *", &["T OK"])]),
        ],
    );
    imap.check().unwrap();

    imap.folders().unwrap();

    finished(&probes);
    assert_eq!(*calls.lock().unwrap(), 2);
}

#[test]
fn an_html_preview_hidden_behind_long_styles_is_read_again_further() {
    let html = fetched(1, 5, "").replace(
        "(\"TEXT\" \"PLAIN\" (\"CHARSET\" \"utf-8\") NIL NIL \"7BIT\" 20 1 NIL NIL NIL)",
        "(\"TEXT\" \"HTML\" (\"CHARSET\" \"utf-8\") NIL NIL \"7BIT\" 20000 1 NIL NIL NIL)",
    );
    let styles = "<html><head><style>p{color:red}";
    let whole = "<html><head><style>p{color:red}</style></head><body><p>Texto 5</p></body></html>";
    let (imap, probes) = account(
        password(),
        vec![script(
            "",
            vec![
                examine(1, 7, 6, None),
                step(&format!("FETCH 1:1 {HEADS}"), &[&html, "T OK"]),
                step(
                    "UID FETCH 5 BODY.PEEK[1]<0.8192>",
                    &[&format!("* 1 FETCH (UID 5 BODY[1]<0> {})", literal(styles)), "T OK"],
                ),
                step(
                    "UID FETCH 5 BODY.PEEK[1]<0.65536>",
                    &[&format!("* 1 FETCH (UID 5 BODY[1]<0> {})", literal(whole)), "T OK"],
                ),
            ],
        )],
    );

    let batch = imap.sync("INBOX", None, 10).unwrap();

    finished(&probes);
    assert!(
        matches!(&batch.changes[..], [Change::Upsert(h)] if h.preview == "Texto 5"),
        "{batch:?}"
    );
}

#[test]
fn the_mailbox_and_the_sender_can_be_shared_across_threads() {
    fn shared<T: Send + Sync>() {}

    shared::<Imap>();
    shared::<crate::Smtp>();
}
