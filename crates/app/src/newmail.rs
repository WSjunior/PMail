//! What reaches the desktop when mail arrives: the notifications for the inbox messages the sync kept since the last
//! look. Pure: the watch in [`crate::desktop`] feeds it what the store answered.

use pmail_store::MessageRow;

/// Above this many new messages at once, one summary notification replaces one per message.
pub const SUMMARY_ABOVE: usize = 3;

/// How many characters of a message's preview its notification shows.
const PREVIEW_CHARS: usize = 140;

/// How long before PMail started a message may have arrived and still be news: a new account's first sync, or a
/// folder synced again from the start, keeps old unread mail too, and that is not announced.
pub const FRESH_SECONDS: i64 = 30 * 60;

/// A desktop notification's title and body, plain text, and the message a click opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub title: String,
    pub body: String,
    /// The message the notification is about; none for a summary of several.
    pub message: Option<i64>,
}

/// The notifications for `arrived` messages received at or after `since` (Unix seconds): one each, or a single
/// summary when there are more than [`SUMMARY_ABOVE`].
#[must_use]
pub fn notices(arrived: &[MessageRow], since: i64) -> Vec<Notice> {
    let news: Vec<&MessageRow> = arrived.iter().filter(|m| m.received >= since).collect();
    if news.len() > SUMMARY_ABOVE {
        return vec![summary(&news)];
    }
    news.into_iter().map(notice).collect()
}

/// The sender as a notification names it: the name, else the address.
fn sender(message: &MessageRow) -> Option<&str> {
    non_empty(&message.from_name).or_else(|| non_empty(&message.from_address))
}

/// A message's notification: the sender, then the subject and a line of the preview.
fn notice(message: &MessageRow) -> Notice {
    let title = sender(message).unwrap_or("Remetente desconhecido").to_owned();
    let subject = non_empty(&message.subject).unwrap_or("(sem assunto)");
    let preview = one_line(&message.preview, PREVIEW_CHARS);
    let body = if preview.is_empty() {
        subject.to_owned()
    } else {
        format!("{subject}\n{preview}")
    };
    Notice {
        title,
        body,
        message: Some(message.id),
    }
}

/// One notification for many messages: how many, and the first senders.
fn summary(news: &[&MessageRow]) -> Notice {
    const NAMED: usize = 3;
    let mut senders: Vec<&str> = Vec::new();
    for name in news.iter().filter_map(|m| sender(m)) {
        if !senders.contains(&name) {
            senders.push(name);
        }
    }
    let named = senders.iter().take(NAMED).copied().collect::<Vec<_>>().join(", ");
    let body = match senders.len().saturating_sub(NAMED) {
        _ if senders.is_empty() => String::new(),
        0 => format!("De {named}"),
        more => format!("De {named} e mais {more}"),
    };
    Notice {
        title: format!("{} novas mensagens", news.len()),
        body,
        message: None,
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

/// The icon's tooltip for `unread` inbox messages.
#[must_use]
pub fn tooltip(unread: u64) -> String {
    match unread {
        0 => "PMail".to_owned(),
        1 => "PMail — 1 não lida".to_owned(),
        n => format!("PMail — {n} não lidas"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NO_NOTICES: [Notice; 0] = [];

    fn message(id: i64) -> MessageRow {
        MessageRow {
            id,
            from_name: format!("Remetente {id}"),
            subject: format!("Assunto {id}"),
            preview: format!("Prévia {id}"),
            received: 100,
            unread: true,
            ..MessageRow::default()
        }
    }

    #[test]
    fn up_to_three_new_messages_get_one_notification_each() {
        let notices = notices(&[message(1), message(2), message(3)], 0);
        assert_eq!(notices.len(), 3);
        assert_eq!(
            notices[0],
            Notice {
                title: "Remetente 1".into(),
                body: "Assunto 1\nPrévia 1".into(),
                message: Some(1),
            }
        );
    }

    #[test]
    fn more_than_three_new_messages_get_one_summary() {
        let new: Vec<MessageRow> = (1..=5).map(message).collect();
        assert_eq!(
            notices(&new, 0),
            [Notice {
                title: "5 novas mensagens".into(),
                body: "De Remetente 1, Remetente 2, Remetente 3 e mais 2".into(),
                message: None,
            }]
        );
    }

    #[test]
    fn the_summary_names_each_sender_once() {
        let mut new: Vec<MessageRow> = (1..=4).map(message).collect();
        for m in &mut new {
            m.from_name = "Ana".into();
        }
        assert_eq!(notices(&new, 0)[0].body, "De Ana");
    }

    #[test]
    fn no_new_messages_send_no_notification() {
        assert_eq!(notices(&[], 0), NO_NOTICES);
    }

    #[test]
    fn mail_received_before_the_watch_began_is_not_news() {
        let mut old = message(1);
        old.received = 10;
        assert_eq!(notices(&[old, message(2)], 50).len(), 1);
    }

    #[test]
    fn a_message_without_sender_or_subject_says_so() {
        let m = MessageRow {
            id: 7,
            ..MessageRow::default()
        };
        assert_eq!(
            notices(&[m], 0),
            [Notice {
                title: "Remetente desconhecido".into(),
                body: "(sem assunto)".into(),
                message: Some(7),
            }]
        );
    }

    #[test]
    fn the_preview_is_one_short_line() {
        let mut m = message(1);
        m.preview = format!("Primeira   linha\n\nsegunda {}", "x".repeat(200));
        let body = &notices(&[m], 0)[0].body;
        let preview = body.lines().nth(1).unwrap_or_default();
        assert!(preview.starts_with("Primeira linha segunda x"), "{preview}");
        assert_eq!(preview.chars().count(), PREVIEW_CHARS);
        assert!(preview.ends_with('…'), "{preview}");
        assert_eq!(body.lines().count(), 2);
    }

    #[test]
    fn the_sender_falls_back_to_the_address() {
        let m = MessageRow {
            id: 1,
            from_name: " ".into(),
            from_address: "ana@exemplo.com.br".into(),
            ..MessageRow::default()
        };
        assert_eq!(notices(&[m], 0)[0].title, "ana@exemplo.com.br");
    }

    #[test]
    fn the_tooltip_names_the_app_and_the_unread_count() {
        assert_eq!(tooltip(0), "PMail");
        assert_eq!(tooltip(1), "PMail — 1 não lida");
        assert_eq!(tooltip(3), "PMail — 3 não lidas");
    }
}
