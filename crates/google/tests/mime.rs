//! Reading a Gmail message: what the list shows of it, its attachment, the page the reader shows and the file an
//! attachment opens as.

use imap_proto::types::{AttributeValue, Response};
use pmail_google::mime;

const PLAIN: &str = "From: =?UTF-8?Q?Ana_Gon=C3=A7alves?= <ana@example.com>\r\n\
To: bia@example.com\r\n\
Subject: =?UTF-8?Q?Reuni=C3=A3o_de_segunda?=\r\n\
Date: Sat, 12 Dec 2026 12:42:05 +0000\r\n\
Message-ID: <abc.123@example.com>\r\n\
Content-Type: text/plain; charset=utf-8\r\n\
\r\n\
Oi Bia,\r\n\r\n   a pauta   segue abaixo.\r\n";

#[test]
fn the_list_shows_the_senders_name_and_address() {
    let head = mime::head(PLAIN.as_bytes());

    assert_eq!(
        (head.from_name.as_str(), head.from_address.as_str()),
        ("Ana Gonçalves", "ana@example.com")
    );
}

#[test]
fn an_encoded_subject_is_decoded() {
    assert_eq!(mime::head(PLAIN.as_bytes()).subject, "Reunião de segunda");
}

#[test]
fn the_message_id_is_kept_without_brackets() {
    assert_eq!(
        mime::head(PLAIN.as_bytes()).message_id.as_deref(),
        Some("abc.123@example.com")
    );
}

#[test]
fn the_preview_runs_the_text_together() {
    assert_eq!(mime::head(PLAIN.as_bytes()).preview, "Oi Bia, a pauta segue abaixo.");
}

#[test]
fn an_html_only_message_previews_its_text() {
    let raw = "From: a@example.com\r\nSubject: x\r\nContent-Type: text/html\r\n\r\n<p>Ol&aacute; <b>mundo</b></p>";

    assert_eq!(mime::head(raw.as_bytes()).preview, "Olá mundo");
}

#[test]
fn a_message_cut_short_still_previews() {
    let cut = &PLAIN.as_bytes()[..PLAIN.len() - 12];

    assert!(mime::head(cut).preview.starts_with("Oi Bia"));
}

fn structure(text: &str) -> imap_proto::types::BodyStructure<'static> {
    let line = format!("* 1 FETCH (BODYSTRUCTURE {text})\r\n");
    let (_, response) = imap_proto::parser::parse_response(line.as_bytes()).unwrap();
    let Response::Fetch(_, values) = response else {
        panic!("not a FETCH: {line}");
    };
    values
        .into_iter()
        .find_map(|v| match v {
            AttributeValue::BodyStructure(s) => Some(s.into_owned()),
            _ => None,
        })
        .unwrap()
}

#[test]
fn a_pdf_attachment_is_named_with_its_size() {
    let s = structure(
        r#"(("TEXT" "PLAIN" ("CHARSET" "UTF-8") NIL NIL "7BIT" 5 1 NIL NIL NIL NIL)("APPLICATION" "PDF" ("NAME" "fatura.pdf") NIL NIL "BASE64" 387756 NIL ("ATTACHMENT" ("FILENAME" "fatura.pdf")) NIL NIL) "MIXED" ("BOUNDARY" "b") NIL NIL NIL)"#,
    );

    assert_eq!(mime::attachment(&s), Some(("fatura.pdf".into(), "284 KB".into())));
}

#[test]
fn an_inline_picture_is_not_an_attachment() {
    let s = structure(
        r#"(("TEXT" "HTML" ("CHARSET" "UTF-8") NIL NIL "7BIT" 50 2 NIL NIL NIL NIL)("IMAGE" "PNG" ("NAME" "logo.png") "<logo@01>" NIL "BASE64" 1000 NIL ("INLINE" ("FILENAME" "logo.png")) NIL NIL) "RELATED" ("BOUNDARY" "b") NIL NIL NIL)"#,
    );

    assert_eq!(mime::attachment(&s), None);
}

#[test]
fn an_encoded_attachment_name_is_decoded() {
    let s = structure(
        r#"(("TEXT" "PLAIN" NIL NIL NIL "7BIT" 5 1 NIL NIL NIL NIL)("APPLICATION" "PDF" ("NAME" "=?UTF-8?Q?relat=C3=B3rio.pdf?=") NIL NIL "BASE64" 400 NIL ("ATTACHMENT" ("FILENAME" "=?UTF-8?Q?relat=C3=B3rio.pdf?=")) NIL NIL) "MIXED" ("BOUNDARY" "b") NIL NIL NIL)"#,
    );

    assert_eq!(
        mime::attachment(&s).map(|(name, _)| name).as_deref(),
        Some("relatório.pdf")
    );
}

const RELATED: &str = "From: a@example.com\r\n\
Subject: logo\r\n\
Content-Type: multipart/related; boundary=\"b\"\r\n\
\r\n\
--b\r\n\
Content-Type: text/html; charset=utf-8\r\n\
\r\n\
<p>Veja <img src=\"cid:logo@01\"></p><script>alert(1)</script>\r\n\
--b\r\n\
Content-Type: image/png\r\n\
Content-ID: <logo@01>\r\n\
Content-Transfer-Encoding: base64\r\n\
Content-Disposition: inline; filename=\"logo.png\"\r\n\
\r\n\
iVBORw0KGgo=\r\n\
--b\r\n\
Content-Type: application/pdf; name=\"fatura.pdf\"\r\n\
Content-Transfer-Encoding: base64\r\n\
Content-Disposition: attachment; filename=\"fatura.pdf\"\r\n\
\r\n\
JVBERi0xLjQ=\r\n\
--b--\r\n";

#[test]
fn the_page_draws_inline_pictures_from_the_message() {
    assert!(mime::page(RELATED.as_bytes()).contains("data:image/png;base64,iVBORw0KGgo="));
}

#[test]
fn the_page_drops_scripts() {
    assert!(!mime::page(RELATED.as_bytes()).contains("alert(1)"));
}

#[test]
fn a_plain_message_reads_as_escaped_text() {
    let raw = "From: a@example.com\r\nSubject: x\r\n\r\nuse <b> for bold\r\n";

    assert!(mime::page(raw.as_bytes()).contains("use &lt;b&gt; for bold"));
}

#[test]
fn an_attachment_opens_as_its_decoded_bytes() {
    assert_eq!(
        mime::file(RELATED.as_bytes(), "fatura.pdf").as_deref(),
        Some(b"%PDF-1.4".as_slice())
    );
}

#[test]
fn a_flowed_text_keeps_its_spaces_in_the_preview() {
    let raw = "From: Google <no-reply@accounts.google.com>\r
Subject: Alerta\r
MIME-Version: 1.0\r
Content-Type: text/plain; charset=\"UTF-8\"; format=flowed; delsp=yes\r
Content-Transfer-Encoding: base64\r
\r
RXN0YSDDqSB1bWEgY8OzcGlhIGRlIHVtIGF2aXNvIGRlIHNlZ3VyYW7Dp2EgZW52aWFkbyBwYXJh\r
DQpvdXRyYSBjb250YS4NCg==\r
";

    assert_eq!(
        mime::head(raw.as_bytes()).preview,
        "Esta é uma cópia de um aviso de segurança enviado para outra conta."
    );
}

#[test]
fn an_answer_goes_to_the_reply_to_address() {
    let raw = PLAIN.replace(
        "To: bia@example.com\r\n",
        "To: bia@example.com\r\nReply-To: lista@example.com\r\n",
    );

    assert_eq!(mime::head(raw.as_bytes()).reply_to, "lista@example.com");
}

#[test]
fn the_head_keeps_the_recipients() {
    assert_eq!(mime::head(PLAIN.as_bytes()).to, "bia@example.com");
}
