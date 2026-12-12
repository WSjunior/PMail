//! The mail model as the view's shapes, with what only the screen needs: avatar initials and colours, and each
//! group's icon and tint.

use pmail_core::Placement;

use crate::shapes::{Group, Message};

/// Avatar gradients, picked by the sender's address so a sender keeps its colour.
const TINTS: [(&str, &str); 8] = [
    ("#5ab0ff", "#2f6bff"),
    ("#38bdf8", "#0369a1"),
    ("#34d399", "#0f9f78"),
    ("#ff8a65", "#e8505b"),
    ("#fb923c", "#ea580c"),
    ("#2dd4bf", "#0d9488"),
    ("#f472b6", "#db2777"),
    ("#64748b", "#1e293b"),
];

pub fn messages(messages: &[pmail_core::Message]) -> Vec<Message> {
    messages.iter().map(message).collect()
}

/// Each group with the senders of its messages as chips.
pub fn groups(groups: &[pmail_core::Group], messages: &[pmail_core::Message]) -> Vec<Group> {
    groups
        .iter()
        .map(|g| {
            let (icon, tint, ink) = group_look(&g.id);
            Group {
                id: g.id.clone(),
                title: g.title.clone(),
                chips: g.senders(messages),
                icon: icon.into(),
                tint: tint.into(),
                ink: ink.into(),
                first: g.placement == Placement::BeforeToday,
            }
        })
        .collect()
}

fn message(m: &pmail_core::Message) -> Message {
    let (tint_from, tint_to) = tint(&m.from.address);
    let (attachment, attachment_size) = m
        .attachment
        .as_ref()
        .map_or_else(Default::default, |a| (a.name.clone(), a.size.clone()));
    Message {
        id: m.id.clone(),
        from_name: m.from.name.clone(),
        from_address: m.from.address.clone(),
        initials: initials(&m.from.name),
        tint_from: tint_from.into(),
        tint_to: tint_to.into(),
        subject: m.subject.clone(),
        preview: m.preview.clone(),
        time: m.time.clone(),
        date: m.date.clone(),
        unread: m.unread,
        section: m.section.key().into(),
        account: m.account.clone(),
        category: m.category.key().into(),
        group: m.group.clone().unwrap_or_default(),
        vip: m.vip,
        flagged: m.flagged,
        body: m.body.clone(),
        summary: m.summary.clone().unwrap_or_default(),
        replies: m.replies.clone(),
        attachment,
        attachment_size,
    }
}

/// The first letter of the first two words, upper case: "Banco Exemplo" is "BE", "GitHub" is "G".
fn initials(name: &str) -> String {
    name.split_whitespace()
        .take(2)
        .filter_map(|word| word.chars().next())
        .flat_map(char::to_uppercase)
        .collect()
}

fn tint(address: &str) -> (&'static str, &'static str) {
    TINTS[fnv1a(address) as usize % TINTS.len()]
}

/// 32-bit FNV-1a: stable across runs and platforms, unlike the standard library's hasher.
fn fnv1a(text: &str) -> u32 {
    text.bytes()
        .fold(0x811c_9dc5, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193))
}

/// Icon, tile tint and icon ink for a group's row.
fn group_look(id: &str) -> (&'static str, &'static str, &'static str) {
    match id {
        "notifications" => ("bell", "#e0edff", "#1d4ed8"),
        "newsletters" => ("news", "#fff4e5", "#d97706"),
        _ => ("folder", "#eef2f7", "#475569"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initials_take_the_first_letter_of_the_first_two_words() {
        assert_eq!(initials("Banco Exemplo"), "BE");
        assert_eq!(initials("This Week in Rust"), "TW");
        assert_eq!(initials("GitHub"), "G");
        assert_eq!(initials("mãe"), "M");
    }

    #[test]
    fn fnv1a_matches_the_published_test_vectors() {
        assert_eq!(fnv1a(""), 0x811c_9dc5);
        assert_eq!(fnv1a("a"), 0xe40c_292c);
        assert_eq!(fnv1a("foobar"), 0xbf9c_f968);
    }

    #[test]
    fn a_sender_gets_the_tint_its_address_hashes_to() {
        assert_eq!(tint("marina@estudiocosta.com.br"), ("#38bdf8", "#0369a1"));
    }
}
