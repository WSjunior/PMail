//! One look at the inbox, turned into what changes on the desktop: the icon's status and the notifications. A failure
//! is announced once per kind until a look succeeds again, so a server that stays down does not flood the desktop.

use crate::inbox::{self, Message, Notice, Watch};
use crate::status::Status;
use std::collections::HashSet;

/// What a look changes.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    /// The icon's new status; `None` keeps the current one (a failed look says nothing about the inbox).
    pub status: Option<Status>,
    pub notices: Vec<Notice>,
}

/// The state kept between looks.
#[derive(Debug, Default)]
pub struct Cycle {
    watch: Watch,
    /// The kinds of failure already announced since the last look that worked.
    announced: HashSet<&'static str>,
}

impl Cycle {
    /// Takes what a look at the inbox found, or why it failed.
    pub fn step(&mut self, look: Result<Vec<Message>, pmail_ews::Error>) -> Outcome {
        match look {
            Ok(messages) => {
                self.announced.clear();
                let new = self.watch.observe(&messages);
                Outcome {
                    status: Some(Status::Unread(inbox::unread(&messages))),
                    notices: inbox::notices(&new),
                }
            }
            Err(pmail_ews::Error::Unconfigured(_)) => {
                // An account that shows up later may be another one: its mail starts from a new baseline.
                *self = Self::default();
                Outcome {
                    status: Some(Status::Unconfigured),
                    notices: Vec::new(),
                }
            }
            Err(error) => {
                let notices = if self.announced.insert(error.kind()) {
                    vec![Notice {
                        title: "PMail não conseguiu verificar os e-mails".to_owned(),
                        body: error.to_string(),
                    }]
                } else {
                    Vec::new()
                };
                Outcome { status: None, notices }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pmail_ews::Error;

    const NO_NOTICES: [Notice; 0] = [];

    fn unread(id: &str) -> Message {
        Message {
            id: id.into(),
            sender: "Ana".into(),
            subject: "Oi".into(),
            unread: true,
            ..Message::default()
        }
    }

    #[test]
    fn a_look_sets_the_unread_count_and_the_first_one_notifies_nothing() {
        let mut cycle = Cycle::default();
        assert_eq!(
            cycle.step(Ok(vec![unread("a"), unread("b")])),
            Outcome {
                status: Some(Status::Unread(2)),
                notices: vec![]
            }
        );
        let next = cycle.step(Ok(vec![unread("c"), unread("a"), unread("b")]));
        assert_eq!(next.status, Some(Status::Unread(3)));
        assert_eq!(next.notices.len(), 1);
    }

    #[test]
    fn no_account_shows_it_and_notifies_nothing() {
        let mut cycle = Cycle::default();
        assert_eq!(
            cycle.step(Err(Error::Unconfigured("/x".into()))),
            Outcome {
                status: Some(Status::Unconfigured),
                notices: vec![]
            }
        );
        assert_eq!(cycle.step(Err(Error::Unconfigured("/x".into()))).notices, NO_NOTICES);
    }

    #[test]
    fn an_account_that_appears_starts_from_a_new_baseline() {
        let mut cycle = Cycle::default();
        cycle.step(Ok(vec![]));
        cycle.step(Err(Error::Unconfigured("/x".into())));
        assert_eq!(cycle.step(Ok(vec![unread("a")])).notices, NO_NOTICES);
    }

    #[test]
    fn a_failure_is_announced_once_per_kind_until_a_look_works() {
        let mut cycle = Cycle::default();
        let first = cycle.step(Err(Error::Http("sem rota".into())));
        assert_eq!(first.status, None);
        assert_eq!(
            first.notices,
            [Notice {
                title: "PMail não conseguiu verificar os e-mails".into(),
                body: "rede: sem rota".into()
            }]
        );
        assert_eq!(cycle.step(Err(Error::Http("outra".into()))).notices, NO_NOTICES);
        assert_eq!(cycle.step(Err(Error::Auth)).notices.len(), 1);
        assert_eq!(cycle.step(Err(Error::Auth)).notices, NO_NOTICES);

        cycle.step(Ok(vec![]));
        assert_eq!(cycle.step(Err(Error::Http("de novo".into()))).notices.len(), 1);
    }

    #[test]
    fn a_failure_does_not_lose_the_baseline() {
        let mut cycle = Cycle::default();
        cycle.step(Ok(vec![unread("a")]));
        cycle.step(Err(Error::Http("caiu".into())));
        let back = cycle.step(Ok(vec![unread("b"), unread("a")]));
        assert_eq!(back.notices.len(), 1);
        assert_eq!(back.notices[0].title, "Ana");
    }
}
