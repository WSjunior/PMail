//! Every account as one [`Mailbox`] read from the local store: the lists, folders, pages kept and search come from
//! the database at once, whatever the network; what changes something goes to the account's server first
//! ([`Remote`]), then into the store, and what moves, deletes or sends messages wakes the account's sync.
//!
//! Ids the window gets are the store's: a message's row id, a folder's row id, `a<id>` for an account's heading,
//! `<account>:<id>` for an event, a filter or a server's contact and `<message>#<n>` for a message's n-th attachment.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, PoisonError};

use chrono::{DateTime, Local, NaiveDateTime, Utc};
use pmail_core::sync::Role;
use pmail_core::{Attachment, Category, Message, Sender};
use pmail_store::{Account, FolderRow, MessageRow, Query, Store};

use crate::engine::Engine;
use crate::remote::{Answering, Moves, Remote};
use crate::source::{
    Act, ContactPhones, Draft, Event, Failure, Filter, Folder, FolderUse, Identity, Listing, Mailbox, NewEvent,
    NewFilter, Place, Repeat, Respond, say,
};

pub struct Stored {
    engine: Arc<Engine>,
}

impl Stored {
    #[must_use]
    pub fn new(engine: Arc<Engine>) -> Self {
        Self { engine }
    }

    fn store(&self) -> &Store {
        self.engine.store()
    }

    fn accounts_kept(&self) -> Vec<Account> {
        self.store().accounts().unwrap_or_default()
    }

    /// The account's server; without one, why it did not open.
    fn remote(&self, account_id: i64) -> Result<Arc<dyn Remote>, Failure> {
        self.engine.remote(account_id).ok_or_else(|| {
            self.engine
                .status(account_id)
                .error
                .unwrap_or_else(|| "A conta ainda está abrindo; tente de novo.".to_owned())
        })
    }

    fn row(&self, id: &str) -> Result<MessageRow, Failure> {
        let id: i64 = id.parse().map_err(|_| format!("mensagem inválida: {id}"))?;
        self.store().message(id).map_err(say)
    }

    fn folder_row(&self, id: i64) -> Result<FolderRow, Failure> {
        self.store().folder(id).map_err(say)
    }

    /// The account a place lists, when it lists one account's mail.
    fn query(&self, place: &Place) -> Result<Option<Query>, Failure> {
        Ok(Some(match place {
            Place::Inbox | Place::Vip | Place::Flagged => Query::Role(Role::Inbox),
            Place::Sent => Query::Role(Role::Sent),
            Place::Archive => Query::Role(Role::Archive),
            Place::Trash => Query::Role(Role::Trash),
            Place::Account(name) => match self.accounts_kept().iter().find(|a| &a.name == name) {
                Some(a) => Query::AccountRole(a.id, Role::Inbox),
                None => return Ok(None),
            },
            Place::Folder(id) => match id.strip_prefix('a') {
                Some(account) => Query::AccountRole(
                    account.parse().map_err(|_| format!("conta inválida: {id}"))?,
                    Role::Inbox,
                ),
                None => Query::Folder(id.parse().map_err(|_| format!("pasta inválida: {id}"))?),
            },
            Place::Calendar | Place::Contacts | Place::Admin => return Ok(None),
        }))
    }

    /// The window's message for a row, in `now`'s day.
    fn message_of(row: MessageRow, accounts: &HashMap<i64, Account>, now: &DateTime<Local>) -> Message {
        let received = DateTime::<Utc>::from_timestamp(row.received, 0).unwrap_or_default();
        let stamp = pmail_core::mail::stamp(&received.to_rfc3339(), now);
        let account = accounts.get(&row.account_id);
        let own = account.is_some_and(|a| a.email.eq_ignore_ascii_case(&row.from_address));
        // An answer to what the account sent goes to its recipients, as Thunderbird's reply does.
        let reply_to = if own { row.to.clone() } else { row.reply_to.clone() };
        Message {
            id: row.id.to_string(),
            from: Sender {
                name: if row.from_name.is_empty() {
                    row.from_address.clone()
                } else {
                    row.from_name
                },
                address: row.from_address,
            },
            account: account.map_or_else(String::new, |a| a.name.clone()),
            subject: row.subject,
            preview: pmail_core::mail::tidy(&row.preview),
            body: String::new(),
            time: stamp.time,
            date: stamp.date,
            received: row.received,
            section: stamp.day,
            category: Category::Primary,
            group: None,
            unread: row.unread,
            vip: false,
            flagged: row.flagged,
            summary: None,
            replies: Vec::new(),
            attachment: (!row.attachment_name.is_empty()).then(|| Attachment {
                id: format!("{}#0", row.id),
                name: row.attachment_name,
                size: row.attachment_size,
            }),
            reply_to,
        }
    }

    fn messages(&self, rows: Vec<MessageRow>, place: &Place) -> Vec<Message> {
        let accounts: HashMap<i64, Account> = self.accounts_kept().into_iter().map(|a| (a.id, a)).collect();
        let now = Local::now();
        rows.into_iter()
            .map(|row| Self::message_of(row, &accounts, &now))
            .filter(|m| place.shows(m))
            .collect()
    }

    /// The page kept for a message, fetched from its server first when it is not kept yet.
    fn opened(&self, row: &MessageRow) -> Result<pmail_store::Opened, Failure> {
        if let Some(opened) = self.store().body(row.id).map_err(say)? {
            return Ok(opened);
        }
        let folder = self.folder_row(row.folder_id)?;
        let opened = self.remote(row.account_id)?.open(&folder, row)?;
        self.store().put_body(row.id, &opened).map_err(say)?;
        Ok(opened)
    }

    /// The folder an act takes messages of `account` to.
    fn destination(&self, act: &Act, account: &Account) -> Result<Option<FolderRow>, Failure> {
        let by_role = |role| self.store().folder_by_role(account.id, role).map_err(say);
        match act {
            Act::Archive => Ok(by_role(Role::Archive)?.or(by_role(Role::All)?)),
            Act::Trash => by_role(Role::Trash),
            Act::ToInbox => by_role(Role::Inbox),
            Act::ToSent => by_role(Role::Sent),
            Act::Move(id) => {
                let folder = self.folder_row(id.parse().map_err(|_| format!("pasta inválida: {id}"))?)?;
                if folder.account_id != account.id {
                    return Err("Não dá para mover mensagens de uma conta para a pasta de outra.".into());
                }
                Ok(Some(folder))
            }
            Act::Read | Act::Unread | Act::Flag | Act::Unflag | Act::Delete => Ok(None),
        }
    }

    /// Acts on the messages of one folder; their ids afterwards.
    fn act_in(&self, act: &Act, folder: &FolderRow, rows: &[MessageRow]) -> Result<Vec<String>, Failure> {
        let account = self.store().account(folder.account_id).map_err(say)?;
        // Thunderbird's "remove at once" turns the trash into a delete.
        let act = match act {
            Act::Trash if account.delete_now || folder.role == Some(Role::Trash) => Act::Delete,
            other => other.clone(),
        };
        let to = self.destination(&act, &account)?;
        let remote = self.remote(account.id)?;
        let remote_ids: Vec<String> = rows.iter().map(|r| r.remote_id.clone()).collect();
        // The act and its write take the account's turn, so a batch the sync fetched before the act is not written
        // over it afterwards.
        let turn = self.engine.turn(account.id);
        let held = turn.lock().unwrap_or_else(PoisonError::into_inner);
        let after = remote.act(
            &act,
            &Moves {
                from: folder,
                to: to.as_ref(),
            },
            &remote_ids,
        )?;
        let ids: Vec<i64> = rows.iter().map(|r| r.id).collect();
        let store = self.store();
        if let Some((unread, flagged)) = flags(&act) {
            store.set_flags(&ids, unread, flagged).map_err(say)?;
            // The store now holds what the server does: a sync would bring nothing.
            return Ok(ids.iter().map(ToString::to_string).collect());
        }
        let out = if act == Act::Delete {
            store.remove_messages(&ids).map_err(say)?;
            vec![String::new(); ids.len()]
        } else {
            let mut out = Vec::with_capacity(ids.len());
            for (n, id) in ids.iter().enumerate() {
                let new = after.get(n).map_or("", String::as_str);
                match &to {
                    Some(target) if !new.is_empty() && target.id != folder.id => {
                        out.push(store.move_message(*id, target.id, new).map_err(say)?.to_string());
                    }
                    _ => {
                        store.remove_messages(&[*id]).map_err(say)?;
                        out.push(String::new());
                    }
                }
            }
            out
        };
        drop(held);
        self.engine.wake(account.id);
        Ok(out)
    }

    fn account_named(&self, name: &str) -> Result<Account, Failure> {
        self.accounts_kept()
            .into_iter()
            .find(|a| a.name == name)
            .ok_or_else(|| format!("conta não encontrada: {name}"))
    }

    /// The account and folder a folder id names: `a<id>` is the account's top.
    fn folder_target(&self, id: &str) -> Result<(i64, Option<FolderRow>), Failure> {
        if let Some(account) = id.strip_prefix('a') {
            return Ok((account.parse().map_err(|_| format!("conta inválida: {id}"))?, None));
        }
        let folder = self.folder_row(id.parse().map_err(|_| format!("pasta inválida: {id}"))?)?;
        Ok((folder.account_id, Some(folder)))
    }

    /// Lists an account's folders again from its server, so a folder made, renamed or deleted shows at once.
    fn refolder(&self, account_id: i64) -> Result<(), Failure> {
        let folders = self.remote(account_id)?.folders()?;
        self.store().replace_folders(account_id, &folders).map_err(say)
    }
}

/// A reply to all's Cc: what was typed, then the original's other recipients, without `own` and without repeats, as
/// the server's compose adds them when it has the original.
fn others(draft: &Draft, own: &str, opened: &pmail_store::Opened) -> String {
    let mut taken: Vec<String> = pmail_core::mail::named(&format!("{},{}", draft.to, draft.cc))
        .into_iter()
        .map(|(_, address)| address.to_lowercase())
        .collect();
    taken.push(own.to_lowercase());
    let mut cc: Vec<String> = (!draft.cc.trim().is_empty())
        .then(|| draft.cc.trim().to_owned())
        .into_iter()
        .collect();
    for (name, address) in pmail_core::mail::named(&format!("{},{}", opened.to, opened.cc)) {
        if !taken.contains(&address.to_lowercase()) {
            taken.push(address.to_lowercase());
            cc.push(pmail_core::mail::line(&name, &address));
        }
    }
    cc.join(", ")
}

/// What was typed with the original below it, as Thunderbird puts it in a plain-text message: quoted under "Em
/// <data>, <nome> escreveu:" for a reply, headed by its fields for a forward.
fn below(typed: &str, original: &MessageRow, opened: &pmail_store::Opened, how: Respond) -> String {
    let date = DateTime::<Utc>::from_timestamp(original.received, 0)
        .map_or_default(|d| d.with_timezone(&Local).format("%d/%m/%Y %H:%M").to_string());
    let text = crate::text::plain(&opened.html);
    let text = text.trim_end();
    let original_part = match how {
        Respond::Reply | Respond::ReplyAll => {
            let name = if original.from_name.is_empty() {
                &original.from_address
            } else {
                &original.from_name
            };
            let quoted: Vec<String> = text
                .lines()
                .map(|l| if l.is_empty() { ">".to_owned() } else { format!("> {l}") })
                .collect();
            format!("Em {date}, {name} escreveu:\n{}", quoted.join("\n"))
        }
        Respond::Forward => {
            let mut fields = vec![
                format!("Assunto: {}", original.subject),
                format!("Data: {date}"),
                format!(
                    "De: {}",
                    pmail_core::mail::line(&original.from_name, &original.from_address)
                ),
                format!("Para: {}", original.to),
            ];
            if !original.cc.is_empty() {
                fields.push(format!("Cc: {}", original.cc));
            }
            format!(
                "-------- Mensagem encaminhada --------\n{}\n\n{text}",
                fields.join("\n")
            )
        }
    };
    format!("{typed}\n\n{original_part}")
}

/// The unread and flagged states an act sets, `None` for one it leaves; none for an act that is not a flag.
const fn flags(act: &Act) -> Option<(Option<bool>, Option<bool>)> {
    match act {
        Act::Read => Some((Some(false), None)),
        Act::Unread => Some((Some(true), None)),
        Act::Flag => Some((None, Some(true))),
        Act::Unflag => Some((None, Some(false))),
        Act::Archive | Act::Trash | Act::ToInbox | Act::ToSent | Act::Move(_) | Act::Delete => None,
    }
}

impl Mailbox for Stored {
    fn accounts(&self) -> Vec<String> {
        self.accounts_kept().into_iter().map(|a| a.name).collect()
    }

    fn live(&self) -> bool {
        true
    }

    fn folders(&self) -> Result<Vec<Folder>, Failure> {
        let folders = self.store().folders(None).map_err(say)?;
        let mut out = Vec::new();
        for account in self.accounts_kept() {
            let own: Vec<&FolderRow> = folders.iter().filter(|f| f.account_id == account.id).collect();
            out.push(Folder {
                id: format!("a{}", account.id),
                name: account.name.clone(),
                depth: 0,
                unread: own
                    .iter()
                    .filter(|f| f.role == Some(Role::Inbox))
                    .map(|f| f.unread)
                    .sum(),
                total: own
                    .iter()
                    .filter(|f| f.role == Some(Role::Inbox))
                    .map(|f| f.total)
                    .sum(),
                role: None,
                account: true,
            });
            out.extend(own.into_iter().map(|f| Folder {
                id: f.id.to_string(),
                name: f.name.clone(),
                depth: f.depth + 1,
                unread: f.unread,
                total: f.total,
                role: f.role,
                account: false,
            }));
        }
        Ok(out)
    }

    fn list(&self, place: &Place, limit: u32) -> Result<Listing, Failure> {
        let Some(query) = self.query(place)? else {
            return Ok(Listing::default());
        };
        let flagged = *place == Place::Flagged;
        let (mut rows, mut more) = self.store().list(&query, flagged, limit).map_err(say)?;
        // A folder that keeps a window of its newest messages fetches the next ones when the list reaches its end.
        if let Query::Folder(id) = query
            && !more
            && let Ok(folder) = self.folder_row(id)
            && folder.older
        {
            let wanted = limit
                .saturating_sub(u32::try_from(rows.len()).unwrap_or(u32::MAX))
                .max(50);
            // Fetched and written in the account's turn, as a sync batch is, so it cannot write over an act.
            let turn = self.engine.turn(folder.account_id);
            let _held = turn.lock().unwrap_or_else(PoisonError::into_inner);
            // The rows kept list whatever the network does: a failed fetch is tried again at the next scroll.
            match self.remote(folder.account_id).and_then(|r| r.older(&folder, wanted)) {
                Ok(Some(batch)) => {
                    // The account's sync may have moved the folder on meanwhile: its state stays then.
                    self.store()
                        .apply_from(folder.id, &batch, folder.sync_state.as_deref())
                        .map_err(say)?;
                    let total = self.folder_row(folder.id).map_or(folder.total, |f| f.total);
                    self.store()
                        .refresh_older(folder.id, total, batch.changes.is_empty())
                        .map_err(say)?;
                    (rows, more) = self.store().list(&query, flagged, limit).map_err(say)?;
                }
                Ok(None) => {}
                Err(_) => more = true,
            }
        }
        Ok(Listing {
            messages: self.messages(rows, place),
            more,
        })
    }

    fn body(&self, id: &str) -> Result<String, Failure> {
        let row = self.row(id)?;
        Ok(self.opened(&row)?.html)
    }

    fn attachment(&self, id: &str) -> Result<Vec<u8>, Failure> {
        let (message, n) = id.split_once('#').ok_or_else(|| format!("anexo inválido: {id}"))?;
        let n: usize = n.parse().map_err(|_| format!("anexo inválido: {id}"))?;
        let row = self.row(message)?;
        let opened = self.opened(&row)?;
        let attachment = opened
            .attachments
            .get(n)
            .ok_or_else(|| "O anexo não existe mais.".to_owned())?;
        let folder = self.folder_row(row.folder_id)?;
        self.remote(row.account_id)?.attachment(&folder, &row, &attachment.id)
    }

    fn act(&self, act: &Act, ids: &[String]) -> Result<Vec<String>, Failure> {
        // Each message with its place in `ids`, by folder.
        let mut by_folder: BTreeMap<i64, Vec<(usize, MessageRow)>> = BTreeMap::new();
        for (n, id) in ids.iter().enumerate() {
            let row = self.row(id)?;
            by_folder.entry(row.folder_id).or_default().push((n, row));
        }
        // Every folder is acted on even when one fails, so the others' messages are not left half done.
        let mut after = vec![String::new(); ids.len()];
        let mut failure = None;
        for (folder_id, messages) in by_folder {
            let folder = self.folder_row(folder_id)?;
            let (at, own): (Vec<usize>, Vec<MessageRow>) = messages.into_iter().unzip();
            match self.act_in(act, &folder, &own) {
                Ok(done) => {
                    for (n, id) in at.into_iter().zip(done) {
                        after[n] = id;
                    }
                }
                Err(e) => {
                    failure.get_or_insert(e);
                }
            }
        }
        match failure {
            Some(e) => Err(e),
            None => Ok(after),
        }
    }

    fn send(&self, draft: &Draft) -> Result<(), Failure> {
        let answered = draft.answers.as_ref().map(|(id, _)| self.row(id)).transpose()?;
        let account_id = match (&answered, draft.from.parse::<i64>()) {
            (_, Ok(id)) => id,
            (Some(row), Err(_)) => row.account_id,
            (None, Err(_)) => self
                .accounts_kept()
                .first()
                .map(|a| a.id)
                .ok_or_else(|| "Nenhuma conta para enviar.".to_owned())?,
        };
        let remote = self.remote(account_id)?;
        match (&answered, &draft.answers) {
            (Some(row), _) if row.account_id == account_id => {
                let folder = self.folder_row(row.folder_id)?;
                remote.send(
                    draft,
                    Some(&Answering {
                        folder: &folder,
                        message: row,
                    }),
                )?;
            }
            // Another account's message: its ids mean nothing to this server, which cannot fetch it to quote. The
            // original, read where it is kept, goes below what was typed; its attachments cannot come along.
            (Some(row), Some((_, how))) => {
                let opened = self.opened(row)?;
                if *how == Respond::Forward && !opened.attachments.is_empty() {
                    let owner = self.store().account(row.account_id).map_err(say)?;
                    return Err(format!(
                        "Os anexos desta mensagem só vão junto quando ela é encaminhada pela conta {}.",
                        owner.name
                    ));
                }
                let cc = if *how == Respond::ReplyAll {
                    let own = self.store().account(account_id).map_err(say)?.email;
                    others(draft, &own, &opened)
                } else {
                    draft.cc.clone()
                };
                let whole = Draft {
                    cc,
                    body: below(&draft.body, row, &opened, *how),
                    answers: None,
                    ..draft.clone()
                };
                remote.send(&whole, None)?;
            }
            _ => remote.send(draft, None)?,
        }
        // Thunderbird's address collector: every recipient gains a point, an unknown one is kept.
        for (name, address) in pmail_core::mail::named(&format!("{},{}", draft.to, draft.cc)) {
            let _ = self.store().collect(&name, &address);
        }
        self.engine.wake(account_id);
        Ok(())
    }

    fn events(&self, from: NaiveDateTime, to: NaiveDateTime) -> Result<Vec<Event>, Failure> {
        let remotes: Vec<(i64, Arc<dyn Remote>)> = self
            .accounts_kept()
            .into_iter()
            .filter_map(|a| self.engine.remote(a.id).map(|r| (a.id, r)))
            .filter(|(_, r)| r.calendar())
            .collect();
        let answers: Vec<(i64, Result<Vec<Event>, Failure>)> = std::thread::scope(|scope| {
            let asked: Vec<_> = remotes
                .iter()
                .map(|(id, remote)| scope.spawn(move || (*id, remote.events(from, to))))
                .collect();
            asked
                .into_iter()
                .map(|t| t.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)))
                .collect()
        });
        if let Some((_, Err(first))) = answers.first()
            && answers.iter().all(|(_, a)| a.is_err())
        {
            return Err(first.clone());
        }
        let mut all: Vec<Event> = answers
            .into_iter()
            .filter_map(|(id, events)| events.ok().map(|e| (id, e)))
            .flat_map(|(id, events)| {
                events.into_iter().map(move |e| Event {
                    id: format!("{id}:{}", e.id),
                    ..e
                })
            })
            .collect();
        all.sort_by_key(|e| e.start);
        Ok(all)
    }

    /// New events go to the first account with a calendar.
    fn create_event(&self, event: &NewEvent) -> Result<String, Failure> {
        for account in self.accounts_kept() {
            if let Some(remote) = self.engine.remote(account.id).filter(|r| r.calendar()) {
                return remote.create_event(event).map(|id| format!("{}:{id}", account.id));
            }
        }
        Err("Nenhuma conta com calendário.".into())
    }

    fn delete_event(&self, id: &str) -> Result<(), Failure> {
        let (account, rest) = id.split_once(':').ok_or_else(|| format!("evento inválido: {id}"))?;
        let account: i64 = account.parse().map_err(|_| format!("evento inválido: {id}"))?;
        self.remote(account)?.delete_event(rest)
    }

    fn folder_new(&self, parent: Option<&str>, name: &str) -> Result<String, Failure> {
        let name = name.trim();
        if name.is_empty() {
            return Err("A pasta precisa de um nome".into());
        }
        let (account_id, parent) = match parent {
            Some(id) => self.folder_target(id)?,
            None => (
                self.accounts_kept()
                    .first()
                    .map(|a| a.id)
                    .ok_or_else(|| "Nenhuma conta.".to_owned())?,
                None,
            ),
        };
        let remote_id = self.remote(account_id)?.folder_new(parent.as_ref(), name)?;
        self.refolder(account_id)?;
        let made = self
            .store()
            .folders(Some(account_id))
            .map_err(say)?
            .into_iter()
            .find(|f| f.remote_id == remote_id)
            .map_or_else(|| format!("a{account_id}"), |f| f.id.to_string());
        Ok(made)
    }

    fn folder_rename(&self, id: &str, name: &str) -> Result<(), Failure> {
        let (account_id, folder) = self.folder_target(id)?;
        let Some(folder) = folder else {
            let mut account = self.store().account(account_id).map_err(say)?;
            name.trim().clone_into(&mut account.name);
            return self.store().update_account(&account).map_err(say);
        };
        self.remote(account_id)?.folder_rename(&folder, name.trim())?;
        self.refolder(account_id)
    }

    fn folder_delete(&self, id: &str) -> Result<(), Failure> {
        let (account_id, folder) = self.folder_target(id)?;
        let Some(folder) = folder else {
            return Err("Uma conta sai em Configurações de contas.".into());
        };
        self.remote(account_id)?.folder_delete(&folder)?;
        self.refolder(account_id)
    }

    fn folder_uses(&self, account: &str) -> Result<Vec<FolderUse>, Failure> {
        let account = self.account_named(account)?;
        let uses = self.remote(account.id)?.folder_uses()?;
        // A folder made since the last sync has no id here yet.
        self.refolder(account.id)?;
        let kept = self.store().folders(Some(account.id)).map_err(say)?;
        Ok(uses
            .into_iter()
            .filter_map(|held| {
                let folder = kept.iter().find(|f| f.remote_id == held.id)?;
                Some(FolderUse {
                    id: folder.id.to_string(),
                    ..held
                })
            })
            .collect())
    }

    fn folder_remove_empty(&self, id: &str) -> Result<(), Failure> {
        let (account_id, folder) = self.folder_target(id)?;
        let folder = folder.ok_or("Uma conta sai em Configurações de contas.")?;
        self.remote(account_id)?.folder_remove_empty(&folder)?;
        self.refolder(account_id)
    }

    fn contact_phones(&self, account: &str) -> Result<Vec<ContactPhones>, Failure> {
        let account = self.account_named(account)?;
        let mut contacts = self.remote(account.id)?.contact_phones()?;
        for contact in &mut contacts {
            contact.id = format!("{}:{}", account.id, contact.id);
        }
        Ok(contacts)
    }

    fn clean_phones(&self, id: &str) -> Result<Vec<Repeat>, Failure> {
        let (account, contact) = id.split_once(':').ok_or_else(|| format!("contato inválido: {id}"))?;
        let account: i64 = account.parse().map_err(|_| format!("contato inválido: {id}"))?;
        let gone = self.remote(account)?.clean_phones(contact);
        // Even a cleaning that ends in doubt may have changed the contact.
        self.engine.sync_contacts(account);
        gone
    }

    fn filters(&self, account: &str) -> Result<Vec<Filter>, Failure> {
        let account = self.account_named(account)?;
        let folders = self.store().folders(Some(account.id)).map_err(say)?;
        let mut filters = self.remote(account.id)?.filters()?;
        for filter in &mut filters {
            filter.id = format!("{}:{}", account.id, filter.id);
            if let Some(folder) = folders.iter().find(|f| f.remote_id == filter.folder) {
                filter.folder = folder.id.to_string();
            }
        }
        Ok(filters)
    }

    fn filter_new(&self, new: &NewFilter) -> Result<String, Failure> {
        let (account_id, folder) = self.folder_target(&new.folder)?;
        let folder = folder.ok_or("Um filtro guarda numa pasta da conta, não na conta.")?;
        if folder.role == Some(Role::Trash) {
            return Err("Um filtro não manda para a lixeira.".into());
        }
        let new = NewFilter {
            folder: folder.remote_id,
            ..new.clone()
        };
        let id = self.remote(account_id)?.filter_new(&new)?;
        Ok(format!("{account_id}:{id}"))
    }

    fn filter_delete(&self, id: &str, drop_outlook: bool) -> Result<(), Failure> {
        let (account, rest) = id.split_once(':').ok_or_else(|| format!("filtro inválido: {id}"))?;
        let account: i64 = account.parse().map_err(|_| format!("filtro inválido: {id}"))?;
        self.remote(account)?.filter_delete(rest, drop_outlook)
    }

    fn version(&self) -> u64 {
        self.store().version()
    }

    fn message(&self, id: &str) -> Result<Message, Failure> {
        let row = self.row(id)?;
        let accounts: HashMap<i64, Account> = self.accounts_kept().into_iter().map(|a| (a.id, a)).collect();
        Ok(Self::message_of(row, &accounts, &Local::now()))
    }

    fn search(&self, text: &str, limit: u32) -> Result<Option<Listing>, Failure> {
        let rows = self.store().search(text, limit).map_err(say)?;
        Ok(Some(Listing {
            messages: self.messages(rows, &Place::Inbox),
            more: false,
        }))
    }

    fn identities(&self) -> Vec<Identity> {
        self.accounts_kept()
            .into_iter()
            .map(|a| Identity {
                id: a.id.to_string(),
                line: pmail_core::mail::line(&a.full_name, &a.email),
                account: a.name,
                signature: a.signature,
                sign_replies: a.sign_replies,
                sign_forwards: a.sign_forwards,
            })
            .collect()
    }

    fn complete(&self, typed: &str) -> Vec<String> {
        self.store()
            .complete(typed, 8)
            .unwrap_or_default()
            .iter()
            .map(pmail_store::Completion::line)
            .collect()
    }

    fn refresh(&self) {
        self.engine.wake_all();
    }

    fn problems(&self) -> Vec<(String, String)> {
        self.accounts_kept()
            .into_iter()
            .filter_map(|a| self.engine.status(a.id).error.map(|e| (a.name, e)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use pmail_core::sync::{Batch, Change, Header, RemoteFolder};
    use pmail_store::{NewAccount, Opened, Server};

    use super::*;
    use crate::remote::Synced;

    type Older = Box<dyn FnMut(&FolderRow) -> Result<Option<Batch>, Failure> + Send>;
    /// A draft sent, with the folder and message it was told it answers.
    type Sent = (Draft, Option<(String, String)>);

    /// A server that answers what each test sets, and keeps what it was sent.
    #[derive(Default)]
    struct Fake {
        older: Mutex<Option<Older>>,
        /// Each draft sent, with the folder and message it was told it answers.
        sent: Mutex<Vec<Sent>>,
        filters: Mutex<Vec<Filter>>,
    }

    impl Remote for Fake {
        fn check(&self) -> Result<(), Failure> {
            Ok(())
        }
        fn folders(&self) -> Result<Vec<RemoteFolder>, Failure> {
            Err("sem rede".into())
        }
        fn sync(&self, _: &FolderRow, _: Option<&str>) -> Result<Synced, Failure> {
            Err("sem rede".into())
        }
        fn older(&self, folder: &FolderRow, _: u32) -> Result<Option<Batch>, Failure> {
            match self.older.lock().unwrap().as_mut() {
                Some(older) => older(folder),
                None => Ok(None),
            }
        }
        fn open(&self, _: &FolderRow, _: &MessageRow) -> Result<Opened, Failure> {
            Err("sem rede".into())
        }
        fn attachment(&self, _: &FolderRow, _: &MessageRow, _: &str) -> Result<Vec<u8>, Failure> {
            Err("sem rede".into())
        }
        fn act(&self, _: &Act, _: &Moves<'_>, _: &[String]) -> Result<Vec<String>, Failure> {
            Err("sem rede".into())
        }
        fn send(&self, draft: &Draft, answering: Option<&Answering<'_>>) -> Result<(), Failure> {
            let answering = answering.map(|a| (a.folder.remote_id.clone(), a.message.remote_id.clone()));
            self.sent.lock().unwrap().push((draft.clone(), answering));
            Ok(())
        }
        fn filters(&self) -> Result<Vec<Filter>, Failure> {
            Ok(self.filters.lock().unwrap().clone())
        }
        fn filter_new(&self, new: &NewFilter) -> Result<String, Failure> {
            self.filters.lock().unwrap().push(Filter {
                id: "R/1=".into(),
                folder: new.folder.clone(),
                ..Filter::default()
            });
            Ok("R/1=".into())
        }
        fn filter_delete(&self, id: &str, _: bool) -> Result<(), Failure> {
            self.filters.lock().unwrap().retain(|f| f.id != id);
            Ok(())
        }
        fn folder_new(&self, _: Option<&FolderRow>, _: &str) -> Result<String, Failure> {
            Err("sem rede".into())
        }
        fn folder_rename(&self, _: &FolderRow, _: &str) -> Result<(), Failure> {
            Err("sem rede".into())
        }
        fn folder_delete(&self, _: &FolderRow) -> Result<(), Failure> {
            Err("sem rede".into())
        }
    }

    struct World {
        store: Arc<Store>,
        stored: Stored,
        engine: Arc<Engine>,
    }

    fn world() -> World {
        let store = Arc::new(Store::in_memory().unwrap());
        let engine = Arc::new(Engine::new(store.clone()));
        World {
            stored: Stored::new(engine.clone()),
            store,
            engine,
        }
    }

    /// An account on `fake` with an inbox of `total` messages on the server; its id and the inbox's.
    fn account(w: &World, email: &str, fake: Arc<Fake>, total: u32) -> (i64, i64) {
        let id = w
            .store
            .add_account(&NewAccount {
                name: email.into(),
                full_name: String::new(),
                email: email.into(),
                server: Server::Imap {
                    incoming: endpoint(),
                    outgoing: endpoint(),
                },
            })
            .unwrap();
        w.store
            .replace_folders(
                id,
                &[RemoteFolder {
                    id: "INBOX".into(),
                    parent: None,
                    name: "Entrada".into(),
                    role: Some(Role::Inbox),
                    unread: 0,
                    total,
                }],
            )
            .unwrap();
        w.engine.attach(id, fake);
        (id, w.store.folder_by_role(id, Role::Inbox).unwrap().unwrap().id)
    }

    fn endpoint() -> pmail_store::Endpoint {
        pmail_store::Endpoint {
            host: "imap.example.com".into(),
            port: 993,
            security: pmail_store::Security::Tls,
            username: "ana".into(),
            oauth: false,
        }
    }

    fn header(id: &str, received: i64) -> Header {
        Header {
            id: id.into(),
            message_id: format!("{id}@example.com"),
            subject: format!("Assunto {id}"),
            from_name: "Bia".into(),
            from_address: "bia@example.com".into(),
            received,
            ..Header::default()
        }
    }

    fn batch(ids: &[(&str, i64)], state: &str) -> Batch {
        Batch {
            changes: ids.iter().map(|&(id, at)| Change::Upsert(header(id, at))).collect(),
            state: state.into(),
            more: false,
        }
    }

    /// An inbox that keeps two of the server's hundred messages.
    fn window_of_two(w: &World, fake: Arc<Fake>) -> i64 {
        let (_, inbox) = account(w, "ana@example.com", fake, 100);
        w.store.apply(inbox, &batch(&[("9", 900), ("8", 800)], "s1")).unwrap();
        w.store.refresh_older(inbox, 100, false).unwrap();
        inbox
    }

    #[test]
    fn a_filter_goes_to_the_account_of_its_folder_and_comes_back_by_the_kept_ids() {
        let w = world();
        let (ana, bia) = (Arc::new(Fake::default()), Arc::new(Fake::default()));
        account(&w, "ana@example.com", ana.clone(), 0);
        let (bias, inbox) = account(&w, "bia@example.com", bia.clone(), 0);

        let id = w
            .stored
            .filter_new(&NewFilter {
                folder: inbox.to_string(),
                ..NewFilter::default()
            })
            .unwrap();

        assert_eq!(id, format!("{bias}:R/1="));
        assert_eq!(bia.filters.lock().unwrap()[0].folder, "INBOX");
        let listed = w.stored.filters("bia@example.com").unwrap();
        assert_eq!((&listed[0].id, &listed[0].folder), (&id, &inbox.to_string()));
        assert_eq!(w.stored.filters("ana@example.com").unwrap(), []);

        w.stored.filter_delete(&id, false).unwrap();
        assert_eq!(*bia.filters.lock().unwrap(), []);
    }

    #[test]
    fn a_message_reads_by_its_id_with_its_account() {
        let w = world();
        let (_, inbox) = account(&w, "ana@example.com", Arc::new(Fake::default()), 1);
        w.store.apply(inbox, &batch(&[("9", 900)], "s1")).unwrap();
        let id = w.store.list(&Query::Folder(inbox), false, 1).unwrap().0[0]
            .id
            .to_string();

        let found = w.stored.message(&id).map(|m| (m.subject, m.account));

        assert_eq!(found, Ok(("Assunto 9".to_owned(), "ana@example.com".to_owned())));
    }

    #[test]
    fn the_kept_messages_list_when_the_older_ones_cannot_be_fetched() {
        let w = world();
        let fake = Arc::new(Fake::default());
        *fake.older.lock().unwrap() = Some(Box::new(|_| Err("sem rede".into())));
        let inbox = window_of_two(&w, fake);

        let listing = w.stored.list(&Place::Folder(inbox.to_string()), 50);

        let listing = listing.map(|l| (l.messages.len(), l.more));
        assert_eq!(listing, Ok((2, true)));
    }

    #[test]
    fn older_messages_do_not_roll_back_a_sync_that_ran_meanwhile() {
        let w = world();
        let fake = Arc::new(Fake::default());
        let store = w.store.clone();
        *fake.older.lock().unwrap() = Some(Box::new(move |folder: &FolderRow| {
            // The account's sync moves the folder on while the older messages are on their way.
            store.apply(folder.id, &batch(&[("10", 1000)], "s2")).unwrap();
            Ok(Some(batch(&[("7", 700)], "s1-older")))
        }));
        let inbox = window_of_two(&w, fake);

        w.stored.list(&Place::Folder(inbox.to_string()), 50).unwrap();

        let folder = w.store.folder(inbox).unwrap();
        assert_eq!(
            (folder.sync_state.as_deref(), w.store.count(inbox).unwrap()),
            (Some("s2"), 4)
        );
    }

    /// A message of `email`'s inbox on `fake`, its body kept; the account's id and the message's.
    fn kept_message(
        w: &World,
        email: &str,
        fake: Arc<Fake>,
        attachments: Vec<pmail_store::StoredAttachment>,
    ) -> (i64, i64) {
        let (account, inbox) = account(w, email, fake, 1);
        w.store.apply(inbox, &batch(&[("1", 100)], "s1")).unwrap();
        let id = w.store.list(&Query::Folder(inbox), false, 10).unwrap().0[0].id;
        w.store
            .put_body(
                id,
                &Opened {
                    html: "<html><body><p>Segue o plano</p></body></html>".into(),
                    attachments,
                    ..Opened::default()
                },
            )
            .unwrap();
        (account, id)
    }

    fn answer(from: i64, message: i64, how: crate::source::Respond) -> Draft {
        Draft {
            from: from.to_string(),
            to: "bia@example.com".into(),
            subject: "Re: Plano".into(),
            body: "Ok!".into(),
            answers: Some((message.to_string(), how)),
            ..Draft::default()
        }
    }

    #[test]
    fn a_reply_from_another_account_goes_out_whole_without_its_ids() {
        let w = world();
        let (work, home) = (Arc::new(Fake::default()), Arc::new(Fake::default()));
        let (_, message) = kept_message(&w, "ana@work.example", work.clone(), Vec::new());
        let (personal, _) = account(&w, "ana@home.example", home.clone(), 0);

        w.stored
            .send(&answer(personal, message, crate::source::Respond::Reply))
            .unwrap();

        let sent = home.sent.lock().unwrap();
        let (draft, answering) = &sent[0];
        assert_eq!(
            (
                answering,
                draft.body.contains("escreveu:\n> Segue o plano"),
                work.sent.lock().unwrap().len()
            ),
            (&None, true, 0)
        );
    }

    #[test]
    fn a_forward_from_another_account_does_not_go_without_the_attachments() {
        let w = world();
        let (work, home) = (Arc::new(Fake::default()), Arc::new(Fake::default()));
        let plan = pmail_store::StoredAttachment {
            id: "a1".into(),
            name: "plano.pdf".into(),
            size: "1 KB".into(),
        };
        let (_, message) = kept_message(&w, "ana@work.example", work, vec![plan]);
        let (personal, _) = account(&w, "ana@home.example", home.clone(), 0);

        let sent = w
            .stored
            .send(&answer(personal, message, crate::source::Respond::Forward));

        assert_eq!((sent.is_err(), home.sent.lock().unwrap().len()), (true, 0));
    }

    #[test]
    fn a_reply_to_all_from_another_account_keeps_the_other_recipients() {
        let w = world();
        let (work, home) = (Arc::new(Fake::default()), Arc::new(Fake::default()));
        let (_, message) = kept_message(&w, "ana@work.example", work, Vec::new());
        let row = w.store.message(message).unwrap();
        w.store
            .put_body(
                row.id,
                &Opened {
                    html: "<p>Segue o plano</p>".into(),
                    to: "ana@home.example, Caio <caio@example.com>".into(),
                    cc: "dani@example.com".into(),
                    ..Opened::default()
                },
            )
            .unwrap();
        let (personal, _) = account(&w, "ana@home.example", home.clone(), 0);

        w.stored
            .send(&answer(personal, message, crate::source::Respond::ReplyAll))
            .unwrap();

        let sent = home.sent.lock().unwrap();
        assert_eq!(sent[0].0.cc, "Caio <caio@example.com>, dani@example.com");
    }
}
