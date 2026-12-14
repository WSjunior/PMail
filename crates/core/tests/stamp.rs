//! When a message arrived, as the list and the open message write it, in the person's time zone.

use chrono::{DateTime, FixedOffset, TimeZone};
use pmail_core::Section;
use pmail_core::mail::{Stamp, stamp};

/// Brasília, three hours behind UTC.
fn brt() -> FixedOffset {
    FixedOffset::west_opt(3 * 3600).unwrap()
}

fn now() -> DateTime<FixedOffset> {
    brt().with_ymd_and_hms(2026, 12, 12, 10, 0, 0).unwrap()
}

#[test]
fn a_message_from_today_shows_its_local_time() {
    assert_eq!(
        stamp("2026-12-12T12:42:05Z", &now()),
        Stamp {
            time: "09:42".into(),
            date: "12/12/2026 · 09:42".into(),
            day: Section::Today
        }
    );
}

#[test]
fn utc_midnight_still_counts_as_yesterday_in_brasilia() {
    let s = stamp("2026-12-12T01:10:00Z", &now());
    assert_eq!((s.time.as_str(), s.day), ("22:10", Section::Yesterday));
}

#[test]
fn an_older_message_shows_day_and_month() {
    let s = stamp("2026-12-01T15:00:00Z", &now());
    assert_eq!(
        s,
        Stamp {
            time: "01/12".into(),
            date: "01/12/2026 · 12:00".into(),
            day: Section::Earlier
        }
    );
}

#[test]
fn an_unreadable_time_is_earlier_with_no_text() {
    assert_eq!(
        stamp("ontem", &now()),
        Stamp {
            time: String::new(),
            date: String::new(),
            day: Section::Earlier
        }
    );
}

#[test]
fn a_message_from_a_clock_ahead_counts_as_today() {
    let s = stamp("2026-12-13T15:00:00Z", &now());
    assert_eq!((s.time.as_str(), s.day), ("12:00", Section::Today));
}
