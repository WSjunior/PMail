//! Phone numbers as an address book labels them, and when two ways of writing one are the same number.

use serde::{Deserialize, Serialize};

/// A number and the label it is under, in the server's word (`MobilePhone`).
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(default)]
pub struct Phone {
    pub label: String,
    pub number: String,
}

/// A number a contact has more than once: the entry that stays and the ones that go.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Repeat {
    pub kept: Phone,
    pub gone: Vec<Phone>,
}

/// A contact's numbers, and the ones a cleaning would take.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ContactPhones {
    pub id: String,
    pub name: String,
    pub phones: Vec<Phone>,
    pub repeats: Vec<Repeat>,
}

/// What two spellings of one number share: `+`, the country, the area and the number, read as dialled in Brazil
/// (`+55`, the trunk `0` and a carrier's code may be left out), then the extension. A number without its area, or too
/// short to have one, is only equal to itself; so is a mobile without its ninth digit. None when there is no digit.
#[must_use]
pub fn key(number: &str) -> Option<String> {
    let number = number.trim();
    let end = number
        .find(|c: char| c.is_alphabetic() || matches!(c, '*' | '#' | ',' | ';' | '/'))
        .unwrap_or(number.len());
    let (base, rest) = number.split_at(end);
    let digits: String = base.chars().filter(char::is_ascii_digit).collect();
    let rest: String = rest.to_lowercase().split_whitespace().collect();
    if digits.is_empty() {
        return rest.contains(|c: char| c.is_ascii_digit()).then_some(rest);
    }
    let abroad = if base.contains('+') {
        Some(digits.as_str())
    } else {
        digits.strip_prefix("00")
    };
    let whole = match (abroad, digits.len()) {
        // `+55 (0)62…` keeps a trunk zero nobody dials.
        (Some(full), _) => match full.strip_prefix("550") {
            Some(national) if matches!(national.len(), 10 | 11) => format!("+55{national}"),
            _ => format!("+{full}"),
        },
        (None, 12 | 13) if digits.starts_with("55") => format!("+{digits}"),
        (None, 11 | 12) if digits.starts_with('0') => format!("+55{}", &digits[1..]),
        (None, 13 | 14) if digits.starts_with('0') => format!("+55{}", &digits[3..]),
        (None, 10 | 11) => format!("+55{digits}"),
        _ => digits,
    };
    Some(whole + &rest)
}

/// The end two numbers share when one lacks the area or the ninth digit: worth a person's look, never the same for
/// sure.
#[must_use]
pub fn tail(number: &str) -> Option<String> {
    let digits: Vec<char> = number.chars().filter(char::is_ascii_digit).collect();
    (digits.len() >= 8).then(|| digits[digits.len() - 8..].iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_is_the_same_however_it_is_dialled() {
        for spelling in [
            "+55 62 99999-0000",
            "(62) 99999-0000",
            "062 99999 0000",
            "0 15 62 99999-0000",
            "5562999990000",
            "0055 62 99999-0000",
            "+55 (0)62 99999-0000",
            "(62)\u{a0}99999-0000",
        ] {
            assert_eq!(key(spelling).as_deref(), Some("+5562999990000"), "{spelling}");
        }
        assert_eq!(key("(55) 3333-0000"), key("+55 55 3333-0000"));
    }

    #[test]
    fn what_may_be_another_number_is_not_the_same() {
        let whole = key("+55 62 99999-0000");
        for other in [
            "99999-0000",
            "(62) 9999-0000",
            "(64) 99999-0000",
            "+1 62 99999-0000",
            "(62) 99999-0000 ramal 12",
        ] {
            assert_ne!(key(other), whole, "{other}");
        }
        assert_ne!(key("(62) 3333-0000 r. 12"), key("(62) 3333-0000 r. 13"));
        assert_ne!(key("*144"), key("144"));
        assert_eq!(key("sem número"), None);
    }
}
