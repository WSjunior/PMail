//! The `picture(path, type)` source: a pasted image read through storage comes back as a `data:` URL.

use exact_runner::{Answer, DataSource, Outcome, Store, Value};
use pmail_data::PMail;

fn args(path: &str, kind: &str) -> [Value; 2] {
    [path.into(), kind.into()]
}

fn store() -> Store {
    Store::new("", [])
}

fn now(answer: Answer) -> Option<String> {
    match answer {
        Answer::Now(value) => value.as_str().map(str::to_owned),
        Answer::Later(_) => None,
    }
}

#[test]
fn picture_without_a_path_answers_empty_now() {
    let answer = PMail.answer(&mut store(), "picture", &args("", "")).unwrap();
    assert_eq!(now(answer).as_deref(), Some(""));
}

#[test]
fn picture_of_an_unsupported_type_answers_empty_now() {
    let answer = PMail
        .answer(&mut store(), "picture", &args("doc:/1/a.gif", "image/gif"))
        .unwrap();
    assert_eq!(now(answer).as_deref(), Some(""));
}

#[test]
fn picture_of_a_png_asks_storage_for_the_file() {
    let answer = PMail
        .answer(&mut store(), "picture", &args("doc:/1/image.png", "image/png"))
        .unwrap();
    assert!(matches!(answer, Answer::Later(_)));
}

#[test]
fn picture_reply_becomes_a_data_url_of_the_type() {
    let reply = Outcome::Storage(br#"{"base64":"iVBORw=="}"#.to_vec());
    let answer = PMail
        .parse(&mut store(), "picture", &args("doc:/1/image.png", "image/png"), reply)
        .unwrap();
    assert_eq!(now(answer).as_deref(), Some("data:image/png;base64,iVBORw=="));
}

#[test]
fn picture_read_failure_answers_empty() {
    let reply = Outcome::Storage(br#"{"error":"ENOENT"}"#.to_vec());
    let answer = PMail
        .parse(&mut store(), "picture", &args("doc:/1/image.png", "image/png"), reply)
        .unwrap();
    assert_eq!(now(answer).as_deref(), Some(""));
}
