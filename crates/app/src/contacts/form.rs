//! The contact form, with the fields of Thunderbird's vCard editor that a contact keeps, in its order: the names,
//! the display name and nickname, the email addresses (the first is the default), the postal address, the phone
//! numbers, the birthday, the notes, then the title and organization. As Thunderbird, it takes a contact only with a
//! name, an address or an organization, and the display name is the first and last names when none was typed.

use gpui_kit::component::input::{InputState, Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Div, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
    Window, div, px, rgb, rgba,
};

use super::{ContactsView, birthday_from, birthday_parts, default_name};
use crate::icons::icon;
use crate::look;
use crate::source::Contact;

/// Thunderbird's refusal of a contact with nothing to find it by.
const MISSING: &str = "Você deve inserir pelo menos um dos seguintes itens: Endereço de email, primeiro nome, \
                       último nome, nome de exibição ou organização.";

/// A contact being made (`id` none) or edited, field by field.
pub(super) struct Form {
    pub(super) id: Option<i64>,
    /// The book it is kept in.
    pub(super) book: i64,
    uid: String,
    first: Entity<InputState>,
    last: Entity<InputState>,
    name: Entity<InputState>,
    nickname: Entity<InputState>,
    emails: Vec<Entity<InputState>>,
    address: Entity<InputState>,
    phones: Vec<Entity<InputState>>,
    day: Entity<InputState>,
    month: Entity<InputState>,
    year: Entity<InputState>,
    notes: Entity<TextareaState>,
    title: Entity<InputState>,
    organization: Entity<InputState>,
    /// Why Salvar was refused.
    pub(super) note: Option<String>,
}

fn input(value: &str, hint: &'static str, window: &mut Window, cx: &mut App) -> Entity<InputState> {
    let value = value.to_owned();
    cx.new(|cx| InputState::new(window, cx).placeholder(hint).default_value(value))
}

fn text(input: &Entity<InputState>, cx: &App) -> String {
    input.read(cx).value().trim().to_owned()
}

impl Form {
    /// The form filled with `contact`; a new contact starts with one empty address line, as Thunderbird's does.
    pub(super) fn new(id: Option<i64>, book: i64, contact: &Contact, window: &mut Window, cx: &mut App) -> Self {
        let mut emails: Vec<Entity<InputState>> = contact.emails.iter().map(|e| input(e, "", window, cx)).collect();
        if emails.is_empty() {
            emails.push(input("", "", window, cx));
        }
        let phones = contact.phones.iter().map(|p| input(p, "", window, cx)).collect();
        let (day, month, year) = birthday_parts(&contact.birthday);
        let notes = contact.notes.clone();
        Self {
            id,
            book,
            uid: contact.uid.clone(),
            first: input(&contact.first, "", window, cx),
            last: input(&contact.last, "", window, cx),
            name: input(&contact.name, "Nome de exibição", window, cx),
            nickname: input(&contact.nickname, "", window, cx),
            emails,
            address: input(&contact.address, "", window, cx),
            phones,
            day: input(&day, "Dia", window, cx),
            month: input(&month, "Mês", window, cx),
            year: input(&year, "Ano", window, cx),
            notes: cx.new(|cx| TextareaState::new(window, cx).default_value(notes)),
            title: input(&contact.title, "Título do emprego", window, cx),
            organization: input(&contact.organization, "Nome da empresa", window, cx),
            note: None,
        }
    }

    /// Puts the cursor in the first name.
    pub(super) fn focus(&self, window: &mut Window, cx: &mut App) {
        self.first.update(cx, |first, cx| first.focus(window, cx));
    }

    /// The contact the fields make, or why Thunderbird would not keep it.
    pub(super) fn contact(&self, cx: &App) -> Result<Contact, String> {
        let lines = |inputs: &[Entity<InputState>]| -> Vec<String> {
            inputs.iter().map(|i| text(i, cx)).filter(|t| !t.is_empty()).collect()
        };
        let (first, last, typed) = (text(&self.first, cx), text(&self.last, cx), text(&self.name, cx));
        let emails = lines(&self.emails);
        let organization = text(&self.organization, cx);
        if first.is_empty() && last.is_empty() && typed.is_empty() && emails.is_empty() && organization.is_empty() {
            return Err(MISSING.to_owned());
        }
        let birthday = birthday_from(&text(&self.day, cx), &text(&self.month, cx), &text(&self.year, cx))
            .ok_or_else(|| "Confira a data de nascimento: dia, mês e ano.".to_owned())?;
        let name = if typed.is_empty() {
            default_name(&first, &last)
        } else {
            typed
        };
        Ok(Contact {
            uid: self.uid.clone(),
            name,
            first,
            last,
            nickname: text(&self.nickname, cx),
            emails,
            phones: lines(&self.phones),
            organization,
            title: text(&self.title, cx),
            address: text(&self.address, cx),
            birthday,
            notes: self.notes.read(cx).value().trim().to_owned(),
        })
    }
}

/// The lines of the form that repeat.
#[derive(Clone, Copy)]
enum Lines {
    Emails,
    Phones,
}

impl Lines {
    const fn key(self) -> &'static str {
        match self {
            Self::Emails => "email",
            Self::Phones => "phone",
        }
    }

    fn of(self, form: &mut Form) -> &mut Vec<Entity<InputState>> {
        match self {
            Self::Emails => &mut form.emails,
            Self::Phones => &mut form.phones,
        }
    }
}

impl ContactsView {
    #[expect(clippy::too_many_lines, reason = "the form reads top to bottom as it is drawn")]
    pub(super) fn form_view(&self, form: &Form, cx: &mut Context<Self>) -> AnyElement {
        let heading = if form.id.is_some() {
            let first = form.first.read(cx).value().to_string();
            let last = form.last.read(cx).value().to_string();
            let typed = form.name.read(cx).value().trim().to_owned();
            if typed.is_empty() {
                default_name(&first, &last)
            } else {
                typed
            }
        } else {
            "Novo contato".to_owned()
        };
        let book = self
            .books
            .iter()
            .find(|b| b.id == form.book)
            .map_or_else(String::new, |b| b.name.clone());
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .id("contact-form")
                    .test_support()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(32.))
                    .py(px(24.))
                    .gap(px(18.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .id("contact-form-heading")
                                    .test_support()
                                    .aria_label(heading.clone())
                                    .text_size(px(20.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(heading),
                            )
                            .when(form.id.is_none(), |head| {
                                head.child(
                                    div()
                                        .text_size(px(12.5))
                                        .text_color(rgb(look::MUTED))
                                        .child(format!("Adicionar a: {book}")),
                                )
                            }),
                    )
                    .child(
                        group(None)
                            .child(line("Primeiro nome", look::field(&form.first, "contact-form-first")))
                            .child(line("Sobrenome", look::field(&form.last, "contact-form-last")))
                            .child(line("Nome de exibição", look::field(&form.name, "contact-form-name")))
                            .child(line("Apelido", look::field(&form.nickname, "contact-form-nickname"))),
                    )
                    .child(Self::lines_group(form, Lines::Emails, cx))
                    .child(
                        group(Some("Endereços"))
                            .child(line("Endereço", look::field(&form.address, "contact-form-address"))),
                    )
                    .child(Self::lines_group(form, Lines::Phones, cx))
                    .child(
                        group(Some("Datas especiais")).child(line(
                            "Data de nascimento",
                            div()
                                .flex()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .w(px(64.))
                                        .child(look::field(&form.day, "contact-form-birthday-day")),
                                )
                                .child(
                                    div()
                                        .w(px(64.))
                                        .child(look::field(&form.month, "contact-form-birthday-month")),
                                )
                                .child(
                                    div()
                                        .w(px(88.))
                                        .child(look::field(&form.year, "contact-form-birthday-year")),
                                ),
                        )),
                    )
                    .child(
                        group(Some("Notas")).child(
                            div()
                                .id("contact-form-notes")
                                .test_support()
                                .aria_label("Notas")
                                .h(px(88.))
                                .rounded(px(9.))
                                .border_1()
                                .border_color(rgba(0x14285029))
                                .p(px(4.))
                                .child(Textarea::new(&form.notes).appearance(false).h_full()),
                        ),
                    )
                    .child(
                        group(Some("Propriedades organizacionais"))
                            .child(line("Título", look::field(&form.title, "contact-form-title")))
                            .child(line(
                                "Organização",
                                look::field(&form.organization, "contact-form-organization"),
                            )),
                    ),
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
                    .child(div().flex_1().min_w_0().when_some(form.note.clone(), |d, note| {
                        d.child(
                            div()
                                .id("contact-form-note")
                                .test_support()
                                .aria_label(note.clone())
                                .text_size(px(12.5))
                                .text_color(rgb(look::ORANGE))
                                .child(note),
                        )
                    }))
                    .child(
                        look::plain_button("contact-form-cancel", "Cancelar")
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.cancel_form(cx))),
                    )
                    .child(
                        look::accent_button("contact-form-save", "Salvar")
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.save(cx))),
                    ),
            )
            .into_any_element()
    }

    /// The email addresses or phone numbers, a line each with its Remover, and the button that adds one.
    fn lines_group(form: &Form, lines: Lines, cx: &mut Context<Self>) -> Div {
        let (title, add, inputs) = match lines {
            Lines::Emails => ("Endereços de email", "Adicionar endereço de email", &form.emails),
            Lines::Phones => ("Números de telefone", "Adicionar número de telefone", &form.phones),
        };
        let key = lines.key();
        let rows: Vec<AnyElement> = inputs
            .iter()
            .enumerate()
            .map(|(i, input)| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(look::field(input, format!("contact-form-{key}-{i}"))),
                    )
                    .when(matches!(lines, Lines::Emails) && i == 0 && inputs.len() > 1, |row| {
                        row.child(div().text_size(px(11.)).text_color(rgb(look::MUTED)).child("Padrão"))
                    })
                    .child(
                        div()
                            .id(SharedString::from(format!("contact-form-{key}-remove-{i}")))
                            .test_support()
                            .aria_label("Remover")
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(26.))
                            .rounded(px(7.))
                            .cursor_pointer()
                            .hover(|b| b.bg(rgba(0x2f6bff1a)))
                            .tooltip(|window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new("Remover").build(window, cx)
                            })
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if let Some(form) = &mut this.form {
                                    let inputs = lines.of(form);
                                    if i < inputs.len() {
                                        inputs.remove(i);
                                    }
                                }
                                cx.notify();
                            }))
                            .child(icon("close", look::MUTED, 13.)),
                    )
                    .into_any_element()
            })
            .collect();
        group(Some(title)).children(rows).child(div().flex().child(
            look::plain_button(format!("contact-form-{key}-add"), add).on_click(cx.listener(
                move |this, _: &ClickEvent, window, cx| {
                    if let Some(form) = &mut this.form {
                        let line = input("", "", window, cx);
                        line.update(cx, |line, cx| line.focus(window, cx));
                        lines.of(form).push(line);
                    }
                    cx.notify();
                },
            )),
        ))
    }
}

/// One of the form's fieldsets, with its heading when it has one.
fn group(title: Option<&'static str>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .when_some(title, |group, title| group.child(look::heading(title)))
}

/// The form's label column: 150 wide, the labels at its start.
const LABELS: look::Labels = look::Labels::Start(150.);

/// A field with its label before it, as the settings lay theirs out.
fn line(label: &'static str, control: impl IntoElement) -> Div {
    look::form_row(label, control, LABELS, false)
}
