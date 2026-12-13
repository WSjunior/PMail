//! The contact's card, as Thunderbird's details pane lays it out: the initials, name, nickname and primary address,
//! Escrever and Editar, then the addresses, phone numbers, postal address, notes and Outras informações. Excluir
//! asks Thunderbird's question first.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, ClickEvent, Context, Div, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div, px, rgb, rgba,
};

use super::{ContactsView, birthday_text, display_name};
use crate::icons::icon;
use crate::look;

impl ContactsView {
    /// The right pane: the form while a contact is made or edited, else the picked contact's card.
    pub(super) fn detail_pane(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let content: AnyElement = if let Some(form) = &self.form {
            self.form_view(form, cx)
        } else if self.chosen().is_some() {
            self.card(cx)
        } else {
            div()
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .child(icon("contacts", 0xc3cede, 44.))
                .into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(rgb(0xffffff))
            .child(content)
    }

    #[expect(clippy::too_many_lines, reason = "the card reads top to bottom as it is drawn")]
    fn card(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(stored) = self.chosen() else {
            return div().into_any_element();
        };
        let c = &stored.contact;
        let name = display_name(stored);
        let primary = c.emails.first().cloned().unwrap_or_default();
        let writable = self.writable(stored);
        let mut other: Vec<AnyElement> = Vec::new();
        if !c.birthday.is_empty() {
            other.push(entry(
                "contact-card-birthday",
                Some("Data de nascimento"),
                &birthday_text(&c.birthday),
                false,
            ));
        }
        if !c.title.is_empty() {
            other.push(entry("contact-card-title", Some("Título"), &c.title, false));
        }
        if !c.organization.is_empty() {
            other.push(entry(
                "contact-card-organization",
                Some("Organização"),
                &c.organization,
                false,
            ));
        }
        div()
            .id("contact-card")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(32.))
            .py(px(28.))
            .gap(px(22.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .child(look::avatar(&name, &primary, 64.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                div()
                                    .id("contact-card-name")
                                    .test_support()
                                    .aria_label(name.clone())
                                    .text_size(px(20.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(name.clone()),
                            )
                            .when(!c.nickname.is_empty(), |d| {
                                d.child(
                                    div()
                                        .id("contact-card-nickname")
                                        .test_support()
                                        .aria_label(c.nickname.clone())
                                        .text_size(px(13.))
                                        .text_color(rgb(look::MUTED))
                                        .child(c.nickname.clone()),
                                )
                            })
                            .when(!primary.is_empty(), |d| {
                                d.child(
                                    div()
                                        .text_size(px(13.))
                                        .text_color(rgb(look::LABEL))
                                        .child(primary.clone()),
                                )
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .when(!primary.is_empty(), |actions| {
                        actions.child(
                            look::accent_button("contact-card-write", "Escrever")
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.write(cx))),
                        )
                    })
                    .when(writable, |actions| {
                        actions
                            .child(
                                look::plain_button("contact-card-edit", "Editar")
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.edit(window, cx))),
                            )
                            .child(
                                look::plain_button("contact-card-delete", "Excluir")
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.ask_delete(cx))),
                            )
                    }),
            )
            .when(!c.emails.is_empty(), |card| {
                card.child(section(
                    "Endereços de email",
                    c.emails
                        .iter()
                        .enumerate()
                        .map(|(i, e)| entry(&format!("contact-card-email-{i}"), None, e, false))
                        .collect(),
                ))
            })
            .when(!c.phones.is_empty(), |card| {
                card.child(section(
                    "Números de telefone",
                    c.phones
                        .iter()
                        .enumerate()
                        .map(|(i, p)| entry(&format!("contact-card-phone-{i}"), None, p, true))
                        .collect(),
                ))
            })
            .when(!c.address.is_empty(), |card| {
                card.child(section(
                    "Endereços",
                    vec![entry("contact-card-address", None, &c.address, false)],
                ))
            })
            .when(!c.notes.is_empty(), |card| {
                card.child(section(
                    "Notas",
                    vec![entry("contact-card-notes", None, &c.notes, false)],
                ))
            })
            .when(!other.is_empty(), |card| {
                card.child(section("Outras informações", other))
            })
            .into_any_element()
    }

    /// Thunderbird's question before a contact goes.
    pub(super) fn question(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let name = self.chosen().map_or_else(String::new, display_name);
        let question = format!("Tem certeza que quer excluir o contato {name}?");
        div()
            .id("contact-delete-shade")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x0f172a33))
            .occlude()
            .child(
                div()
                    .id("contact-delete")
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .w(px(440.))
                    .p(px(22.))
                    .rounded(px(16.))
                    .bg(rgb(0xffffff))
                    .shadow(vec![look::shadow(24., 48., -12., 0x0f172a59)])
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Excluir contato"),
                    )
                    .child(
                        div()
                            .id("contact-delete-question")
                            .test_support()
                            .aria_label(question.clone())
                            .text_size(px(13.))
                            .text_color(rgb(look::LABEL))
                            .child(question),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .pt(px(6.))
                            .child(
                                look::plain_button("contact-delete-cancel", "Cancelar")
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.cancel_delete(cx))),
                            )
                            .child(
                                look::accent_button("contact-delete-confirm", "Excluir")
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.delete(cx))),
                            ),
                    ),
            )
    }
}

/// One of the card's sections: its small grey heading over its entries.
fn section(title: &'static str, entries: Vec<AnyElement>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(look::heading(title))
        .children(entries)
}

/// One line of a section, with the kind of value before it when it has one; numbers in the mono font.
fn entry(id: &str, kind: Option<&'static str>, value: &str, numbers: bool) -> AnyElement {
    div()
        .flex()
        .items_baseline()
        .gap(px(10.))
        .when_some(kind, |line, kind| {
            line.child(
                div()
                    .w(px(130.))
                    .flex_none()
                    .text_size(px(12.))
                    .text_color(rgb(look::MUTED))
                    .child(kind),
            )
        })
        .child(
            div()
                .id(SharedString::from(id.to_owned()))
                .test_support()
                .aria_label(value.to_owned())
                .min_w_0()
                .text_size(px(13.5))
                .when(numbers, |d| d.font_family(look::MONO).text_size(px(13.)))
                .child(value.to_owned()),
        )
        .into_any_element()
}
