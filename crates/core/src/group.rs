use crate::Message;

/// Messages the list folds into one row, such as notifications or newsletters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub id: String,
    pub title: String,
    pub placement: Placement,
}

/// Where a group's row goes relative to today's loose messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    BeforeToday,
    AfterToday,
}

impl Group {
    /// The group's messages, in the order given.
    pub fn members<'a>(&'a self, messages: &'a [Message]) -> impl Iterator<Item = &'a Message> {
        messages.iter().filter(|m| m.group.as_deref() == Some(self.id.as_str()))
    }

    /// The names of the group's senders, each once, in the order they first appear.
    #[must_use]
    pub fn senders(&self, messages: &[Message]) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        for m in self.members(messages) {
            if !names.contains(&m.from.name) {
                names.push(m.from.name.clone());
            }
        }
        names
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Category, Section, Sender};

    fn message(id: &str, sender: &str, group: Option<&str>) -> Message {
        Message {
            id: id.into(),
            from: Sender {
                name: sender.into(),
                address: format!("{id}@example.com"),
            },
            account: "Pessoal".into(),
            subject: String::new(),
            preview: String::new(),
            body: String::new(),
            time: String::new(),
            date: String::new(),
            received: 0,
            section: Section::Today,
            category: Category::Primary,
            group: group.map(Into::into),
            unread: false,
            vip: false,
            flagged: false,
            summary: None,
            replies: Vec::new(),
            attachment: None,
            reply_to: String::new(),
        }
    }

    #[test]
    fn senders_lists_each_name_of_the_group_once_in_first_seen_order() {
        let group = Group {
            id: "notifications".into(),
            title: "Notificações".into(),
            placement: Placement::BeforeToday,
        };
        let messages = [
            message("1", "GitHub", Some("notifications")),
            message("2", "Marina", None),
            message("3", "Agenda", Some("notifications")),
            message("4", "GitHub", Some("notifications")),
        ];

        assert_eq!(group.senders(&messages), ["GitHub", "Agenda"]);
    }
}
