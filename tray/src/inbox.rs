//! What the tray makes of each look at the inbox: which messages are new since the last one, how many are unread,
//! and the notifications to send. Pure: the poller feeds it what the server answered.

use std::collections::HashSet;

/// How many of the inbox's newest messages each look reads.
pub const NEWEST: u32 = 25;

/// Above this many new messages at once, one summary notification replaces one per message.
pub const SUMMARY_ABOVE: usize = 3;

/// How many characters of a message's preview its notification shows.
const PREVIEW_CHARS: usize = 140;

/// One inbox message, as the tray needs it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Message {
    pub id: String,
    /// The sender's name, else the address, else empty.
    pub sender: String,
    pub subject: String,
    pub preview: String,
    pub unread: bool,
}

impl From<pmail_ews::soap::Item> for Message {
    fn from(item: pmail_ews::soap::Item) -> Self {
        let sender = if item.from_name.trim().is_empty() {
            item.from_address
        } else {
            item.from_name
        };
        Self {
            id: item.id,
            sender,
            subject: item.subject,
            preview: item.preview,
            unread: item.unread,
        }
    }
}

/// The messages already seen, so each look tells the new ones.
#[derive(Debug, Default)]
pub struct Watch {
    /// `None` until the first look, which only records what is there.
    known: Option<HashSet<String>>,
}

impl Watch {
    /// Records `messages` and answers those that are unread and were not seen before. The first look answers none:
    /// the mail already in the inbox when the tray starts is not news.
    pub fn observe(&mut self, messages: &[Message]) -> Vec<Message> {
        let Some(known) = &mut self.known else {
            self.known = Some(messages.iter().map(|m| m.id.clone()).collect());
            return Vec::new();
        };
        // `insert` is true for an id not seen before; every id is recorded, read or not.
        messages
            .iter()
            .filter(|m| known.insert(m.id.clone()) && m.unread)
            .cloned()
            .collect()
    }
}

/// How many of `messages` are unread.
#[must_use]
pub fn unread(messages: &[Message]) -> usize {
    messages.iter().filter(|m| m.unread).count()
}

/// A desktop notification's title and body, plain text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub title: String,
    pub body: String,
}

/// The notifications for `new` messages: one each, or a single summary when there are more than [`SUMMARY_ABOVE`].
#[must_use]
pub fn notices(new: &[Message]) -> Vec<Notice> {
    if new.len() > SUMMARY_ABOVE {
        return vec![summary(new)];
    }
    new.iter().map(notice).collect()
}

/// A message's notification: the sender, then the subject and a line of the preview.
fn notice(message: &Message) -> Notice {
    let title = non_empty(&message.sender)
        .unwrap_or("Remetente desconhecido")
        .to_owned();
    let subject = non_empty(&message.subject).unwrap_or("(sem assunto)");
    let preview = one_line(&message.preview, PREVIEW_CHARS);
    let body = if preview.is_empty() {
        subject.to_owned()
    } else {
        format!("{subject}\n{preview}")
    };
    Notice { title, body }
}

/// One notification for many messages: how many, and the first senders.
fn summary(new: &[Message]) -> Notice {
    const NAMED: usize = 3;
    let mut senders: Vec<&str> = Vec::new();
    for sender in new.iter().filter_map(|m| non_empty(&m.sender)) {
        if !senders.contains(&sender) {
            senders.push(sender);
        }
    }
    let named = senders.iter().take(NAMED).copied().collect::<Vec<_>>().join(", ");
    let body = match senders.len().saturating_sub(NAMED) {
        _ if senders.is_empty() => String::new(),
        0 => format!("De {named}"),
        more => format!("De {named} e mais {more}"),
    };
    Notice {
        title: format!("{} novas mensagens", new.len()),
        body,
    }
}

fn non_empty(text: &str) -> Option<&str> {
    Some(text.trim()).filter(|t| !t.is_empty())
}

/// `text` on one line, its runs of whitespace as single spaces, cut to `max` characters with an ellipsis.
fn one_line(text: &str, max: usize) -> String {
    let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if words.chars().count() <= max {
        return words;
    }
    let mut cut: String = words.chars().take(max - 1).collect();
    cut.truncate(cut.trim_end().len());
    cut.push('…');
    cut
}

#[cfg(test)]
mod tests {
    use super::*;

    const NO_MESSAGES: [Message; 0] = [];
    const NO_NOTICES: [Notice; 0] = [];

    fn message(id: &str, unread: bool) -> Message {
        Message {
            id: id.to_owned(),
            sender: format!("Remetente {id}"),
            subject: format!("Assunto {id}"),
            preview: format!("Prévia {id}"),
            unread,
        }
    }

    fn ids(messages: &[Message]) -> Vec<&str> {
        messages.iter().map(|m| m.id.as_str()).collect()
    }

    #[test]
    fn the_first_look_records_a_baseline_and_announces_nothing() {
        let mut watch = Watch::default();
        assert_eq!(watch.observe(&[message("a", true), message("b", true)]), NO_MESSAGES);
        assert_eq!(
            ids(&watch.observe(&[message("c", true), message("a", true), message("b", true)])),
            ["c"]
        );
    }

    #[test]
    fn a_later_look_announces_only_unread_messages_not_seen_before() {
        let mut watch = Watch::default();
        watch.observe(&[message("a", true)]);
        let new = watch.observe(&[
            message("d", true),
            message("c", false),
            message("b", true),
            message("a", true),
        ]);
        assert_eq!(ids(&new), ["d", "b"]);
    }

    #[test]
    fn a_message_is_announced_once() {
        let mut watch = Watch::default();
        watch.observe(&[]);
        assert_eq!(ids(&watch.observe(&[message("a", true)])), ["a"]);
        assert_eq!(watch.observe(&[message("a", true)]), NO_MESSAGES);
    }

    #[test]
    fn a_message_seen_read_is_not_announced_when_it_turns_unread() {
        let mut watch = Watch::default();
        watch.observe(&[]);
        watch.observe(&[message("a", false)]);
        assert_eq!(watch.observe(&[message("a", true)]), NO_MESSAGES);
    }

    #[test]
    fn an_empty_first_look_is_still_the_baseline() {
        let mut watch = Watch::default();
        assert_eq!(watch.observe(&[]), NO_MESSAGES);
        assert_eq!(ids(&watch.observe(&[message("a", true)])), ["a"]);
    }

    #[test]
    fn unread_counts_the_unread_messages() {
        assert_eq!(
            unread(&[message("a", true), message("b", false), message("c", true)]),
            2
        );
        assert_eq!(unread(&[]), 0);
    }

    #[test]
    fn up_to_three_new_messages_get_one_notification_each() {
        let new = [message("a", true), message("b", true), message("c", true)];
        let notices = notices(&new);
        assert_eq!(notices.len(), 3);
        assert_eq!(
            notices[0],
            Notice {
                title: "Remetente a".into(),
                body: "Assunto a\nPrévia a".into()
            }
        );
    }

    #[test]
    fn more_than_three_new_messages_get_one_summary() {
        let new: Vec<Message> = ["a", "b", "c", "d", "e"].iter().map(|id| message(id, true)).collect();
        assert_eq!(
            notices(&new),
            [Notice {
                title: "5 novas mensagens".into(),
                body: "De Remetente a, Remetente b, Remetente c e mais 2".into()
            }]
        );
    }

    #[test]
    fn the_summary_names_each_sender_once() {
        let mut new: Vec<Message> = ["a", "b", "c", "d"].iter().map(|id| message(id, true)).collect();
        for m in &mut new {
            m.sender = "Ana".into();
        }
        assert_eq!(notices(&new)[0].body, "De Ana");
    }

    #[test]
    fn no_new_messages_send_no_notification() {
        assert_eq!(notices(&[]), NO_NOTICES);
    }

    #[test]
    fn a_message_without_sender_or_subject_says_so() {
        let m = Message {
            id: "a".into(),
            unread: true,
            ..Message::default()
        };
        assert_eq!(
            notices(&[m]),
            [Notice {
                title: "Remetente desconhecido".into(),
                body: "(sem assunto)".into()
            }]
        );
    }

    #[test]
    fn the_preview_is_one_short_line() {
        let mut m = message("a", true);
        m.preview = format!("Primeira   linha\n\nsegunda {}", "x".repeat(200));
        let body = &notices(&[m])[0].body;
        let preview = body.lines().nth(1).unwrap_or_default();
        assert!(preview.starts_with("Primeira linha segunda x"), "{preview}");
        assert_eq!(preview.chars().count(), PREVIEW_CHARS);
        assert!(preview.ends_with('…'), "{preview}");
        assert_eq!(body.lines().count(), 2);
    }

    #[test]
    fn the_sender_falls_back_to_the_address() {
        let item = pmail_ews::soap::Item {
            id: "x".into(),
            from_name: " ".into(),
            from_address: "ana@exemplo.com.br".into(),
            unread: true,
            ..pmail_ews::soap::Item::default()
        };
        assert_eq!(Message::from(item).sender, "ana@exemplo.com.br");
    }
}
