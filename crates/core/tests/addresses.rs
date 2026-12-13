//! The recipients line as the person types or pastes it.

use pmail_core::mail::{addresses, line, named};

#[test]
fn commas_and_semicolons_separate_addresses() {
    assert_eq!(
        addresses("ana@x.com, bia@y.com; cris@z.com"),
        ["ana@x.com", "bia@y.com", "cris@z.com"]
    );
}

#[test]
fn a_named_address_keeps_only_the_address() {
    assert_eq!(addresses("Ana Souza <ana@x.com>"), ["ana@x.com"]);
}

#[test]
fn a_comma_inside_a_quoted_name_does_not_split_it() {
    assert_eq!(
        addresses("\"Silva, Ana\" <ana@x.com>, bia@y.com"),
        ["ana@x.com", "bia@y.com"]
    );
}

#[test]
fn empty_parts_are_dropped() {
    assert_eq!(addresses(" , ana@x.com;; "), ["ana@x.com"]);
}

#[test]
fn a_named_recipient_keeps_its_name_apart() {
    assert_eq!(
        pmail_core::mail::named("\"Silva, Ana\" <ana@x.com>, bia@y.com"),
        [
            ("Silva, Ana".to_owned(), "ana@x.com".to_owned()),
            (String::new(), "bia@y.com".to_owned())
        ]
    );
}

#[test]
fn a_name_with_a_comma_is_quoted_and_reads_back_whole() {
    let written = line("Silva, Ana", "ana@x.com");

    assert_eq!(
        (written.as_str(), named(&format!("{written}, bia@y.com"))),
        (
            "\"Silva, Ana\" <ana@x.com>",
            vec![
                ("Silva, Ana".to_owned(), "ana@x.com".to_owned()),
                (String::new(), "bia@y.com".to_owned())
            ]
        )
    );
}

#[test]
fn a_plain_name_is_written_without_quotes() {
    assert_eq!(line(" Ana Souza ", "ana@x.com"), "Ana Souza <ana@x.com>");
}

#[test]
fn without_a_name_the_line_is_the_address() {
    assert_eq!(
        (line(" ", "ana@x.com"), line("ana@x.com", "ana@x.com")),
        ("ana@x.com".to_owned(), "ana@x.com".to_owned())
    );
}
