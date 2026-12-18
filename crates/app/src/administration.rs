//! Administração: an Exchange organization's mailboxes, distribution groups and mail contacts, and its directory's
//! user accounts, as Exchange's admin center and Active Directory Users and Computers show them. The sections stand
//! on the left in the side panel's glass, under the organization picked; the section's list and its search in the
//! middle; the picked item's card on the right, which turns into a form to make or change one. Every call to the
//! organization runs off the UI thread, and the view reads the section again after its own changes.

mod cards;
mod dialogs;
mod forms;
mod list;
mod side;

use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _,
    Subscription, Window, div, px, relative, rgb,
};

use self::forms::{Form, Kind};
use crate::look;
use crate::organization::{
    Access, Group, MailContact, Mailbox, Member, Organization, Organizations, Reset, Right, Unit, Usage, User,
};
use crate::source::Failure;

/// The screen's sections, in the side panel's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Mailboxes,
    Groups,
    Contacts,
    Users,
}

impl Section {
    const ALL: [Self; 4] = [Self::Mailboxes, Self::Groups, Self::Contacts, Self::Users];

    const fn title(self) -> &'static str {
        match self {
            Self::Mailboxes => "Caixas de correio",
            Self::Groups => "Grupos de distribuição",
            Self::Contacts => "Contatos de email",
            Self::Users => "Usuários do AD",
        }
    }

    const fn key(self) -> &'static str {
        match self {
            Self::Mailboxes => "mailboxes",
            Self::Groups => "groups",
            Self::Contacts => "contacts",
            Self::Users => "users",
        }
    }

    const fn icon(self) -> &'static str {
        match self {
            Self::Mailboxes => "mail",
            Self::Groups => "group",
            Self::Contacts => "contacts",
            Self::Users => "person",
        }
    }

    /// The button that makes one; a directory account is made with its mailbox.
    const fn new_label(self) -> Option<&'static str> {
        match self {
            Self::Mailboxes => Some("Nova caixa"),
            Self::Groups => Some("Novo grupo"),
            Self::Contacts => Some("Novo contato"),
            Self::Users => None,
        }
    }

    fn count(self, n: usize) -> String {
        let (one, many) = match self {
            Self::Mailboxes => ("caixa", "caixas"),
            Self::Groups => ("grupo", "grupos"),
            Self::Contacts => ("contato", "contatos"),
            Self::Users => ("usuário", "usuários"),
        };
        if n == 1 {
            format!("1 {one}")
        } else {
            format!("{n} {many}")
        }
    }
}

/// How a note reads: grey while it waits, green when it went through, red when not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tone {
    Wait,
    Good,
    Bad,
}

/// The questions asked before a change that cannot be undone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Question {
    DeleteGroup,
    RemoveMailbox,
    DeleteContact,
    DisableUser,
}

/// What the picked item's card reads beside the list: a group's members, a mailbox's use and delegates.
#[derive(Default)]
struct Extra {
    members: Option<Result<Vec<Member>, Failure>>,
    usage: Option<Result<Usage, Failure>>,
    access: Option<Result<Access, Failure>>,
}

/// What a picker adds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pick {
    /// A recipient to the group shown.
    Member,
    /// Someone to the mailbox shown, with a right.
    Access(Right),
    /// The user shown to a directory group.
    Group,
}

/// One of a picker's results.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Found {
    /// What the change names it by.
    id: String,
    name: String,
    detail: String,
}

/// The search that picks someone or a group to add.
struct Picker {
    pick: Pick,
    input: Entity<InputState>,
    found: Vec<Found>,
    generation: u64,
    _subscription: Subscription,
}

/// A password just set, shown once to be passed on.
struct Secret {
    who: String,
    password: String,
    copied: bool,
}

/// Redefinir senha's dialog.
struct Resetting {
    password: Entity<InputState>,
    must_change: bool,
    unlock: bool,
}

/// One line of the list, whatever the section.
struct Row {
    id: String,
    title: String,
    detail: String,
    badge: Option<String>,
    /// The badge warns: a disabled or locked account.
    alert: bool,
}

/// How long the user search waits after a key before it asks the directory.
const SEARCH_PAUSE: Duration = Duration::from_millis(300);

/// The Administração screen the rail opens.
pub struct AdminView {
    source: Arc<dyn Organizations>,
    /// The administered accounts: their ids and names.
    administered: Vec<(i64, String)>,
    account: i64,
    section: Section,
    groups: Vec<Group>,
    mailboxes: Vec<Mailbox>,
    contacts: Vec<MailContact>,
    users: Vec<User>,
    /// Whether the section's first read came back.
    loaded: bool,
    /// Why the section's last read failed.
    failure: Option<Failure>,
    search: Entity<InputState>,
    filter: String,
    /// The picked item: its id, or a user's distinguished name.
    selected: Option<String>,
    extra: Extra,
    form: Option<Form>,
    question: Option<Question>,
    /// What the last change said.
    note: Option<(String, Tone)>,
    /// A change is under way.
    busy: bool,
    picker: Option<Picker>,
    secret: Option<Secret>,
    resetting: Option<Resetting>,
    /// The organization's units and mailbox databases, for the forms; read when a form first opens.
    units: Vec<Unit>,
    databases: Vec<String>,
    /// The organization list is open.
    picking_account: bool,
    /// Drops a read that a newer one overtook.
    generation: u64,
    /// Counts the search's changes, so only the last one in a pause reads the directory.
    typed: u64,
    _subscriptions: Vec<Subscription>,
}

impl AdminView {
    pub fn new(
        source: Arc<dyn Organizations>,
        administered: Vec<(i64, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Buscar"));
        let searching = cx.subscribe(&search, |this: &mut Self, search, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.filter = search.read(cx).value().to_string();
                // The directory is searched by its server, once the typing pauses: a bind per key would be many
                // logins. The rest is read whole and filtered here.
                if this.section == Section::Users {
                    this.load_soon(cx);
                }
                cx.notify();
            }
        });
        let account = administered.first().map_or(0, |(id, _)| *id);
        let mut this = Self {
            source,
            administered,
            account,
            section: Section::Mailboxes,
            groups: Vec::new(),
            mailboxes: Vec::new(),
            contacts: Vec::new(),
            users: Vec::new(),
            loaded: false,
            failure: None,
            search,
            filter: String::new(),
            selected: None,
            extra: Extra::default(),
            form: None,
            question: None,
            note: None,
            busy: false,
            picker: None,
            secret: None,
            resetting: None,
            units: Vec::new(),
            databases: Vec::new(),
            picking_account: false,
            generation: 0,
            typed: 0,
            _subscriptions: vec![searching],
        };
        this.load(cx);
        this
    }

    /// The organization's name in the side panel: the account's.
    fn account_name(&self) -> String {
        self.administered
            .iter()
            .find(|(id, _)| *id == self.account)
            .map_or_else(String::new, |(_, name)| name.clone())
    }

    /// Reads the section once nothing else has asked for it for a moment.
    fn load_soon(&mut self, cx: &mut Context<Self>) {
        self.typed += 1;
        let typed = self.typed;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SEARCH_PAUSE).await;
            let _ = this.update(cx, |this, cx| {
                if this.typed == typed {
                    this.load(cx);
                }
            });
        })
        .detach();
    }

    /// Reads the section off the UI thread.
    fn load(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        let (source, account, section, filter) = (self.source.clone(), self.account, self.section, self.filter.clone());
        cx.spawn(async move |this, cx| {
            let read = cx
                .background_spawn(async move {
                    let org = source.organization(account)?;
                    Ok::<_, Failure>(match section {
                        Section::Mailboxes => Listing::Mailboxes(org.mailboxes()?),
                        Section::Groups => Listing::Groups(org.groups()?),
                        Section::Contacts => Listing::Contacts(org.contacts()?),
                        Section::Users => Listing::Users(org.users(&filter)?),
                    })
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.loaded = true;
                match read {
                    Ok(listing) => {
                        this.failure = None;
                        match listing {
                            Listing::Mailboxes(list) => this.mailboxes = list,
                            Listing::Groups(list) => this.groups = list,
                            Listing::Contacts(list) => this.contacts = list,
                            Listing::Users(list) => this.users = list,
                        }
                        if this.selected.as_ref().is_some_and(|id| !this.has(id)) {
                            this.selected = None;
                            this.question = None;
                        }
                    }
                    Err(error) => this.failure = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Whether the section's list holds `id`.
    fn has(&self, id: &str) -> bool {
        match self.section {
            Section::Mailboxes => self.mailboxes.iter().any(|m| m.id == id),
            Section::Groups => self.groups.iter().any(|g| g.id == id),
            Section::Contacts => self.contacts.iter().any(|c| c.id == id),
            Section::Users => self.users.iter().any(|u| u.dn == id),
        }
    }

    /// The section's rows that match the search, in the order read.
    fn rows(&self) -> Vec<Row> {
        let filter = self.filter.trim().to_lowercase();
        let matches = |texts: &[&str]| filter.is_empty() || texts.iter().any(|t| t.to_lowercase().contains(&filter));
        match self.section {
            Section::Mailboxes => self
                .mailboxes
                .iter()
                .filter(|m| matches(&[&m.display_name, &m.alias, &m.address]))
                .map(|m| Row {
                    id: m.id.clone(),
                    title: m.display_name.clone(),
                    detail: m.address.clone(),
                    badge: (m.kind != crate::organization::MailboxKind::User).then(|| m.kind.label()),
                    alert: false,
                })
                .collect(),
            Section::Groups => self
                .groups
                .iter()
                .filter(|g| matches(&[&g.display_name, &g.alias, &g.address]))
                .map(|g| Row {
                    id: g.id.clone(),
                    title: g.display_name.clone(),
                    detail: g.address.clone(),
                    badge: g.security.then(|| "Segurança".to_owned()),
                    alert: false,
                })
                .collect(),
            Section::Contacts => self
                .contacts
                .iter()
                .filter(|c| matches(&[&c.display_name, &c.alias, &c.external]))
                .map(|c| Row {
                    id: c.id.clone(),
                    title: c.display_name.clone(),
                    detail: c.external.clone(),
                    badge: None,
                    alert: false,
                })
                .collect(),
            Section::Users => self
                .users
                .iter()
                .map(|u| {
                    let badge = if !u.enabled {
                        Some("Desativada".to_owned())
                    } else if u.locked {
                        Some("Bloqueada".to_owned())
                    } else {
                        None
                    };
                    Row {
                        id: u.dn.clone(),
                        title: shown(&u.display_name, &u.name),
                        detail: if u.mail.is_empty() {
                            u.account.clone()
                        } else {
                            u.mail.clone()
                        },
                        alert: badge.is_some(),
                        badge,
                    }
                })
                .collect(),
        }
    }

    /// Opens a section, its search cleared.
    fn pick_section(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        if self.section == section {
            return;
        }
        self.section = section;
        self.selected = None;
        self.clear(cx);
        self.loaded = false;
        self.filter.clear();
        self.search.update(cx, |search, cx| search.set_value("", window, cx));
        self.load(cx);
        cx.notify();
    }

    /// Administers another account's organization.
    fn pick_account(&mut self, account: i64, cx: &mut Context<Self>) {
        self.picking_account = false;
        if account != self.account {
            self.account = account;
            self.selected = None;
            self.units.clear();
            self.databases.clear();
            self.clear(cx);
            self.loaded = false;
            self.load(cx);
        }
        cx.notify();
    }

    /// Drops the card's form, question, picker and note.
    fn clear(&mut self, cx: &mut Context<Self>) {
        self.form = None;
        self.question = None;
        self.note = None;
        self.picker = None;
        self.resetting = None;
        self.extra = Extra::default();
        cx.notify();
    }

    fn select(&mut self, id: String, cx: &mut Context<Self>) {
        self.selected = Some(id);
        self.clear(cx);
        self.read_extra(cx);
    }

    /// Reads what the picked item's card shows beside the list: a group's members, a mailbox's use and delegates.
    fn read_extra(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        let (source, account) = (self.source.clone(), self.account);
        match self.section {
            Section::Groups => {
                cx.spawn(async move |this, cx| {
                    let group = id.clone();
                    let read = cx
                        .background_spawn(async move { source.organization(account)?.members(&group) })
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        if !this.still_on(account, &id) {
                            return;
                        }
                        this.extra.members = Some(read);
                        cx.notify();
                    });
                })
                .detach();
            }
            Section::Mailboxes => {
                let Some(mailbox) = self.chosen_mailbox().cloned() else {
                    return;
                };
                cx.spawn(async move |this, cx| {
                    let read = cx
                        .background_spawn(async move {
                            let org = source.organization(account)?;
                            Ok::<_, Failure>((org.usage(&mailbox.id), org.access(&mailbox)))
                        })
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        if !this.still_on(account, &id) {
                            return;
                        }
                        match read {
                            Ok((usage, access)) => {
                                this.extra.usage = Some(usage);
                                this.extra.access = Some(access);
                            }
                            Err(error) => {
                                this.extra.usage = Some(Err(error.clone()));
                                this.extra.access = Some(Err(error));
                            }
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            Section::Contacts | Section::Users => {}
        }
    }

    /// Whether `id` of `account` is still the picked item, so a late read lands on its own card.
    fn still_on(&self, account: i64, id: &str) -> bool {
        self.account == account && self.selected.as_deref() == Some(id)
    }

    fn chosen_group(&self) -> Option<&Group> {
        let id = self.selected.as_ref()?;
        self.groups.iter().find(|g| &g.id == id)
    }

    fn chosen_mailbox(&self) -> Option<&Mailbox> {
        let id = self.selected.as_ref()?;
        self.mailboxes.iter().find(|m| &m.id == id)
    }

    fn chosen_contact(&self) -> Option<&MailContact> {
        let id = self.selected.as_ref()?;
        self.contacts.iter().find(|c| &c.id == id)
    }

    fn chosen_user(&self) -> Option<&User> {
        let id = self.selected.as_ref()?;
        self.users.iter().find(|u| &u.dn == id)
    }

    /// Runs a change off the UI thread with a waiting note, then `done` with what it gave; a refusal is the note.
    fn act<T: Send + 'static>(
        &mut self,
        waiting: &str,
        work: impl FnOnce(&dyn Organization) -> Result<T, Failure> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.note = Some((waiting.to_owned(), Tone::Wait));
        let (source, account) = (self.source.clone(), self.account);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let org = source.organization(account)?;
                    work(org.as_ref())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(value) => {
                        this.note = None;
                        done(this, value, cx);
                    }
                    Err(error) => this.note = Some((error, Tone::Bad)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Says a change went through, under the card.
    fn said(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.note = Some((text.into(), Tone::Good));
        cx.notify();
    }

    /// Reads the organization's units and databases for the forms, once.
    fn read_choices(&mut self, cx: &mut Context<Self>) {
        if !self.units.is_empty() {
            return;
        }
        let (source, account) = (self.source.clone(), self.account);
        cx.spawn(async move |this, cx| {
            let read = cx
                .background_spawn(async move {
                    let org = source.organization(account)?;
                    Ok::<_, Failure>((org.units()?, org.databases().unwrap_or_default()))
                })
                .await;
            if let Ok((units, databases)) = read {
                let _ = this.update(cx, |this, cx| {
                    this.units = units;
                    this.databases = databases;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// The section's button: the form of a new item.
    fn new_item(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let kind = match self.section {
            Section::Mailboxes => Kind::NewMailbox,
            Section::Groups => Kind::NewGroup,
            Section::Contacts => Kind::NewContact,
            Section::Users => return,
        };
        self.open_form(kind, window, cx);
    }

    /// Editar: the form filled with the item shown.
    fn edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let kind = match self.section {
            Section::Mailboxes => self.chosen_mailbox().cloned().map(|m| Kind::EditMailbox(Box::new(m))),
            Section::Groups => self.chosen_group().cloned().map(|g| Kind::EditGroup(Box::new(g))),
            Section::Contacts => self.chosen_contact().cloned().map(|c| Kind::EditContact(Box::new(c))),
            Section::Users => self.chosen_user().cloned().map(|u| Kind::EditUser(Box::new(u))),
        };
        if let Some(kind) = kind {
            self.open_form(kind, window, cx);
        }
    }

    fn open_form(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        let form = Form::new(kind, window, cx);
        form.focus(window, cx);
        self.form = Some(form);
        self.question = None;
        self.picker = None;
        self.note = None;
        self.read_choices(cx);
        cx.notify();
    }

    fn cancel_form(&mut self, cx: &mut Context<Self>) {
        self.form = None;
        self.note = None;
        cx.notify();
    }

    /// Salvar: makes or changes the form's item; a form the organization would refuse says why and stays open.
    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &self.form else {
            return;
        };
        let saved = form.saved(cx);
        match saved {
            Err(why) => {
                self.note = Some((why, Tone::Bad));
                cx.notify();
            }
            Ok(forms::Saved::NewGroup(new)) => self.act(
                "Criando o grupo…",
                move |org| org.create_group(&new),
                |this, group, cx| this.made(group.id, "Grupo criado.", cx),
                cx,
            ),
            Ok(forms::Saved::Group(current, change)) => self.act(
                "Salvando o grupo…",
                move |org| org.update_group(&current, &change),
                |this, group, cx| this.made(group.id, "Grupo salvo.", cx),
                cx,
            ),
            Ok(forms::Saved::NewMailbox(new)) => {
                let who = new.display_name.clone();
                self.act(
                    "Criando a caixa de correio…",
                    move |org| org.create_mailbox(&new),
                    move |this, (mailbox, password), cx| {
                        this.made(mailbox.id, "Caixa de correio criada.", cx);
                        if let Some(password) = password {
                            this.secret = Some(Secret {
                                who,
                                password,
                                copied: false,
                            });
                        }
                    },
                    cx,
                );
            }
            Ok(forms::Saved::Mailbox(current, change)) => self.act(
                "Salvando a caixa de correio…",
                move |org| org.update_mailbox(&current, &change),
                |this, mailbox, cx| this.made(mailbox.id, "Caixa de correio salva.", cx),
                cx,
            ),
            Ok(forms::Saved::NewContact(fields)) => self.act(
                "Criando o contato…",
                move |org| org.create_contact(&fields),
                |this, contact, cx| this.made(contact.id, "Contato criado.", cx),
                cx,
            ),
            Ok(forms::Saved::Contact(current, fields)) => self.act(
                "Salvando o contato…",
                move |org| org.update_contact(&current, &fields),
                |this, contact, cx| this.made(contact.id, "Contato salvo.", cx),
                cx,
            ),
            Ok(forms::Saved::User(current, change)) => self.act(
                "Salvando o usuário…",
                move |org| org.update_user(&current, &change),
                |this, user, cx| this.made(user.dn, "Usuário salvo.", cx),
                cx,
            ),
        }
    }

    /// After a save: the form closes and the item is shown, read again with its list.
    fn made(&mut self, id: String, said: &str, cx: &mut Context<Self>) {
        self.form = None;
        self.selected = Some(id);
        self.extra = Extra::default();
        self.load(cx);
        self.read_extra(cx);
        self.said(said, cx);
    }

    /// Asks before a change that cannot be undone.
    fn ask(&mut self, question: Question, cx: &mut Context<Self>) {
        self.question = Some(question);
        cx.notify();
    }

    fn cancel_question(&mut self, cx: &mut Context<Self>) {
        self.question = None;
        cx.notify();
    }

    /// The answer to the question: `also` is the second choice where there is one (the account with the mailbox).
    fn answer(&mut self, also: bool, cx: &mut Context<Self>) {
        let Some(question) = self.question.take() else {
            return;
        };
        let Some(id) = self.selected.clone() else {
            return;
        };
        let gone = |this: &mut Self, said: &str, cx: &mut Context<Self>| {
            this.selected = None;
            this.extra = Extra::default();
            this.load(cx);
            this.said(said, cx);
        };
        match question {
            Question::DeleteGroup => self.act(
                "Excluindo o grupo…",
                move |org| org.delete_group(&id),
                move |this, (), cx| gone(this, "Grupo excluído.", cx),
                cx,
            ),
            Question::DeleteContact => self.act(
                "Excluindo o contato…",
                move |org| org.delete_contact(&id),
                move |this, (), cx| gone(this, "Contato excluído.", cx),
                cx,
            ),
            Question::RemoveMailbox => self.act(
                if also {
                    "Excluindo a caixa e a conta…"
                } else {
                    "Desativando a caixa…"
                },
                move |org| org.remove_mailbox(&id, also),
                move |this, (), cx| {
                    gone(
                        this,
                        if also {
                            "Caixa e conta excluídas."
                        } else {
                            "Caixa de correio desativada."
                        },
                        cx,
                    );
                },
                cx,
            ),
            Question::DisableUser => self.set_enabled(false, cx),
        }
    }

    /// A user's Ativar or Desativar.
    fn set_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let Some(dn) = self.selected.clone() else {
            return;
        };
        self.act(
            if enabled {
                "Ativando a conta…"
            } else {
                "Desativando a conta…"
            },
            move |org| {
                org.set_enabled(&dn, enabled)?;
                org.user(&dn)
            },
            move |this, user, cx| {
                this.replace_user(user);
                this.said(if enabled { "Conta ativada." } else { "Conta desativada." }, cx);
            },
            cx,
        );
    }

    fn unlock(&mut self, cx: &mut Context<Self>) {
        let Some(dn) = self.selected.clone() else {
            return;
        };
        self.act(
            "Desbloqueando a conta…",
            move |org| {
                org.unlock(&dn)?;
                org.user(&dn)
            },
            |this, user, cx| {
                this.replace_user(user);
                this.said("Conta desbloqueada.", cx);
            },
            cx,
        );
    }

    /// Puts a user read again in the list.
    fn replace_user(&mut self, user: User) {
        if let Some(kept) = self.users.iter_mut().find(|u| u.dn == user.dn) {
            *kept = user;
        }
    }

    /// Redefinir senha: its dialog, with "trocar no próximo logon" checked as ADUC does.
    fn open_reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let locked = self.chosen_user().is_some_and(|u| u.locked);
        let never_expires = self.chosen_user().is_some_and(|u| u.never_expires);
        let password = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("Vazio: o PMail gera uma senha forte")
        });
        password.update(cx, |input, cx| input.focus(window, cx));
        self.resetting = Some(Resetting {
            password,
            must_change: !never_expires,
            unlock: locked,
        });
        self.note = None;
        cx.notify();
    }

    fn cancel_reset(&mut self, cx: &mut Context<Self>) {
        self.resetting = None;
        cx.notify();
    }

    fn reset(&mut self, cx: &mut Context<Self>) {
        let (Some(resetting), Some(user)) = (&self.resetting, self.chosen_user()) else {
            return;
        };
        let reset = Reset {
            password: resetting.password.read(cx).value().to_string(),
            must_change: resetting.must_change,
            unlock: resetting.unlock,
        };
        let (dn, who) = (user.dn.clone(), shown(&user.display_name, &user.name));
        self.resetting = None;
        self.act(
            "Redefinindo a senha…",
            move |org| {
                let password = org.reset_password(&dn, &reset)?;
                // The password is set: a failed second read must not lose it.
                Ok((password, org.user(&dn).ok()))
            },
            move |this, (password, user), cx| {
                if let Some(user) = user {
                    this.replace_user(user);
                }
                this.secret = Some(Secret {
                    who,
                    password,
                    copied: false,
                });
                this.said("Senha redefinida.", cx);
            },
            cx,
        );
    }

    fn copy_secret(&mut self, cx: &mut Context<Self>) {
        if let Some(secret) = &mut self.secret {
            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(secret.password.clone()));
            secret.copied = true;
            cx.notify();
        }
    }

    fn close_secret(&mut self, cx: &mut Context<Self>) {
        self.secret = None;
        cx.notify();
    }

    /// Opens the search that adds a member, a delegate or a group.
    fn open_picker(&mut self, pick: Pick, window: &mut Window, cx: &mut Context<Self>) {
        let hint = match pick {
            Pick::Member | Pick::Access(_) => "Nome, alias ou endereço…",
            Pick::Group => "Nome do grupo…",
        };
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        input.update(cx, |input, cx| input.focus(window, cx));
        let subscription = cx.subscribe(&input, |this: &mut Self, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let query = input.read(cx).value().to_string();
                this.find(query, cx);
            }
        });
        self.picker = Some(Picker {
            pick,
            input,
            found: Vec::new(),
            generation: 0,
            _subscription: subscription,
        });
        self.note = None;
        cx.notify();
    }

    fn close_picker(&mut self, cx: &mut Context<Self>) {
        self.picker = None;
        cx.notify();
    }

    /// Looks for what the picker's search names, off the UI thread.
    fn find(&mut self, query: String, cx: &mut Context<Self>) {
        let Some(picker) = &mut self.picker else {
            return;
        };
        picker.generation += 1;
        let (generation, pick) = (picker.generation, picker.pick);
        if query.trim().is_empty() {
            picker.found.clear();
            cx.notify();
            return;
        }
        let (source, account) = (self.source.clone(), self.account);
        cx.spawn(async move |this, cx| {
            let read = cx
                .background_spawn(async move {
                    let org = source.organization(account)?;
                    Ok::<_, Failure>(match pick {
                        Pick::Member | Pick::Access(_) => org
                            .recipients(&query)?
                            .into_iter()
                            .map(|r| Found {
                                // A delegate is named by address, as the permission cmdlets take it.
                                id: if matches!(pick, Pick::Access(_)) && !r.address.is_empty() {
                                    r.address.clone()
                                } else {
                                    r.id.clone()
                                },
                                name: shown(&r.display_name, &r.name),
                                detail: r.address,
                            })
                            .collect::<Vec<_>>(),
                        Pick::Group => org
                            .directory_groups(&query)?
                            .into_iter()
                            .map(|g| Found {
                                id: g.dn,
                                name: g.name,
                                detail: if g.mail.is_empty() { g.description } else { g.mail },
                            })
                            .collect(),
                    })
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(picker) = &mut this.picker
                    && picker.generation == generation
                {
                    match read {
                        Ok(found) => picker.found = found,
                        Err(error) => this.note = Some((error, Tone::Bad)),
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Adds what the picker found to the item shown.
    fn choose(&mut self, found: Found, cx: &mut Context<Self>) {
        let (Some(picker), Some(id)) = (&self.picker, self.selected.clone()) else {
            return;
        };
        let pick = picker.pick;
        self.picker = None;
        let name = found.name.clone();
        match pick {
            Pick::Member => self.act(
                "Adicionando o membro…",
                move |org| org.add_member(&id, &found.id),
                move |this, (), cx| {
                    this.extra.members = None;
                    this.read_extra(cx);
                    this.said(format!("{name} entrou no grupo."), cx);
                },
                cx,
            ),
            Pick::Access(right) => self.act(
                "Dando a permissão…",
                move |org| org.set_access(&id, &found.id, right, true),
                move |this, (), cx| {
                    this.extra.access = None;
                    this.load(cx);
                    this.read_extra(cx);
                    this.said(format!("{name} recebeu a permissão."), cx);
                },
                cx,
            ),
            Pick::Group => self.act(
                "Adicionando ao grupo…",
                move |org| {
                    org.membership(&id, &found.id, true)?;
                    org.user(&id)
                },
                move |this, user, cx| {
                    this.replace_user(user);
                    this.said(format!("Adicionado ao grupo {name}."), cx);
                },
                cx,
            ),
        }
    }

    fn remove_member(&mut self, member: Member, cx: &mut Context<Self>) {
        let Some(group) = self.selected.clone() else {
            return;
        };
        let name = shown(&member.display_name, &member.name);
        self.act(
            "Removendo o membro…",
            move |org| org.remove_member(&group, &member.id),
            move |this, (), cx| {
                this.read_extra(cx);
                this.said(format!("{name} saiu do grupo."), cx);
            },
            cx,
        );
    }

    fn revoke(&mut self, right: Right, who: String, cx: &mut Context<Self>) {
        let Some(mailbox) = self.selected.clone() else {
            return;
        };
        self.act(
            "Tirando a permissão…",
            move |org| org.set_access(&mailbox, &who, right, false),
            |this, (), cx| {
                this.load(cx);
                this.read_extra(cx);
                this.said("Permissão retirada.", cx);
            },
            cx,
        );
    }

    fn leave_group(&mut self, group: String, cx: &mut Context<Self>) {
        let Some(dn) = self.selected.clone() else {
            return;
        };
        self.act(
            "Removendo do grupo…",
            move |org| {
                org.membership(&dn, &group, false)?;
                org.user(&dn)
            },
            |this, user, cx| {
                this.replace_user(user);
                this.said("Removido do grupo.", cx);
            },
            cx,
        );
    }

    /// Atualizar: reads the section and the card again.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.note = None;
        self.load(cx);
        self.read_extra(cx);
        cx.notify();
    }
}

/// What a section's read gave.
enum Listing {
    Mailboxes(Vec<Mailbox>),
    Groups(Vec<Group>),
    Contacts(Vec<MailContact>),
    Users(Vec<User>),
}

impl Render for AdminView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("admin")
            .relative()
            .flex()
            .flex_1()
            .min_w_0()
            .size_full()
            .font_family(look::TEXT)
            .text_color(rgb(look::INK))
            .text_size(px(13.))
            .line_height(relative(1.3))
            .child(self.side_pane(cx))
            .child(self.list_pane(cx))
            .child(self.detail_pane(cx))
            .when(self.question.is_some(), |root| root.child(self.question_view(cx)))
            .when(self.resetting.is_some(), |root| root.child(self.reset_view(cx)))
            .when(self.secret.is_some(), |root| root.child(self.secret_view(cx)))
    }
}

/// A display name, or the directory's name when there is none.
fn shown(display: &str, name: &str) -> String {
    if display.trim().is_empty() {
        name.to_owned()
    } else {
        display.to_owned()
    }
}

/// The last part of a canonical name (`corp.example.com/Users/Ana`) or the first of a distinguished one
/// (`CN=Ana,OU=Users,…`): the object's own name.
fn leaf(name: &str) -> String {
    if name.contains('=') {
        pmail_admin::directory::rdn_name(name)
    } else {
        name.rsplit('/').next().unwrap_or(name).to_owned()
    }
}

/// A date and time from the directory or Exchange, as the list writes them.
fn when(at: Option<chrono::NaiveDateTime>) -> String {
    at.map_or_else(|| "nunca".to_owned(), |at| at.format("%d/%m/%Y %H:%M").to_string())
}

/// When something was made: a dash when the server does not say.
fn made(at: Option<chrono::NaiveDateTime>) -> String {
    at.map_or_else(|| "—".to_owned(), |at| at.format("%d/%m/%Y %H:%M").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_object_is_named_by_its_own_part() {
        assert_eq!(
            [
                leaf("exemplo.local/Pessoas/Ana Souza"),
                leaf("CN=Vendas,OU=Grupos,DC=exemplo,DC=local"),
                leaf("Ana"),
            ],
            ["Ana Souza", "Vendas", "Ana"]
        );
    }

    #[test]
    fn a_count_is_said_in_the_sections_words() {
        assert_eq!(
            [Section::Mailboxes.count(1), Section::Users.count(3)],
            ["1 caixa", "3 usuários"]
        );
    }

    #[test]
    fn a_date_never_seen_reads_never() {
        assert_eq!(when(None), "nunca");
    }
}
