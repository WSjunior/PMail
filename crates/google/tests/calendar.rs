use chrono::{FixedOffset, NaiveDate, NaiveDateTime};
use pmail_google::calendar::{self, Event, NewEvent};

fn brasilia() -> FixedOffset {
    FixedOffset::west_opt(3 * 3600).expect("offset")
}

fn at(day: u32, hour: u32, minute: u32) -> NaiveDateTime {
    NaiveDate::from_ymd_opt(2026, 12, day)
        .and_then(|d| d.and_hms_opt(hour, minute, 0))
        .expect("date")
}

#[test]
fn only_the_calendars_shown_in_google_are_read() {
    let json = r#"{"items":[
        {"id":"me@gmail.com","summary":"Waldir","primary":true},
        {"id":"pt.brazilian#holiday@group.v.calendar.google.com","selected":true},
        {"id":"hidden@group.calendar.google.com","selected":false}
    ]}"#;

    assert_eq!(
        calendar::calendars(json).expect("parsed"),
        vec!["me@gmail.com", "pt.brazilian#holiday@group.v.calendar.google.com"]
    );
}

#[test]
fn a_timed_event_is_read_in_local_time() {
    let json = r#"{"items":[{"id":"e1","summary":"Dentista","location":"Centro",
        "start":{"dateTime":"2026-12-14T13:00:00Z"},"end":{"dateTime":"2026-12-14T14:00:00Z"}}]}"#;

    assert_eq!(
        calendar::events("me@gmail.com", json, &brasilia()).expect("parsed"),
        vec![Event {
            id: "me@gmail.com|e1".into(),
            title: "Dentista".into(),
            start: at(14, 10, 0),
            end: at(14, 11, 0),
            location: "Centro".into(),
            all_day: false,
        }]
    );
}

#[test]
fn an_all_day_event_runs_midnight_to_its_end_date() {
    let json = r#"{"items":[{"id":"natal","summary":"Natal",
        "start":{"date":"2026-12-25"},"end":{"date":"2026-12-26"}}]}"#;
    let event = &calendar::events("feriados", json, &brasilia()).expect("parsed")[0];

    assert_eq!(
        (event.start, event.end, event.all_day),
        (at(25, 0, 0), at(26, 0, 0), true)
    );
}

#[test]
fn a_cancelled_event_is_left_out() {
    let json =
        r#"{"items":[{"id":"x","status":"cancelled","start":{"date":"2026-12-25"},"end":{"date":"2026-12-26"}}]}"#;

    assert_eq!(
        calendar::events("c", json, &brasilia()).expect("parsed"),
        [] as [pmail_google::calendar::Event; 0]
    );
}

#[test]
fn an_event_without_a_title_says_so() {
    let json = r#"{"items":[{"id":"x","start":{"date":"2026-12-25"},"end":{"date":"2026-12-26"}}]}"#;

    assert_eq!(
        calendar::events("c", json, &brasilia()).expect("parsed")[0].title,
        "(sem título)"
    );
}

#[test]
fn an_event_id_names_its_calendar() {
    assert_eq!(calendar::split_id("me@gmail.com|e1"), Some(("me@gmail.com", "e1")));
}

#[test]
fn a_new_timed_event_is_written_with_the_local_offset() {
    let new = NewEvent {
        title: "Dentista".into(),
        start: at(14, 10, 0),
        end: at(14, 11, 0),
        location: "Centro".into(),
        all_day: false,
        notes: "Levar exames".into(),
    };
    let json: serde_json::Value = serde_json::from_str(&calendar::body(&new, &brasilia())).expect("json");

    assert_eq!(
        json,
        serde_json::json!({
            "summary": "Dentista",
            "location": "Centro",
            "description": "Levar exames",
            "start": {"dateTime": "2026-12-14T10:00:00-03:00"},
            "end": {"dateTime": "2026-12-14T11:00:00-03:00"}
        })
    );
}

#[test]
fn a_new_all_day_event_is_written_as_dates() {
    let new = NewEvent {
        title: "Natal".into(),
        start: at(25, 0, 0),
        end: at(26, 0, 0),
        location: String::new(),
        all_day: true,
        notes: String::new(),
    };
    let json: serde_json::Value = serde_json::from_str(&calendar::body(&new, &brasilia())).expect("json");

    assert_eq!(
        (&json["start"], &json["end"]),
        (
            &serde_json::json!({"date": "2026-12-25"}),
            &serde_json::json!({"date": "2026-12-26"})
        )
    );
}
