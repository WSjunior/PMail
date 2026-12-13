//! The real account, through the `pmail-ews` helper (its own crate, `ews/`): Exact's data code has no socket of its
//! own and EWS needs NTLM, so the app starts the helper with `@exact/child-process` and reads the JSON it prints.

use exact_data::process::{self, ExecFile};
use exact_runner::{FailureKind, Outcome, Request};
use pmail_core::{Attachment, Category, Message, Section, Sender};
use serde_json::{Value as Json, json};

/// The helper, as the grant names it: the first `pmail-ews` on the login shell's `PATH`.
pub const HELPER: &str = "path:pmail-ews";

/// What the account the list shows is.
#[derive(Debug, PartialEq, Eq)]
pub enum Mailbox {
    /// No helper or no account configured: the list shows the sample.
    Sample,
    /// A folder's newest messages, and whether older ones are left.
    Live { messages: Vec<Message>, more: bool },
    /// The account is configured but could not be read; the text says why.
    Failed(String),
}

/// A message to send, its body the compose editor's HTML.
pub struct Draft<'a> {
    pub to: &'a str,
    pub subject: &'a str,
    pub html: &'a str,
    /// `reply`, `replyAll` or `forward` when the message answers `original`, else empty.
    pub respond: &'a str,
    pub original: &'a str,
}

/// Starts the helper for a folder's newest `limit` messages.
pub fn list(folder: &str, limit: u32) -> Request {
    process::exec_file(HELPER, &["list", folder, &limit.to_string()], &options(None))
}

/// One of the mailbox's own folders, in the sidebar's order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    pub id: String,
    pub name: String,
    pub depth: u32,
    pub unread: u32,
    /// The folders it sits in, outermost first: it shows while every one of them is expanded.
    pub ancestors: Vec<String>,
    /// It holds subfolders, so its row has a twisty.
    pub holds: bool,
    /// Its unread mail and its subfolders', which its row shows while it is collapsed, as Thunderbird's does.
    pub deep_unread: u32,
}

/// Starts the helper for the page the reading pane shows a message in.
pub fn body(id: &str) -> Request {
    let options = ExecFile {
        // A newsletter's pictures ride inline in the page. The host takes a `maxBuffer` up to 16 MB but refuses an
        // independent answer whose ceiling (twice the buffer in base64, doubled for growth) passes about 68 MB.
        max_buffer: Some(12 << 20),
        ..options(None)
    };
    process::exec_file(HELPER, &["body", id], &options)
}

/// The page's `data:` URL; empty when the helper failed, and the reading pane shows the text body instead.
pub fn page(outcome: &Outcome) -> String {
    match reply(outcome) {
        Run::Replied(reply) if reply["ok"].as_bool() == Some(true) => {
            reply["url"].as_str().unwrap_or_default().to_owned()
        }
        _ => String::new(),
    }
}

/// Starts the helper for the mailbox's own folders.
pub fn folders() -> Request {
    process::exec_file(HELPER, &["folders"], &options(None))
}

/// The folders the helper answered; none when it failed, so the sidebar shows only the folders every mailbox has.
pub fn folder_list(outcome: &Outcome) -> Vec<Folder> {
    let Run::Replied(reply) = reply(outcome) else {
        return Vec::new();
    };
    let number = |f: &Json, key: &str| u32::try_from(f[key].as_u64().unwrap_or(0)).unwrap_or(u32::MAX);
    let mut folders: Vec<Folder> = reply["folders"]
        .as_array()
        .map_or_default(Vec::as_slice)
        .iter()
        .map(|f| Folder {
            id: f["id"].as_str().unwrap_or_default().to_owned(),
            name: f["name"].as_str().unwrap_or_default().to_owned(),
            depth: number(f, "depth"),
            unread: number(f, "unread"),
            ancestors: Vec::new(),
            holds: false,
            deep_unread: 0,
        })
        .collect();
    place(&mut folders);
    folders
}

/// Fills each folder's ancestors, whether it holds others, and its unread count with its subfolders', from the
/// helper's order: depth first, each folder right after its parent.
fn place(folders: &mut [Folder]) {
    // The open path: the index of each folder above the current one, outermost first.
    let mut path: Vec<usize> = Vec::new();
    for i in 0..folders.len() {
        let depth = folders[i].depth as usize;
        path.truncate(depth);
        folders[i].ancestors = path.iter().map(|&a| folders[a].id.clone()).collect();
        folders[i].deep_unread = folders[i].unread;
        let unread = folders[i].unread;
        for &a in &path {
            folders[a].holds = true;
            folders[a].deep_unread = folders[a].deep_unread.saturating_add(unread);
        }
        path.push(i);
    }
}

/// Starts the helper to mark, flag or move the comma-separated messages.
pub fn act(verb: &str, ids: &str) -> Request {
    process::exec_file(HELPER, &["act", verb, ids], &options(None))
}

/// Starts the helper to create (`new`, under `target`), rename or delete (`target` itself) one of the account's
/// folders.
pub fn folder_change(verb: &str, target: &str, name: &str) -> Request {
    process::exec_file(HELPER, &["folder", verb, target, name], &options(None))
}

/// The account screen's form. The password goes to the helper on stdin, never among its arguments.
pub struct AccountForm<'a> {
    pub url: &'a str,
    pub username: &'a str,
    pub password: &'a str,
    pub command: &'a str,
}

/// The saved account as the account screen shows it; the helper never answers its password.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SavedAccount {
    pub configured: bool,
    pub url: String,
    pub username: String,
    pub command: String,
    pub has_password: bool,
}

/// Starts the helper for the saved account.
pub fn account_show() -> Request {
    process::exec_file(HELPER, &["account", "show"], &options(None))
}

/// Starts the helper to sign in with the form (`test`), or to sign in and save it (`save`).
pub fn account_change(verb: &str, form: &AccountForm) -> Request {
    let input = json!({
        "url": form.url,
        "username": form.username,
        "password": form.password,
        "command": form.command,
    });
    process::exec_file(
        HELPER,
        &["account", verb],
        &options(Some(input.to_string().into_bytes())),
    )
}

/// The saved account the helper answered; none when it did not run.
pub fn saved_account(outcome: &Outcome) -> SavedAccount {
    let Run::Replied(reply) = reply(outcome) else {
        return SavedAccount::default();
    };
    let text = |key: &str| reply[key].as_str().unwrap_or_default().to_owned();
    SavedAccount {
        configured: reply["configured"].as_bool().unwrap_or(false),
        url: text("url"),
        username: text("username"),
        command: text("command"),
        has_password: reply["hasPassword"].as_bool().unwrap_or(false),
    }
}

/// Starts the helper to send the draft.
pub fn send(draft: &Draft) -> Request {
    let mut input = json!({ "to": draft.to, "subject": draft.subject, "html": draft.html });
    if matches!(draft.respond, "reply" | "replyAll" | "forward") && !draft.original.is_empty() {
        input[draft.respond] = draft.original.into();
    }
    process::exec_file(HELPER, &["send"], &options(Some(input.to_string().into_bytes())))
}

fn options(input: Option<Vec<u8>>) -> ExecFile {
    ExecFile {
        input,
        // Above the helper's own worst case: four NTLM legs of at most 45 s each.
        timeout: Some(200_000),
        max_buffer: Some(4 << 20),
        utf8: true,
        ..ExecFile::default()
    }
}

/// The inbox the helper answered. Only a helper that never ran, or one with no account, shows the sample: a reply
/// cut short or late is the account failing, never a mailbox to stand in for.
pub fn read(outcome: &Outcome) -> Mailbox {
    let reply = match reply(outcome) {
        Run::Absent => return Mailbox::Sample,
        Run::Broken(why) => return Mailbox::Failed(why),
        Run::Replied(reply) => reply,
    };
    if reply["ok"].as_bool() == Some(true) {
        let messages = reply["messages"].as_array().map_or_default(Vec::as_slice);
        return Mailbox::Live {
            messages: messages.iter().map(message).collect(),
            more: reply["more"].as_bool().unwrap_or(false),
        };
    }
    match reply["kind"].as_str() {
        Some("unconfigured") => Mailbox::Sample,
        _ => Mailbox::Failed(error(&reply)),
    }
}

/// `""` once the message went, else why not.
pub fn sent(outcome: &Outcome) -> String {
    match reply(outcome) {
        Run::Replied(reply) if reply["ok"].as_bool() == Some(true) => String::new(),
        Run::Replied(reply) => error(&reply),
        Run::Broken(why) if why == LATE => format!("{LATE}; ela pode ter saído, confira os Enviados"),
        Run::Broken(why) => why,
        Run::Absent => ABSENT.into(),
    }
}

/// Whether the host turned the run away because another helper run held its room. Each run asks for more than the
/// room the host shares between runs, so two never overlap, and one asked while another runs is refused before it
/// starts: it can be asked again.
pub fn busy(outcome: &Outcome) -> bool {
    matches!(outcome, Outcome::Failed { kind: FailureKind::Refused, message } if message.contains("one-shot child process"))
}

/// `""` once the helper changed the messages, else why not.
pub fn done(outcome: &Outcome) -> String {
    match reply(outcome) {
        Run::Replied(reply) if reply["ok"].as_bool() == Some(true) => String::new(),
        Run::Replied(reply) => error(&reply),
        Run::Broken(why) => why,
        Run::Absent => ABSENT.into(),
    }
}

const ABSENT: &str = "o PMail não achou o pmail-ews";

const LATE: &str = "o pmail-ews passou do prazo";

/// How a run of the helper ended.
enum Run {
    /// It cannot start here: not on the `PATH`, or a host that runs no programs.
    Absent,
    /// It ran but its reply cannot be read; the text says why.
    Broken(String),
    Replied(Json),
}

fn reply(outcome: &Outcome) -> Run {
    if let Outcome::Failed {
        kind: FailureKind::NotFound | FailureKind::Unsupported,
        ..
    } = outcome
    {
        return Run::Absent;
    }
    let result = match process::exec_reply(outcome, true) {
        Ok(result) => result,
        Err(why) => return Run::Broken(format!("o pmail-ews não rodou ({why})")),
    };
    if result.timed_out {
        return Run::Broken(LATE.into());
    }
    if result.overflow.is_some() {
        return Run::Broken("a resposta do pmail-ews passou do limite".into());
    }
    serde_json::from_slice(&result.stdout).map_or_else(
        |_| Run::Broken(format!("o pmail-ews terminou sem resposta (código {:?})", result.code)),
        Run::Replied,
    )
}

fn error(reply: &Json) -> String {
    reply["error"].as_str().unwrap_or("o pmail-ews falhou").to_owned()
}

fn message(m: &Json) -> Message {
    let text = |key: &str| m[key].as_str().unwrap_or_default().to_owned();
    let attachment = Some(text("attachment"))
        .filter(|name| !name.is_empty())
        .map(|name| Attachment {
            name,
            size: text("attachmentSize"),
        });
    Message {
        id: text("id"),
        from: Sender {
            name: text("fromName"),
            address: text("fromAddress"),
        },
        account: "Trabalho".into(),
        subject: text("subject"),
        preview: text("preview"),
        body: text("body"),
        time: text("time"),
        date: text("date"),
        section: match m["day"].as_str() {
            Some("today") => Section::Today,
            Some("yesterday") => Section::Yesterday,
            _ => Section::Earlier,
        },
        category: Category::Primary,
        group: None,
        unread: m["unread"].as_bool().unwrap_or(false),
        vip: false,
        flagged: m["flagged"].as_bool().unwrap_or(false),
        summary: None,
        replies: Vec::new(),
        attachment,
    }
}

#[cfg(test)]
mod tests {
    use exact_runner::Response;

    use super::*;

    /// What the host answers for a finished `execFile`: its output in base64.
    fn ran(stdout: &str) -> Outcome {
        let body = json!({ "stdout": exact_runner::agent::base64(stdout.as_bytes()), "stderr": "", "code": 0 });
        Outcome::Response(Response {
            status: 200,
            headers: Vec::new(),
            body: body.to_string().into_bytes(),
        })
    }

    const ONE: &str = r#"{"ok":true,"more":true,"messages":[{"id":"AAMk","flagged":true,"fromName":"Marina Costa","fromAddress":"marina@example.com","subject":"Proposta","preview":"","body":"\nOlá, Waldir.\nSegue.","unread":true,"attachment":"a.pdf","attachmentSize":"284 KB","time":"09:42","date":"12/12/2026 · 09:42","day":"today"}]}"#;

    fn live(outcome: &Outcome) -> Vec<Message> {
        match read(outcome) {
            Mailbox::Live { messages, .. } => messages,
            other => panic!("not live: {other:?}"),
        }
    }

    fn args(request: &Request) -> Json {
        serde_json::from_slice::<Json>(&request.body).unwrap()["args"].clone()
    }

    #[test]
    fn a_message_page_is_asked_by_its_id() {
        assert_eq!(args(&body("AAMk-1")), json!(["body", "AAMk-1"]));
    }

    #[test]
    fn the_page_is_the_url_the_helper_answered() {
        assert_eq!(
            page(&ran(r#"{"ok":true,"url":"data:text/html;base64,PHA+"}"#)),
            "data:text/html;base64,PHA+"
        );
    }

    #[test]
    fn a_failed_page_is_empty_so_the_text_body_shows() {
        assert_eq!(page(&ran(r#"{"ok":false,"kind":"server","error":"x"}"#)), "");
    }

    #[test]
    fn a_folder_is_listed_up_to_the_limit() {
        assert_eq!(args(&list("sentitems", 100)), json!(["list", "sentitems", "100"]));
    }

    #[test]
    fn a_read_folder_says_whether_older_messages_are_left() {
        assert!(matches!(read(&ran(ONE)), Mailbox::Live { more: true, .. }));
    }

    #[test]
    fn a_read_message_keeps_its_flag() {
        assert!(live(&ran(ONE))[0].flagged);
    }

    #[test]
    fn the_folder_list_asks_the_helper_for_folders() {
        assert_eq!(args(&folders()), json!(["folders"]));
    }

    #[test]
    fn the_folder_list_keeps_each_folder_depth_and_unread_count() {
        let reply = ran(
            r#"{"ok":true,"folders":[{"id":"F-1","name":"Ações","depth":0,"unread":2},{"id":"F-2","name":"A fazer","depth":1,"unread":0}]}"#,
        );
        assert_eq!(
            folder_list(&reply),
            [
                Folder {
                    id: "F-1".into(),
                    name: "Ações".into(),
                    depth: 0,
                    unread: 2,
                    ancestors: vec![],
                    holds: true,
                    deep_unread: 2
                },
                Folder {
                    id: "F-2".into(),
                    name: "A fazer".into(),
                    depth: 1,
                    unread: 0,
                    ancestors: vec!["F-1".into()],
                    holds: false,
                    deep_unread: 0
                }
            ]
        );
    }

    const TREE: &str = r#"{"ok":true,"folders":[{"id":"A","name":"Ações","depth":0,"unread":2},{"id":"B","name":"A fazer","depth":1,"unread":3},{"id":"C","name":"Hoje","depth":2,"unread":1},{"id":"D","name":"Recibos","depth":0,"unread":0}]}"#;

    #[test]
    fn a_folder_knows_the_folders_above_it() {
        let ancestors: Vec<Vec<String>> = folder_list(&ran(TREE)).into_iter().map(|f| f.ancestors).collect();
        assert_eq!(
            ancestors,
            [
                vec![],
                vec!["A".to_owned()],
                vec!["A".to_owned(), "B".to_owned()],
                vec![]
            ]
        );
    }

    #[test]
    fn a_folder_knows_whether_it_holds_others() {
        let holds: Vec<bool> = folder_list(&ran(TREE)).into_iter().map(|f| f.holds).collect();
        assert_eq!(holds, [true, true, false, false]);
    }

    #[test]
    fn a_folder_counts_the_unread_mail_of_its_subfolders_too() {
        let deep: Vec<u32> = folder_list(&ran(TREE)).into_iter().map(|f| f.deep_unread).collect();
        assert_eq!(deep, [6, 4, 1, 0]);
    }

    #[test]
    fn a_folder_list_that_failed_is_empty() {
        assert_eq!(folder_list(&ran(r#"{"ok":false,"kind":"auth","error":"x"}"#)), []);
    }

    #[test]
    fn an_action_names_its_verb_and_the_ids() {
        assert_eq!(
            args(&act("archive", "AAMk-one,AAMk-two")),
            json!(["act", "archive", "AAMk-one,AAMk-two"])
        );
    }

    #[test]
    fn a_folder_change_names_its_verb_target_and_name() {
        assert_eq!(
            args(&folder_change("new", "root", "Viagens")),
            json!(["folder", "new", "root", "Viagens"])
        );
    }

    #[test]
    fn an_account_check_keeps_the_password_out_of_the_arguments() {
        let form = AccountForm {
            url: "https://mail.example.com/EWS/Exchange.asmx",
            username: "ana",
            password: "segredo",
            command: "",
        };
        let request = account_change("test", &form);
        assert_eq!(args(&request), json!(["account", "test"]));
        let input = serde_json::from_slice::<Json>(&request.body).unwrap()["input"].clone();
        let sent = exact_runner::agent::unbase64(input.as_str().unwrap()).unwrap();
        assert_eq!(serde_json::from_slice::<Json>(&sent).unwrap()["password"], "segredo");
    }

    #[test]
    fn the_saved_account_is_read_without_a_password() {
        let saved = saved_account(&ran(
            r#"{"ok":true,"configured":true,"url":"https://x/EWS/Exchange.asmx","username":"ana","command":"","hasPassword":true}"#,
        ));
        assert_eq!(
            saved,
            SavedAccount {
                configured: true,
                url: "https://x/EWS/Exchange.asmx".into(),
                username: "ana".into(),
                command: String::new(),
                has_password: true,
            }
        );
    }

    #[test]
    fn no_helper_reads_as_no_saved_account() {
        let missing = Outcome::Failed {
            kind: exact_runner::FailureKind::NotFound,
            message: "path:pmail-ews".into(),
        };
        assert_eq!(saved_account(&missing), SavedAccount::default());
    }

    #[test]
    fn a_done_action_answers_empty() {
        assert_eq!(done(&ran(r#"{"ok":true}"#)), "");
    }

    #[test]
    fn a_refused_action_answers_the_reason() {
        assert_eq!(
            done(&ran(r#"{"ok":false,"kind":"server","error":"Exchange: sem acesso"}"#)),
            "Exchange: sem acesso"
        );
    }

    #[test]
    fn a_reply_names_the_message_it_answers() {
        let request = send(&Draft {
            to: "ana@example.com",
            subject: "Re: Oi",
            html: "<p>Sim</p>",
            respond: "replyAll",
            original: "AAMk-one",
        });
        let body: Json = serde_json::from_slice(&request.body).unwrap();
        let input = exact_runner::agent::unbase64(body["input"].as_str().unwrap()).unwrap();
        let draft: Json = serde_json::from_slice(&input).unwrap();
        assert_eq!(draft["replyAll"], "AAMk-one");
    }

    #[test]
    fn a_read_inbox_keeps_sender_subject_time_and_flags() {
        let m = &live(&ran(ONE))[0];
        assert_eq!(
            m.from,
            Sender {
                name: "Marina Costa".into(),
                address: "marina@example.com".into()
            }
        );
        assert_eq!(
            (m.subject.as_str(), m.time.as_str(), m.section),
            ("Proposta", "09:42", Section::Today)
        );
        assert!(m.unread);
    }

    #[test]
    fn an_attachment_keeps_its_name_and_size() {
        let attachment = live(&ran(ONE))[0].attachment.clone();
        assert_eq!(
            attachment,
            Some(Attachment {
                name: "a.pdf".into(),
                size: "284 KB".into()
            })
        );
    }

    #[test]
    fn a_day_before_yesterday_is_earlier() {
        let reply = ONE.replace(r#""day":"today""#, r#""day":"earlier""#);
        assert_eq!(live(&ran(&reply))[0].section, Section::Earlier);
    }

    #[test]
    fn no_account_configured_shows_the_sample() {
        let reply = ran(r#"{"ok":false,"kind":"unconfigured","error":"nenhuma conta"}"#);
        assert_eq!(read(&reply), Mailbox::Sample);
    }

    #[test]
    fn a_helper_the_host_could_not_find_shows_the_sample() {
        let missing = Outcome::Failed {
            kind: exact_runner::FailureKind::NotFound,
            message: "path:pmail-ews".into(),
        };
        assert_eq!(read(&missing), Mailbox::Sample);
    }

    /// The host's refusal of a run while another holds the room (`admit_one_shot` in Exact's host executor).
    fn crowded() -> Outcome {
        Outcome::Failed {
            kind: exact_runner::FailureKind::Refused,
            message: "90004628 one-shot child process bytes requested (67371924 in use, maximum 67108864)".into(),
        }
    }

    #[test]
    fn a_run_the_host_refused_is_a_failure_not_the_sample() {
        assert!(matches!(read(&crowded()), Mailbox::Failed(_)));
    }

    #[test]
    fn a_run_refused_while_another_runs_can_be_asked_again() {
        assert!(busy(&crowded()));
    }

    #[test]
    fn a_run_outside_the_grant_is_not_asked_again() {
        let denied = Outcome::Failed {
            kind: exact_runner::FailureKind::Refused,
            message: "process.spawn path:pmail-ews is not granted".into(),
        };
        assert!(!busy(&denied));
    }

    fn ran_with(stdout: &str, extra: &Json) -> Outcome {
        let mut body = json!({ "stdout": exact_runner::agent::base64(stdout.as_bytes()), "stderr": "", "code": 1 });
        body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        Outcome::Response(Response {
            status: 200,
            headers: Vec::new(),
            body: body.to_string().into_bytes(),
        })
    }

    #[test]
    fn a_reply_cut_at_the_buffer_is_a_failure_not_the_sample() {
        let cut = ran_with(&ONE[..40], &json!({ "overflow": "stdout" }));
        assert!(matches!(read(&cut), Mailbox::Failed(_)));
    }

    #[test]
    fn a_helper_past_its_deadline_is_a_failure_not_the_sample() {
        let late = ran_with("", &json!({ "timedOut": true, "signal": "SIGTERM", "code": null }));
        assert!(matches!(read(&late), Mailbox::Failed(_)));
    }

    #[test]
    fn a_send_past_its_deadline_says_it_may_have_gone() {
        let late = ran_with("", &json!({ "timedOut": true, "signal": "SIGTERM", "code": null }));
        assert!(sent(&late).contains("Enviados"));
    }

    #[test]
    fn a_failing_account_says_why() {
        let reply = ran(r#"{"ok":false,"kind":"auth","error":"o servidor recusou o usuário ou a senha"}"#);
        assert_eq!(
            read(&reply),
            Mailbox::Failed("o servidor recusou o usuário ou a senha".into())
        );
    }

    #[test]
    fn a_sent_message_answers_empty() {
        assert_eq!(sent(&ran(r#"{"ok":true}"#)), "");
    }

    #[test]
    fn a_refused_send_answers_the_reason() {
        let reply = ran(r#"{"ok":false,"kind":"server","error":"Exchange: At least one recipient is not valid."}"#);
        assert_eq!(sent(&reply), "Exchange: At least one recipient is not valid.");
    }

    #[test]
    fn send_hands_the_draft_to_the_helper_on_stdin() {
        let request = send(&Draft {
            to: "ana@example.com",
            subject: "Oi",
            html: "<div>Olá</div>",
            respond: "",
            original: "",
        });
        let body: Json = serde_json::from_slice(&request.body).unwrap();
        let input = exact_runner::agent::unbase64(body["input"].as_str().unwrap()).unwrap();
        let draft: Json = serde_json::from_slice(&input).unwrap();
        assert_eq!(body["args"], json!(["send"]));
        assert_eq!(
            draft,
            json!({ "to": "ana@example.com", "subject": "Oi", "html": "<div>Olá</div>" })
        );
    }
}
