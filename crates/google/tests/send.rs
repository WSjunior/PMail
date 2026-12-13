use chrono::FixedOffset;
use mail_parser::{AddressList, MessageParser};
use pmail_google::send::{self, Outgoing, Respond};

const ORIGINAL: &str = "Message-ID: <orig@x>\r
References: <older@x>\r
From: Ana Souza <ana@example.com>\r
To: Waldir <me@gmail.com>, Bia <bia@example.com>\r
Cc: Caio <caio@example.com>\r
Date: Sun, 13 Dec 2026 12:30:00 +0000\r
Subject: Fatura\r
MIME-Version: 1.0\r
Content-Type: multipart/mixed; boundary=\"b\"\r
\r
--b\r
Content-Type: text/html; charset=utf-8\r
\r
<html><head><style>p{}</style></head><body><p>Segue a fatura.</p></body></html>\r
--b\r
Content-Type: application/pdf; name=\"fatura.pdf\"\r
Content-Disposition: attachment; filename=\"fatura.pdf\"\r
Content-Transfer-Encoding: base64\r
\r
JVBERi0=\r
--b--\r
";

fn brasilia() -> FixedOffset {
    FixedOffset::west_opt(3 * 3600).expect("offset")
}

fn out<'a>(to: &'a str, html: &'a str) -> Outgoing<'a> {
    Outgoing {
        to,
        cc: "",
        subject: "Re: Fatura",
        html,
    }
}

fn sent(answers: Option<Respond>, outgoing: &Outgoing<'_>) -> Vec<u8> {
    send::compose(
        "me@gmail.com",
        outgoing,
        answers.map(|how| (how, ORIGINAL.as_bytes())),
        brasilia(),
    )
    .expect("composed")
    .formatted()
}

fn addresses(list: Option<AddressList<'_>>) -> Vec<String> {
    list.map_or_default(|l| l.mailboxes().filter_map(|a| a.address()).map(str::to_owned).collect())
}

#[test]
fn a_new_message_goes_from_the_account_to_every_address_typed() {
    let raw = sent(None, &out("a@x.com, b@y.com", "<p>Oi</p>"));
    let m = MessageParser::new().parse(&raw).expect("parsed");

    assert_eq!(
        (addresses(m.from()), addresses(m.to())),
        (
            vec!["me@gmail.com".to_owned()],
            vec!["a@x.com".to_owned(), "b@y.com".to_owned()]
        )
    );
}

#[test]
fn the_sender_goes_with_the_persons_name() {
    let raw = send::compose(
        "Waldir Junior <me@gmail.com>",
        &out("a@x.com", "<p>Oi</p>"),
        None,
        brasilia(),
    )
    .expect("composed")
    .formatted();
    let m = MessageParser::new().parse(&raw).expect("parsed");

    assert_eq!(
        m.from().and_then(|l| l.first()).and_then(|f| f.name()),
        Some("Waldir Junior")
    );
}

#[test]
fn a_reply_to_all_leaves_out_the_account_even_with_its_name() {
    let raw = send::compose(
        "Waldir <me@gmail.com>",
        &out("ana@example.com", "<p>Oi</p>"),
        Some((Respond::ReplyAll, ORIGINAL.as_bytes())),
        brasilia(),
    )
    .expect("composed")
    .formatted();
    let m = MessageParser::new().parse(&raw).expect("parsed");

    assert!(!addresses(m.to()).contains(&"me@gmail.com".to_owned()));
}

#[test]
fn an_address_that_does_not_parse_is_refused() {
    let refused = send::compose("me@gmail.com", &out("não é endereço", "<p>Oi</p>"), None, brasilia());

    assert!(refused.is_err());
}

#[test]
fn a_reply_threads_on_the_original() {
    let raw = sent(Some(Respond::Reply), &out("ana@example.com", "<p>Oi Ana</p>"));
    let m = MessageParser::new().parse(&raw).expect("parsed");

    assert_eq!(
        (
            m.in_reply_to().and_then(|l| l.first()),
            m.references().map(|l| l.iter().collect::<Vec<_>>())
        ),
        (Some("orig@x"), Some(vec!["older@x", "orig@x"]))
    );
}

#[test]
fn a_reply_quotes_the_original_under_what_was_typed() {
    let raw = sent(Some(Respond::Reply), &out("ana@example.com", "<p>Oi Ana</p>"));
    let m = MessageParser::new().parse(&raw).expect("parsed");
    let html = m.body_html(0).expect("html").into_owned();

    let typed = html.find("Oi Ana").expect("typed");
    let cite = html
        .find("Em 13/12/2026 09:30, Ana Souza escreveu:")
        .expect("cite line");
    let quoted = html
        .find("<blockquote type=\"cite\"><p>Segue a fatura.</p></blockquote>")
        .expect("quote");
    assert!(typed < cite && cite < quoted, "{html}");
}

#[test]
fn a_reply_to_all_adds_the_others_but_not_the_account() {
    let raw = sent(Some(Respond::ReplyAll), &out("ana@example.com", "<p>Oi</p>"));
    let m = MessageParser::new().parse(&raw).expect("parsed");

    assert_eq!(
        (addresses(m.to()), addresses(m.cc())),
        (
            vec!["ana@example.com".to_owned(), "bia@example.com".to_owned()],
            vec!["caio@example.com".to_owned()]
        )
    );
}

#[test]
fn a_plain_reply_goes_only_to_who_was_typed() {
    let raw = sent(Some(Respond::Reply), &out("ana@example.com", "<p>Oi</p>"));
    let m = MessageParser::new().parse(&raw).expect("parsed");

    assert_eq!(
        (addresses(m.to()), addresses(m.cc())),
        (vec!["ana@example.com".to_owned()], vec![])
    );
}

#[test]
fn a_forward_carries_the_originals_attachments() {
    let raw = sent(Some(Respond::Forward), &out("bob@z.com", "<p>Veja</p>"));
    let m = MessageParser::new().parse(&raw).expect("parsed");
    let files: Vec<(String, Vec<u8>)> = m
        .attachments()
        .map(|a| (a.attachment_name().unwrap_or_default().to_owned(), a.decoded().to_vec()))
        .collect();

    assert_eq!(files, vec![("fatura.pdf".to_owned(), b"%PDF-".to_vec())]);
}

#[test]
fn a_forward_heads_the_original_with_its_fields() {
    let raw = sent(Some(Respond::Forward), &out("bob@z.com", "<p>Veja</p>"));
    let m = MessageParser::new().parse(&raw).expect("parsed");
    let html = m.body_html(0).expect("html").into_owned();

    for line in [
        "-------- Mensagem encaminhada --------",
        "Assunto: Fatura",
        "Data: 13/12/2026 09:30",
        "De: Ana Souza &lt;ana@example.com&gt;",
        "Segue a fatura.",
    ] {
        assert!(html.contains(line), "{line} missing from {html}");
    }
}

#[test]
fn a_reply_to_a_message_without_references_chains_its_in_reply_to() {
    let original = ORIGINAL.replace("References: <older@x>", "In-Reply-To: <older@x>");
    let raw = send::compose(
        "me@gmail.com",
        &out("ana@example.com", "<p>Oi</p>"),
        Some((Respond::Reply, original.as_bytes())),
        brasilia(),
    )
    .expect("composed")
    .formatted();
    let m = MessageParser::new().parse(&raw).expect("parsed");

    assert_eq!(
        m.references().map(|l| l.iter().collect::<Vec<_>>()),
        Some(vec!["older@x", "orig@x"])
    );
}

#[test]
fn a_forward_heads_the_original_with_its_cc() {
    let raw = sent(Some(Respond::Forward), &out("bob@z.com", "<p>Veja</p>"));
    let m = MessageParser::new().parse(&raw).expect("parsed");

    assert!(
        m.body_html(0)
            .expect("html")
            .contains("Cc: Caio &lt;caio@example.com&gt;")
    );
}
