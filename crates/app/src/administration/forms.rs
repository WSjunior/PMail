//! The forms that make and change items, with the fields and words of Exchange's admin center (mailboxes, groups,
//! contacts) and of Active Directory Users and Computers (a user's General, Telephones and Organization tabs). A form
//! is a list of entries read back by key; an entry may show only while a choice has a value, as a new person's
//! logon name and password show only for a user mailbox.

use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::InputState;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
    anchored, deferred, div, px, rgb, rgba,
};

use super::{AdminView, Tone, shown};
use crate::icons::icon;
use crate::look;
use crate::organization::{
    ContactFields, Group, GroupChange, MailContact, Mailbox, MailboxChange, MailboxKind, NewGroup, NewMailbox,
    Restriction, User, UserChange,
};

/// What a form makes or changes.
pub(super) enum Kind {
    NewMailbox,
    EditMailbox(Box<Mailbox>),
    NewGroup,
    EditGroup(Box<Group>),
    NewContact,
    EditContact(Box<MailContact>),
    EditUser(Box<User>),
}

/// What Salvar sends.
pub(super) enum Saved {
    NewMailbox(NewMailbox),
    Mailbox(Mailbox, MailboxChange),
    NewGroup(NewGroup),
    Group(Group, GroupChange),
    NewContact(ContactFields),
    Contact(MailContact, ContactFields),
    User(User, UserChange),
}

/// Where a choice's options come from.
#[derive(Clone)]
enum Options {
    Fixed(Vec<(&'static str, &'static str)>),
    /// The organization's units, with Exchange's default first.
    Units,
    /// The mailbox databases, with Exchange's pick first.
    Databases,
}

/// Shown only while the choice `0` has the value `1`.
type Only = Option<(&'static str, &'static str)>;

enum Entry {
    Heading(&'static str),
    Text {
        key: &'static str,
        label: &'static str,
        input: Entity<InputState>,
        only: Only,
    },
    Check {
        key: &'static str,
        label: &'static str,
        on: bool,
        only: Only,
    },
    Choice {
        key: &'static str,
        label: &'static str,
        options: Options,
        value: String,
        only: Only,
    },
}

/// A form being filled.
pub(super) struct Form {
    pub(super) kind: Kind,
    entries: Vec<Entry>,
    /// The choice whose list is open.
    open: Option<&'static str>,
}

const RESTRICTIONS: [(&str, &str); 3] = [
    ("Open", "Aberto"),
    ("Closed", "Fechado"),
    ("ApprovalRequired", "Aprovação do proprietário"),
];

/// A size as typed in the quota fields: Exchange's text up to its byte count (`2 GB`, `Unlimited`).
fn quota(written: &str) -> String {
    written.split(" (").next().unwrap_or_default().trim().to_owned()
}

/// Builds a form's entries.
struct Builder<'a, 'w> {
    entries: Vec<Entry>,
    window: &'w mut Window,
    cx: &'a mut App,
    only: Only,
}

impl Builder<'_, '_> {
    fn heading(&mut self, title: &'static str) {
        self.entries.push(Entry::Heading(title));
    }

    fn text(&mut self, key: &'static str, label: &'static str, value: &str, hint: &'static str) {
        self.field(key, label, value, hint, false);
    }

    fn field(&mut self, key: &'static str, label: &'static str, value: &str, hint: &'static str, masked: bool) {
        let value = value.to_owned();
        let input = self.cx.new(|cx| {
            InputState::new(self.window, cx)
                .placeholder(hint)
                .masked(masked)
                .default_value(value)
        });
        self.entries.push(Entry::Text {
            key,
            label,
            input,
            only: self.only,
        });
    }

    fn check(&mut self, key: &'static str, label: &'static str, on: bool) {
        self.entries.push(Entry::Check {
            key,
            label,
            on,
            only: self.only,
        });
    }

    fn choice(&mut self, key: &'static str, label: &'static str, options: Options, value: &str) {
        self.entries.push(Entry::Choice {
            key,
            label,
            options,
            value: value.to_owned(),
            only: self.only,
        });
    }
}

impl Form {
    #[expect(clippy::too_many_lines, reason = "each form's fields, in the order they are drawn")]
    pub(super) fn new(kind: Kind, window: &mut Window, cx: &mut App) -> Self {
        let mut b = Builder {
            entries: Vec::new(),
            window,
            cx,
            only: None,
        };
        match &kind {
            Kind::NewMailbox => {
                b.choice(
                    "kind",
                    "Tipo",
                    Options::Fixed(vec![
                        ("User", "Usuário"),
                        ("Shared", "Compartilhada"),
                        ("Room", "Sala"),
                        ("Equipment", "Equipamento"),
                    ]),
                    "User",
                );
                b.heading("Identificação");
                b.only = Some(("kind", "User"));
                b.text("first", "Nome", "", "");
                b.text("last", "Sobrenome", "", "");
                b.only = None;
                b.text("display", "Nome de exibição", "", "Vazio: o nome e o sobrenome");
                b.text("name", "Nome no AD", "", "Vazio: o nome de exibição");
                b.text("alias", "Alias", "", "Vazio: o Exchange monta");
                b.text("address", "Endereço de email", "", "Vazio: pela política de endereços");
                b.heading("Conta");
                b.only = Some(("kind", "User"));
                b.text("account", "Nome de logon", "", "nome.sobrenome");
                b.field("password", "Senha", "", "Vazio: o PMail gera uma senha forte", true);
                b.check("must_change", "Exigir troca de senha no próximo logon", true);
                b.only = None;
                b.choice("unit", "Unidade organizacional", Options::Units, "");
                b.choice("database", "Banco de dados", Options::Databases, "");
            }
            Kind::EditMailbox(m) => {
                b.heading("Geral");
                b.text("display", "Nome de exibição", &m.display_name, "");
                b.text("alias", "Alias", &m.alias, "");
                b.check("hidden", "Ocultar das listas de endereços", m.hidden);
                if matches!(m.kind, MailboxKind::User | MailboxKind::Shared) {
                    b.choice(
                        "kind",
                        "Tipo",
                        Options::Fixed(vec![("User", "Usuário"), ("Shared", "Compartilhada")]),
                        if m.kind == MailboxKind::Shared {
                            "Shared"
                        } else {
                            "User"
                        },
                    );
                }
                b.heading("Endereços de email");
                b.text("address", "Principal", &m.address, "");
                b.text(
                    "others",
                    "Outros",
                    &pmail_admin::exchange::other_addresses(m).join(", "),
                    "Separados por vírgula",
                );
                b.heading("Encaminhamento");
                b.text("forward_to", "Encaminhar para", &m.forward_to, "Alguém da organização");
                b.text(
                    "forward_smtp",
                    "Ou para o endereço",
                    &m.forward_smtp,
                    "Endereço externo",
                );
                b.check(
                    "keep_forwarded",
                    "Entregar na caixa e no endereço de encaminhamento",
                    m.keep_forwarded,
                );
                b.heading("Cotas");
                b.check(
                    "database_quotas",
                    "Usar as cotas padrão do banco de dados",
                    m.database_quotas,
                );
                b.only = Some(("database_quotas", "no"));
                b.text(
                    "warning",
                    "Emitir aviso em",
                    &quota(&m.warning_quota),
                    "2 GB ou Unlimited",
                );
                b.text("send", "Proibir envio em", &quota(&m.send_quota), "");
                b.text(
                    "receive",
                    "Proibir envio e recebimento em",
                    &quota(&m.receive_quota),
                    "",
                );
                b.only = None;
            }
            Kind::NewGroup => {
                b.text("name", "Nome", "", "");
                b.text("display", "Nome de exibição", "", "Vazio: o nome");
                b.text("alias", "Alias", "", "Vazio: o Exchange monta");
                b.text("address", "Endereço de email", "", "Vazio: pela política de endereços");
                b.check("security", "Grupo de segurança habilitado para email", false);
                b.choice("unit", "Unidade organizacional", Options::Units, "");
                b.text(
                    "owners",
                    "Proprietários",
                    "",
                    "Vazio: você. Separados por ponto e vírgula",
                );
                b.text("members", "Membros", "", "Separados por ponto e vírgula");
                b.heading("Associação");
                b.choice("join", "Ingresso", Options::Fixed(RESTRICTIONS.to_vec()), "Closed");
                b.choice("depart", "Saída", Options::Fixed(RESTRICTIONS.to_vec()), "Open");
                b.heading("Entrega");
                b.check("internal", "Só remetentes da organização", true);
                b.check("hidden", "Ocultar das listas de endereços", false);
            }
            Kind::EditGroup(g) => {
                b.text("display", "Nome de exibição", &g.display_name, "");
                b.text("alias", "Alias", &g.alias, "");
                b.text("address", "Endereço de email", &g.address, "");
                b.text(
                    "owners",
                    "Proprietários",
                    &g.owners.join("; "),
                    "Separados por ponto e vírgula",
                );
                b.heading("Associação");
                b.choice("join", "Ingresso", Options::Fixed(RESTRICTIONS.to_vec()), g.join.name());
                b.choice(
                    "depart",
                    "Saída",
                    Options::Fixed(RESTRICTIONS.to_vec()),
                    g.depart.name(),
                );
                b.heading("Entrega");
                b.check("internal", "Só remetentes da organização", g.internal_only);
                b.check("hidden", "Ocultar das listas de endereços", g.hidden);
            }
            Kind::NewContact => {
                b.text("first", "Nome", "", "");
                b.text("last", "Sobrenome", "", "");
                b.text("display", "Nome de exibição", "", "Vazio: o nome e o sobrenome");
                b.text("name", "Nome no AD", "", "Vazio: o nome de exibição");
                b.text("alias", "Alias", "", "Vazio: o Exchange monta");
                b.text("external", "Endereço de email externo", "", "alguem@fora.com");
                b.choice("unit", "Unidade organizacional", Options::Units, "");
                b.check("hidden", "Ocultar das listas de endereços", false);
            }
            Kind::EditContact(c) => {
                b.text("display", "Nome de exibição", &c.display_name, "");
                b.text("alias", "Alias", &c.alias, "");
                b.text("external", "Endereço de email externo", &c.external, "");
                b.check("hidden", "Ocultar das listas de endereços", c.hidden);
            }
            Kind::EditUser(u) => {
                b.heading("Geral");
                b.text("first", "Nome", &u.first, "");
                b.text("last", "Sobrenome", &u.last, "");
                b.text("display", "Nome de exibição", &u.display_name, "");
                b.text("description", "Descrição", &u.description, "");
                b.text("office", "Escritório", &u.office, "");
                b.heading("Telefones");
                b.text("phone", "Telefone", &u.phone, "");
                b.text("mobile", "Celular", &u.mobile, "");
                b.heading("Organização");
                b.text("title", "Cargo", &u.title, "");
                b.text("department", "Departamento", &u.department, "");
                b.text("company", "Empresa", &u.company, "");
            }
        }
        let entries = b.entries;
        Self {
            kind,
            entries,
            open: None,
        }
    }

    /// Puts the cursor in the first field.
    pub(super) fn focus(&self, window: &mut Window, cx: &mut App) {
        if let Some(input) = self.entries.iter().find_map(|e| match e {
            Entry::Text { input, .. } => Some(input),
            _ => None,
        }) {
            input.update(cx, |input, cx| input.focus(window, cx));
        }
    }

    fn title(&self) -> String {
        match &self.kind {
            Kind::NewMailbox => "Nova caixa de correio".to_owned(),
            Kind::NewGroup => "Novo grupo de distribuição".to_owned(),
            Kind::NewContact => "Novo contato de email".to_owned(),
            Kind::EditMailbox(m) => shown(&m.display_name, &m.name),
            Kind::EditGroup(g) => shown(&g.display_name, &g.name),
            Kind::EditContact(c) => shown(&c.display_name, &c.name),
            Kind::EditUser(u) => shown(&u.display_name, &u.name),
        }
    }

    fn text(&self, key: &str, cx: &App) -> String {
        self.entries
            .iter()
            .find_map(|e| match e {
                Entry::Text { key: k, input, .. } if *k == key => Some(input.read(cx).value().trim().to_owned()),
                _ => None,
            })
            .unwrap_or_default()
    }

    fn on(&self, key: &str) -> bool {
        self.entries
            .iter()
            .any(|e| matches!(e, Entry::Check { key: k, on: true, .. } if *k == key))
    }

    fn choice(&self, key: &str) -> String {
        self.entries
            .iter()
            .find_map(|e| match e {
                Entry::Choice { key: k, value, .. } if *k == key => Some(value.clone()),
                _ => None,
            })
            .unwrap_or_default()
    }

    /// Whether an entry shown only under a condition shows now.
    fn shows(&self, only: Only) -> bool {
        only.is_none_or(|(key, value)| {
            let check = self.entries.iter().find_map(|e| match e {
                Entry::Check { key: k, on, .. } if *k == key => Some(if *on { "yes" } else { "no" }),
                _ => None,
            });
            check.map_or_else(|| self.choice(key) == value, |state| state == value)
        })
    }

    fn set_check(&mut self, key: &str, to: bool) {
        for entry in &mut self.entries {
            if let Entry::Check { key: k, on, .. } = entry
                && *k == key
            {
                *on = to;
            }
        }
    }

    fn set_choice(&mut self, key: &str, to: &str) {
        for entry in &mut self.entries {
            if let Entry::Choice { key: k, value, .. } = entry
                && *k == key
            {
                to.clone_into(value);
            }
        }
        self.open = None;
    }

    /// What Salvar sends, or why the form cannot be kept.
    #[expect(clippy::too_many_lines, reason = "each form's fields, in the order they are kept")]
    pub(super) fn saved(&self, cx: &App) -> Result<Saved, String> {
        let t = |key: &str| self.text(key, cx);
        let split = |key: &str, by: char| -> Vec<String> {
            t(key)
                .split(by)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect()
        };
        Ok(match &self.kind {
            Kind::NewMailbox => {
                let kind = match self.choice("kind").as_str() {
                    "Shared" => MailboxKind::Shared,
                    "Room" => MailboxKind::Room,
                    "Equipment" => MailboxKind::Equipment,
                    _ => MailboxKind::User,
                };
                let person = kind == MailboxKind::User;
                let (first, last) = if person {
                    (t("first"), t("last"))
                } else {
                    (String::new(), String::new())
                };
                let display = if t("display").is_empty() {
                    pmail_core::Contact::joined_name(&first, &last)
                } else {
                    t("display")
                };
                if display.is_empty() {
                    return Err("Dê um nome de exibição à caixa.".into());
                }
                if person && t("account").is_empty() {
                    return Err("Digite o nome de logon da conta.".into());
                }
                Saved::NewMailbox(NewMailbox {
                    kind,
                    first,
                    last,
                    display_name: display,
                    name: t("name"),
                    alias: t("alias"),
                    account: if person { t("account") } else { String::new() },
                    user_principal: String::new(),
                    address: t("address"),
                    unit: self.choice("unit"),
                    password: if person {
                        self.text("password", cx)
                    } else {
                        String::new()
                    },
                    must_change: person && self.on("must_change"),
                    database: self.choice("database"),
                })
            }
            Kind::EditMailbox(m) => {
                if t("address").is_empty() {
                    return Err("A caixa precisa de um endereço principal.".into());
                }
                let kind = match self.choice("kind").as_str() {
                    "Shared" => Some(MailboxKind::Shared),
                    "User" => Some(MailboxKind::User),
                    _ => None,
                };
                Saved::Mailbox(
                    (**m).clone(),
                    MailboxChange {
                        display_name: t("display"),
                        alias: t("alias"),
                        address: t("address"),
                        other_addresses: split("others", ','),
                        hidden: self.on("hidden"),
                        forward_to: t("forward_to"),
                        forward_smtp: t("forward_smtp"),
                        keep_forwarded: self.on("keep_forwarded"),
                        kind,
                        database_quotas: self.on("database_quotas"),
                        warning_quota: t("warning"),
                        send_quota: t("send"),
                        receive_quota: t("receive"),
                    },
                )
            }
            Kind::NewGroup => {
                if t("name").is_empty() {
                    return Err("Dê um nome ao grupo.".into());
                }
                Saved::NewGroup(NewGroup {
                    name: t("name"),
                    display_name: t("display"),
                    alias: t("alias"),
                    address: t("address"),
                    security: self.on("security"),
                    unit: self.choice("unit"),
                    owners: split("owners", ';'),
                    members: split("members", ';'),
                    join: Restriction::parse(&self.choice("join")),
                    depart: Restriction::parse(&self.choice("depart")),
                    internal_only: self.on("internal"),
                    hidden: self.on("hidden"),
                })
            }
            Kind::EditGroup(g) => Saved::Group(
                (**g).clone(),
                GroupChange {
                    display_name: t("display"),
                    alias: t("alias"),
                    address: t("address"),
                    owners: split("owners", ';'),
                    join: Restriction::parse(&self.choice("join")),
                    depart: Restriction::parse(&self.choice("depart")),
                    internal_only: self.on("internal"),
                    hidden: self.on("hidden"),
                },
            ),
            Kind::NewContact => {
                if t("external").is_empty() {
                    return Err("Digite o endereço de email externo.".into());
                }
                let display = if t("display").is_empty() {
                    pmail_core::Contact::joined_name(&t("first"), &t("last"))
                } else {
                    t("display")
                };
                if display.is_empty() {
                    return Err("Dê um nome ao contato.".into());
                }
                Saved::NewContact(ContactFields {
                    first: t("first"),
                    last: t("last"),
                    display_name: display,
                    name: t("name"),
                    alias: t("alias"),
                    external: t("external"),
                    unit: self.choice("unit"),
                    hidden: self.on("hidden"),
                })
            }
            Kind::EditContact(c) => {
                if t("external").is_empty() {
                    return Err("Digite o endereço de email externo.".into());
                }
                Saved::Contact(
                    (**c).clone(),
                    ContactFields {
                        display_name: t("display"),
                        alias: t("alias"),
                        external: t("external"),
                        hidden: self.on("hidden"),
                        ..ContactFields::default()
                    },
                )
            }
            Kind::EditUser(u) => Saved::User(
                (**u).clone(),
                UserChange {
                    display_name: t("display"),
                    first: t("first"),
                    last: t("last"),
                    title: t("title"),
                    department: t("department"),
                    company: t("company"),
                    office: t("office"),
                    phone: t("phone"),
                    mobile: t("mobile"),
                    description: t("description"),
                },
            ),
        })
    }
}

/// The form's label column.
const LABELS: look::Labels = look::Labels::Start(180.);

impl AdminView {
    pub(super) fn form_view(&self, form: &Form, cx: &mut Context<Self>) -> AnyElement {
        let entries: Vec<AnyElement> = form
            .entries
            .iter()
            .filter(|entry| match entry {
                Entry::Heading(_) => true,
                Entry::Text { only, .. } | Entry::Check { only, .. } | Entry::Choice { only, .. } => form.shows(*only),
            })
            .map(|entry| self.entry(form, entry, cx))
            .collect();
        let title = form.title();
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .id("admin-form")
                    .test_support()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(32.))
                    .py(px(24.))
                    .gap(px(10.))
                    .child(
                        div()
                            .id("admin-form-heading")
                            .test_support()
                            .aria_label(title.clone())
                            .pb(px(6.))
                            .text_size(px(20.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .children(entries),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(32.))
                    .py(px(14.))
                    .border_t_1()
                    .border_color(rgba(0x1428500f))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .when_some(self.note.clone(), |d, (text, tone)| {
                                d.child(note_line("admin-form-note", text, tone))
                            }),
                    )
                    .child(
                        look::plain_button("admin-form-cancel", "Cancelar")
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.cancel_form(cx))),
                    )
                    .child(
                        look::accent_button("admin-form-save", "Salvar")
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.save(cx))),
                    ),
            )
            .into_any_element()
    }

    fn entry(&self, form: &Form, entry: &Entry, cx: &mut Context<Self>) -> AnyElement {
        match entry {
            Entry::Heading(title) => look::heading(title).pt(px(12.)).into_any_element(),
            Entry::Text { key, label, input, .. } => {
                look::form_row(label, look::field(input, format!("admin-form-{key}")), LABELS, false).into_any_element()
            }
            Entry::Check { key, label, on, .. } => {
                let key = *key;
                div()
                    .pl(px(194.))
                    .py(px(2.))
                    .child(
                        Checkbox::new(SharedString::from(format!("admin-form-{key}")))
                            .label(*label)
                            .checked(*on)
                            .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                                if let Some(form) = &mut this.form {
                                    form.set_check(key, *checked);
                                }
                                cx.notify();
                            })),
                    )
                    .into_any_element()
            }
            Entry::Choice {
                key,
                label,
                options,
                value,
                ..
            } => self.choice_row(form, key, label, options, value, cx),
        }
    }

    /// A choice: a few options side by side, or a list that opens for the units and databases.
    #[expect(clippy::too_many_lines, reason = "both kinds of choice read as they are drawn")]
    fn choice_row(
        &self,
        form: &Form,
        key: &'static str,
        label: &'static str,
        options: &Options,
        value: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let control: AnyElement = match options {
            Options::Fixed(options) => div()
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .children(options.iter().map(|&(option, text)| {
                    let active = option == value;
                    div()
                        .id(SharedString::from(format!("admin-form-{key}-{option}")))
                        .test_support()
                        .aria_label(text)
                        .px(px(12.))
                        .h(px(28.))
                        .flex()
                        .items_center()
                        .rounded_full()
                        .text_size(px(12.5))
                        .cursor_pointer()
                        .when(active, |b| b.bg(rgb(look::BLUE)).text_color(rgb(0xffffff)))
                        .when(!active, |b| {
                            b.bg(rgba(0x1428500f))
                                .text_color(rgb(look::SLATE))
                                .hover(|b| b.bg(rgba(0x1428501a)))
                        })
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if let Some(form) = &mut this.form {
                                form.set_choice(key, option);
                            }
                            cx.notify();
                        }))
                        .child(text)
                }))
                .into_any_element(),
            Options::Units | Options::Databases => {
                let (default, values): (&str, Vec<(String, String)>) = if matches!(options, Options::Units) {
                    (
                        "Padrão do Exchange",
                        self.units.iter().map(|u| (u.path.clone(), u.path.clone())).collect(),
                    )
                } else {
                    (
                        "Escolhido pelo Exchange",
                        self.databases.iter().map(|d| (d.clone(), d.clone())).collect(),
                    )
                };
                let shown = if value.is_empty() {
                    default.to_owned()
                } else {
                    value.to_owned()
                };
                let menu = (form.open == Some(key)).then(|| {
                    let items = std::iter::once((String::new(), default.to_owned()))
                        .chain(values)
                        .enumerate()
                        .map(|(n, (option, text))| {
                            look::menu_item(SharedString::from(format!("admin-form-{key}-{n}")), text).on_click(
                                cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    if let Some(form) = &mut this.form {
                                        form.set_choice(key, &option);
                                    }
                                    cx.notify();
                                }),
                            )
                        });
                    div().relative().h_0().child(
                        deferred(
                            anchored().snap_to_window_with_margin(px(8.)).child(
                                look::menu(SharedString::from(format!("admin-form-{key}-menu")))
                                    .max_h(px(320.))
                                    .overflow_y_scroll()
                                    .children(items)
                                    .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                                        if let Some(form) = &mut this.form {
                                            form.open = None;
                                        }
                                        cx.notify();
                                    })),
                            ),
                        )
                        .with_priority(1),
                    )
                });
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div().flex().child(
                            look::plain_button(SharedString::from(format!("admin-form-{key}")), shown)
                                .gap(px(6.))
                                .child(icon("chevron", look::MUTED, 12.))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    if let Some(form) = &mut this.form {
                                        form.open = if form.open == Some(key) { None } else { Some(key) };
                                    }
                                    cx.notify();
                                })),
                        ),
                    )
                    .children(menu)
                    .into_any_element()
            }
        };
        look::form_row(label, control, LABELS, false).into_any_element()
    }
}

/// A note in a form's or a card's footer: grey while it waits, green when it went through, red when not.
pub(super) fn note_line(id: &'static str, text: String, tone: Tone) -> impl IntoElement {
    div()
        .id(id)
        .test_support()
        .aria_label(text.clone())
        .text_size(px(12.5))
        .text_color(rgb(match tone {
            Tone::Wait => look::LABEL,
            Tone::Good => 0x15803d,
            Tone::Bad => 0xb91c1c,
        }))
        .child(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quota_is_typed_without_its_byte_count() {
        assert_eq!(
            [quota("1.9 GB (2,040,109,465 bytes)"), quota("Unlimited")],
            ["1.9 GB", "Unlimited"]
        );
    }
}
