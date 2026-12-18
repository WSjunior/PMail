//! What the list shows of a place's messages: the inbox's category tabs, the collapsed groups, the search and the
//! sections, Spark's way (a raised Priority block, then Today, Yesterday and Earlier).

use pmail_core::{Category, Group, Message, Placement, Section};

use crate::source::Place;

/// The list's view of the messages it holds, with no drawing.
#[derive(Debug, Clone)]
pub struct Inbox {
    pub messages: Vec<Message>,
    pub groups: Vec<Group>,
    pub place: Place,
    pub category: Category,
    pub query: String,
    pub unread_only: bool,
    pub expanded: Vec<String>,
}

/// One collapsed group and the messages it holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bundle {
    pub group: Group,
    pub messages: Vec<Message>,
}

/// The list top to bottom.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct View {
    pub priority: Vec<Message>,
    /// Groups placed before Today's messages, and after them.
    pub first_groups: Vec<Bundle>,
    pub today: Vec<Message>,
    pub later_groups: Vec<Bundle>,
    pub yesterday: Vec<Message>,
    pub earlier: Vec<Message>,
}

impl View {
    /// The messages in the order the arrow keys walk them, the open groups' messages included.
    #[must_use]
    pub fn order(&self, expanded: &[String]) -> Vec<&Message> {
        fn open<'a>(bundles: &'a [Bundle], expanded: &[String]) -> Vec<&'a Message> {
            bundles
                .iter()
                .filter(|b| expanded.contains(&b.group.id))
                .flat_map(|b| b.messages.iter())
                .collect()
        }
        let mut order: Vec<&Message> = self.priority.iter().collect();
        order.extend(open(&self.first_groups, expanded));
        order.extend(self.today.iter());
        order.extend(open(&self.later_groups, expanded));
        order.extend(self.yesterday.iter());
        order.extend(self.earlier.iter());
        order
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.priority.is_empty()
            && self.first_groups.is_empty()
            && self.today.is_empty()
            && self.later_groups.is_empty()
            && self.yesterday.is_empty()
            && self.earlier.is_empty()
    }
}

impl Inbox {
    #[must_use]
    pub fn new(groups: Vec<Group>) -> Self {
        Self {
            messages: Vec::new(),
            groups,
            place: Place::Inbox,
            category: Category::Primary,
            query: String::new(),
            unread_only: false,
            expanded: Vec::new(),
        }
    }

    #[must_use]
    pub fn searching(&self) -> bool {
        !self.query.trim().is_empty() || self.unread_only
    }

    /// The inbox shows its category tabs; every other place lists everything.
    #[must_use]
    pub fn tabs(&self) -> bool {
        self.place == Place::Inbox && !self.searching()
    }

    /// The list's title.
    #[must_use]
    pub fn title(&self, folder_name: Option<&str>) -> String {
        match &self.place {
            Place::Inbox => "Entrada".into(),
            Place::Vip => "VIPs".into(),
            Place::Flagged => "Sinalizados".into(),
            Place::Sent => "Enviados".into(),
            Place::Archive => "Arquivo".into(),
            Place::Trash => "Lixeira".into(),
            Place::Account(name) => name.clone(),
            Place::Folder(_) => folder_name.unwrap_or("Pasta").into(),
            Place::Calendar => "Calendário".into(),
            Place::Contacts => "Contatos".into(),
            Place::Admin => "Administração".into(),
        }
    }

    #[must_use]
    pub fn unread(&self) -> usize {
        self.messages.iter().filter(|m| m.unread).count()
    }

    /// The messages the list shows, sorted into its sections.
    #[must_use]
    pub fn view(&self) -> View {
        let searching = self.searching();
        let grouping = self.place == Place::Inbox && self.category == Category::Primary && !searching;
        let shown: Vec<&Message> = self
            .messages
            .iter()
            .filter(|m| {
                if searching {
                    matches(m, &self.query) && (!self.unread_only || m.unread)
                } else if self.place == Place::Inbox {
                    (self.category == Category::Primary && m.group.is_some()) || m.category == self.category
                } else {
                    true
                }
            })
            .collect();
        let loose = |section: Section| -> Vec<Message> {
            shown
                .iter()
                .filter(|m| m.section == section && !(grouping && m.group.is_some()))
                .map(|&m| m.clone())
                .collect()
        };
        let bundles = |placement: Placement| -> Vec<Bundle> {
            if !grouping {
                return Vec::new();
            }
            self.groups
                .iter()
                .filter(|g| g.placement == placement)
                .map(|g| Bundle {
                    group: g.clone(),
                    messages: shown
                        .iter()
                        .filter(|m| m.group.as_ref() == Some(&g.id))
                        .map(|&m| m.clone())
                        .collect(),
                })
                .filter(|b| !b.messages.is_empty())
                .collect()
        };
        View {
            priority: loose(Section::Priority),
            first_groups: bundles(Placement::BeforeToday),
            today: loose(Section::Today),
            later_groups: bundles(Placement::AfterToday),
            yesterday: loose(Section::Yesterday),
            earlier: loose(Section::Earlier),
        }
    }

    pub fn toggle_group(&mut self, id: &str) {
        if let Some(i) = self.expanded.iter().position(|g| g == id) {
            self.expanded.remove(i);
        } else {
            self.expanded.push(id.to_owned());
        }
    }

    /// Applies a change the person made to the held messages at once, before the server answers.
    pub fn set(&mut self, ids: &[String], change: impl Fn(&mut Message)) {
        self.messages
            .iter_mut()
            .filter(|m| ids.contains(&m.id))
            .for_each(change);
    }

    /// Takes messages out of the list (archived, deleted, moved).
    pub fn remove(&mut self, ids: &[String]) {
        self.messages.retain(|m| !ids.contains(&m.id));
    }
}

/// Case- and accent-blind, so "nao" finds "Não".
fn fold(text: &str) -> String {
    text.trim()
        .to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            c => c,
        })
        .collect()
}

/// Whether the subject, the sender or the preview holds `query`.
#[must_use]
pub fn matches(m: &Message, query: &str) -> bool {
    let q = fold(query);
    [&m.subject, &m.from.name, &m.from.address, &m.preview]
        .into_iter()
        .any(|text| fold(text).contains(&q))
}

/// The senders a group's chips name, at most three, each once.
#[must_use]
pub fn senders(messages: &[Message]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for m in messages {
        if !names.contains(&m.from.name) {
            names.push(m.from.name.clone());
        }
    }
    names.truncate(3);
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inbox() -> Inbox {
        let mut inbox = Inbox::new(crate::sample::groups());
        inbox.messages = crate::sample::inbox();
        inbox
    }

    #[test]
    fn the_primary_tab_bundles_notifications_and_newsletters() {
        let view = inbox().view();

        let groups: Vec<&str> = view
            .first_groups
            .iter()
            .chain(&view.later_groups)
            .map(|b| b.group.id.as_str())
            .collect();
        assert_eq!(groups, ["notifications", "newsletters"]);
    }

    #[test]
    fn a_bundled_message_is_not_also_loose() {
        let view = inbox().view();

        assert!(
            view.today
                .iter()
                .chain(&view.yesterday)
                .chain(&view.earlier)
                .all(|m| m.group.is_none())
        );
    }

    #[test]
    fn another_tab_lists_only_its_category() {
        let mut inbox = inbox();
        inbox.category = Category::Shopping;

        let view = inbox.view();

        assert!(view.order(&[]).iter().all(|m| m.category == Category::Shopping));
    }

    #[test]
    fn search_ignores_case_and_accents() {
        let mut inbox = inbox();
        inbox.query = "REUNIAO DE SEXTA".into();

        let subjects: Vec<String> = inbox.view().order(&[]).iter().map(|m| m.subject.clone()).collect();

        assert_eq!(subjects, ["Reunião de sexta mudou para 15h"]);
    }

    #[test]
    fn the_unread_filter_keeps_only_unread_mail() {
        let mut inbox = inbox();
        inbox.unread_only = true;

        assert!(inbox.view().order(&[]).iter().all(|m| m.unread));
    }

    #[test]
    fn an_open_group_puts_its_messages_in_the_arrow_order() {
        let inbox = inbox();
        let view = inbox.view();
        let closed = view.order(&[]).len();

        let open = view.order(&["notifications".into()]).len();

        assert!(open > closed);
    }
}
