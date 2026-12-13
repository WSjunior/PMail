//! The recipients line as the person types or pastes it.

use pmail_core::mail::addresses;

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
