//! Gmail's filters: what its lists mean and what creates one.

use pmail_core::{NewFilter, Terms};
use pmail_google::Error;
use pmail_google::filters::{answered, body, label_id, parse};
use serde_json::{Value, json};

const LABELS: &str = r#"{"labels":[
    {"id":"INBOX","name":"INBOX","type":"system"},
    {"id":"Label_7","name":"Trabalho/Avisos","type":"user"},
    {"id":"Label_9","name":"Jogos","type":"user"}
]}"#;

#[test]
fn a_filter_is_read_with_its_label_by_name_and_the_rest_in_words() {
    let filters = r#"{"filter":[
        {"id":"A1","criteria":{"from":"ci@x.com","hasAttachment":true},
         "action":{"addLabelIds":["Label_7","STARRED"],"removeLabelIds":["INBOX","UNREAD"]}},
        {"id":"A2","criteria":{"subject":"promo"},"action":{"addLabelIds":["Label_9"]}}
    ]}"#;

    let filters = parse(filters, LABELS).unwrap();

    assert_eq!(
        (filters[0].folder.as_str(), filters[0].keep),
        ("Trabalho/Avisos", false)
    );
    assert_eq!(filters[0].when.from, ["ci@x.com"]);
    assert_eq!(
        filters[0].also,
        ["hasAttachment=true", "marcador=STARRED", "tira=UNREAD"]
    );
    assert_eq!((filters[1].folder.as_str(), filters[1].keep), ("Jogos", true));
}

#[test]
fn an_account_with_no_filter_answers_none() {
    assert_eq!(parse("{}", LABELS).unwrap(), []);
}

#[test]
fn a_new_filter_takes_the_mail_out_of_the_inbox_unless_kept() {
    let words = |words: &[&str]| words.iter().map(|&w| w.to_owned()).collect::<Vec<_>>();
    let mut new = NewFilter {
        when: Terms {
            from: words(&["a@x.com", "b.com"]),
            to: Vec::new(),
            subject: words(&["nota fiscal"]),
        },
        unless: Terms {
            from: words(&["chefe@x.com"]),
            to: Vec::new(),
            subject: words(&["urgente", "vencida"]),
        },
        ..NewFilter::default()
    };

    let moved: Value = serde_json::from_str(&body(&new, "Label_7")).unwrap();
    new.keep = true;
    let kept: Value = serde_json::from_str(&body(&new, "Label_7")).unwrap();

    assert_eq!(
        moved,
        json!({
            "criteria": {
                "from": r#""a@x.com" OR "b.com""#,
                "subject": r#""nota fiscal""#,
                "negatedQuery": r#"from:("chefe@x.com") OR subject:("urgente" OR "vencida")"#,
            },
            "action": {"addLabelIds": ["Label_7"], "removeLabelIds": ["INBOX"]},
        })
    );
    assert_eq!(kept["action"]["removeLabelIds"], json!([]));
}

#[test]
fn a_label_is_found_by_its_whole_name_among_the_persons_own() {
    assert_eq!(label_id(LABELS, "Trabalho/Avisos").unwrap(), "Label_7");
    assert!(label_id(LABELS, "Avisos").is_err());
    assert!(label_id(LABELS, "INBOX").is_err());
}

#[test]
fn a_refusal_tells_an_old_sign_in_from_googles_own_reason() {
    let old = r#"{"error":{"code":403,"message":"Request had insufficient authentication scopes.","details":[{"reason":"ACCESS_TOKEN_SCOPE_INSUFFICIENT"}]}}"#;
    let off =
        r#"{"error":{"code":403,"message":"Gmail API has not been used in project 1 before or it is disabled."}}"#;

    assert!(matches!(answered(403, old.into()), Err(Error::Scope(_))));
    assert!(matches!(answered(403, off.into()), Err(Error::Gmail(why)) if why.contains("disabled")));
}
