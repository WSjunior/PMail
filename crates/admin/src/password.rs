//! Passwords made for a reset or a new account: sixteen characters from every class Windows' complexity rule
//! counts, without the characters read alike (`0`/`O`, `1`/`l`/`I`) and without any part of the person's names,
//! which the rule refuses.

use ring::rand::{SecureRandom as _, SystemRandom};

const LENGTH: usize = 16;
const UPPER: &str = "ABCDEFGHJKLMNPQRSTUVWXYZ";
const LOWER: &str = "abcdefghijkmnopqrstuvwxyz";
const DIGITS: &str = "23456789";
const SYMBOLS: &str = "!@#$%*-_=+?";

/// A new password that holds none of the three-letter or longer parts of `names`.
#[must_use]
pub fn generate(names: &[&str]) -> String {
    let random = SystemRandom::new();
    let all: Vec<char> = [UPPER, LOWER, DIGITS, SYMBOLS].concat().chars().collect();
    loop {
        let mut bytes = [0u8; LENGTH];
        if random.fill(&mut bytes).is_err() {
            continue;
        }
        let password: String = bytes.iter().map(|b| all[usize::from(*b) % all.len()]).collect();
        if acceptable(&password, names) {
            return password;
        }
    }
}

/// Whether `password` has a character of every class and none of the parts of `names`.
#[must_use]
pub fn acceptable(password: &str, names: &[&str]) -> bool {
    let has = |set: &str| password.chars().any(|c| set.contains(c));
    let lower = password.to_lowercase();
    let holds_name = names
        .iter()
        .flat_map(|n| n.split(|c: char| !c.is_alphanumeric()))
        .filter(|part| part.chars().count() >= 3)
        .any(|part| lower.contains(&part.to_lowercase()));
    has(UPPER) && has(LOWER) && has(DIGITS) && has(SYMBOLS) && !holds_name
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_password_has_every_class_and_the_length() {
        let password = generate(&["ana.souza", "Ana Souza"]);
        assert_eq!(password.chars().count(), LENGTH);
        assert!(acceptable(&password, &["ana.souza"]));
    }

    #[test]
    fn a_password_with_part_of_a_name_is_refused() {
        assert!(!acceptable("Xx9!souzaQ", &["Ana Souza"]));
    }

    #[test]
    fn a_password_missing_a_class_is_refused() {
        assert!(!acceptable("abcdefgh2345!!!!", &[]));
    }
}
