//! Several accounts as one mailbox, as Thunderbird's unified folders show them: the inbox, Sent, the archive and the
//! trash merge every account's mail by arrival, and each account's own folders sit under a heading with its name.
//!
//! Every id that leaves here carries its account's place in front, `n:`, so a message, folder or event goes back to
//! the account it came from. A move stays within one account, as Thunderbird's does across IMAP and Exchange.

use std::sync::Arc;

use chrono::NaiveDateTime;
use pmail_core::Message;

use crate::source::{Act, Draft, Event, Failure, Folder, Listing, Mailbox, NewEvent, Place};

pub struct Combined {
    parts: Vec<Arc<dyn Mailbox>>,
}

impl Combined {
    #[must_use]
    pub fn new(parts: Vec<Arc<dyn Mailbox>>) -> Self {
        Self { parts }
    }

    /// The account an id came from, and the id as that account knows it.
    fn split<'a>(&'a self, id: &'a str) -> Result<(usize, &'a dyn Mailbox, &'a str), Failure> {
        let (n, rest) = id.split_once(':').ok_or_else(|| format!("id sem conta: {id}"))?;
        let n: usize = n.parse().map_err(|_| format!("id sem conta: {id}"))?;
        let part = self.parts.get(n).ok_or_else(|| format!("conta inexistente: {id}"))?;
        Ok((n, part.as_ref(), rest))
    }

    /// The account named in the sidebar, else the first.
    fn named(&self, name: &str) -> Option<usize> {
        self.parts.iter().position(|p| p.accounts().iter().any(|a| a == name))
    }

    /// Asks every account at once, each on its own thread: one slow server does not hold up the others. The answers
    /// come back in the accounts' order.
    fn each<T: Send>(&self, ask: impl Fn(usize, &dyn Mailbox) -> T + Sync) -> Vec<T> {
        std::thread::scope(|scope| {
            let asked: Vec<_> = self
                .parts
                .iter()
                .enumerate()
                .map(|(n, part)| {
                    let ask = &ask;
                    scope.spawn(move || ask(n, part.as_ref()))
                })
                .collect();
            asked
                .into_iter()
                .map(|t| t.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)))
                .collect()
        })
    }

    /// Every account's answer, with `None` for one that failed: an account that is down leaves the others to read,
    /// and only when none answers is it an error.
    fn answered<T>(answers: Vec<Result<T, Failure>>) -> Result<Vec<Option<T>>, Failure> {
        if let Some(Err(first)) = answers.first()
            && answers.iter().all(Result::is_err)
        {
            return Err(first.clone());
        }
        Ok(answers.into_iter().map(Result::ok).collect())
    }

    fn mark(n: usize, mut m: Message) -> Message {
        m.id = format!("{n}:{}", m.id);
        if let Some(a) = &mut m.attachment {
            a.id = format!("{n}:{}", a.id);
        }
        m
    }
}

impl Mailbox for Combined {
    fn accounts(&self) -> Vec<String> {
        self.parts.iter().flat_map(|p| p.accounts()).collect()
    }

    fn live(&self) -> bool {
        self.parts.iter().any(|p| p.live())
    }

    fn folders(&self) -> Result<Vec<Folder>, Failure> {
        let answers = Self::answered(self.each(|_, part| part.folders()))?;
        let mut all = Vec::new();
        for ((n, part), folders) in self.parts.iter().enumerate().zip(answers) {
            all.push(Folder {
                id: format!("{n}:"),
                name: part.accounts().join(", "),
                depth: 0,
                unread: 0,
            });
            all.extend(folders.unwrap_or_default().into_iter().map(|f| Folder {
                id: format!("{n}:{}", f.id),
                depth: f.depth + 1,
                ..f
            }));
        }
        Ok(all)
    }

    fn list(&self, place: &Place, limit: u32) -> Result<Listing, Failure> {
        let one = |n: usize, place: &Place| -> Result<Listing, Failure> {
            let listing = self.parts[n].list(place, limit)?;
            Ok(Listing {
                messages: listing.messages.into_iter().map(|m| Self::mark(n, m)).collect(),
                more: listing.more,
            })
        };
        match place {
            Place::Account(name) => match self.named(name) {
                Some(n) => one(n, place),
                None => Ok(Listing::default()),
            },
            Place::Folder(id) => {
                let (n, _, rest) = self.split(id)?;
                if rest.is_empty() {
                    one(n, &Place::Inbox)
                } else {
                    one(n, &Place::Folder(rest.to_owned()))
                }
            }
            Place::Calendar => Ok(Listing::default()),
            _ => {
                let mut merged = Listing::default();
                for listing in Self::answered(self.each(|n, _| one(n, place)))?.into_iter().flatten() {
                    merged.more |= listing.more;
                    merged.messages.extend(listing.messages);
                }
                merged.messages.sort_by_key(|m| std::cmp::Reverse(m.received));
                Ok(merged)
            }
        }
    }

    fn body(&self, id: &str) -> Result<String, Failure> {
        let (_, part, rest) = self.split(id)?;
        part.body(rest)
    }

    fn attachment(&self, id: &str) -> Result<Vec<u8>, Failure> {
        let (_, part, rest) = self.split(id)?;
        part.attachment(rest)
    }

    fn act(&self, act: &Act, ids: &[String]) -> Result<Vec<String>, Failure> {
        let (target, inner) = match act {
            Act::Move(folder) => {
                let (n, _, rest) = self.split(folder)?;
                (Some(n), Act::Move(rest.to_owned()))
            }
            other => (None, other.clone()),
        };
        let split = ids
            .iter()
            .map(|id| self.split(id).map(|(n, _, rest)| (n, rest.to_owned())))
            .collect::<Result<Vec<_>, _>>()?;
        if let Some(t) = target
            && split.iter().any(|(n, _)| *n != t)
        {
            return Err("Não dá para mover mensagens de uma conta para a pasta de outra.".into());
        }
        // Every account is asked even when one fails, so the others' messages are not left half done.
        let mut after = vec![String::new(); ids.len()];
        let mut failure = None;
        for (n, part) in self.parts.iter().enumerate() {
            let (at, own): (Vec<usize>, Vec<String>) = split
                .iter()
                .enumerate()
                .filter(|(_, (m, _))| *m == n)
                .map(|(i, (_, rest))| (i, rest.clone()))
                .unzip();
            if own.is_empty() {
                continue;
            }
            match part.act(&inner, &own) {
                Ok(done) => {
                    for (i, id) in at.into_iter().zip(done) {
                        after[i] = format!("{n}:{id}");
                    }
                }
                Err(e) => {
                    failure.get_or_insert(e);
                }
            }
        }
        match failure {
            Some(e) if after.iter().any(|id| !id.is_empty()) => {
                Err(format!("{e} As mensagens das outras contas foram alteradas."))
            }
            Some(e) => Err(e),
            None => Ok(after),
        }
    }

    /// An answer goes from the account of the message it answers; a new message from the first account.
    fn send(&self, draft: &Draft) -> Result<(), Failure> {
        let mut draft = draft.clone();
        let n = match draft.answers.take() {
            Some((id, how)) => {
                let (n, _, rest) = self.split(&id)?;
                draft.answers = Some((rest.to_owned(), how));
                n
            }
            None => 0,
        };
        self.parts[n].send(&draft)
    }

    fn events(&self, from: NaiveDateTime, to: NaiveDateTime) -> Result<Vec<Event>, Failure> {
        let mut all = Vec::new();
        let answers = Self::answered(self.each(|_, part| part.events(from, to)))?;
        for (n, events) in answers.into_iter().enumerate() {
            all.extend(events.unwrap_or_default().into_iter().map(|e| Event {
                id: format!("{n}:{}", e.id),
                ..e
            }));
        }
        all.sort_by_key(|e| e.start);
        Ok(all)
    }

    /// New events go to the first account's calendar.
    fn create_event(&self, event: &NewEvent) -> Result<String, Failure> {
        self.parts[0].create_event(event).map(|id| format!("0:{id}"))
    }

    fn delete_event(&self, id: &str) -> Result<(), Failure> {
        let (_, part, rest) = self.split(id)?;
        part.delete_event(rest)
    }

    /// A folder at the very top goes to the first account; under an account's heading, to that account.
    fn folder_new(&self, parent: Option<&str>, name: &str) -> Result<String, Failure> {
        let (n, inner) = match parent {
            Some(parent) => {
                let (n, _, rest) = self.split(parent)?;
                (n, (!rest.is_empty()).then_some(rest))
            }
            None => (0, None),
        };
        self.parts[n].folder_new(inner, name).map(|id| format!("{n}:{id}"))
    }

    fn folder_rename(&self, id: &str, name: &str) -> Result<(), Failure> {
        let (_, part, rest) = self.split(id)?;
        if rest.is_empty() {
            return Err("O nome da conta muda em Configurações da conta.".into());
        }
        part.folder_rename(rest, name)
    }

    fn folder_delete(&self, id: &str) -> Result<(), Failure> {
        let (_, part, rest) = self.split(id)?;
        if rest.is_empty() {
            return Err("Uma conta sai em Configurações do servidor.".into());
        }
        part.folder_delete(rest)
    }
}
