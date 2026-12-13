//! The contacts pane: the book's name and count, the search, then each contact with its initials, name and primary
//! address, in the order the store keeps them.

use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div, px, rgb, rgba,
};

use super::{ALL_BOOKS, ContactsView, display_name};
use crate::icons::icon;
use crate::look;
use crate::source::StoredContact;

/// The contacts pane's width.
const WIDTH: f32 = 360.;

impl ContactsView {
    pub(super) fn list_pane(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let title = self.book_named(self.book).unwrap_or(ALL_BOOKS).to_owned();
        let count = match self.contacts.len() {
            1 => "1 contato".to_owned(),
            n => format!("{n} contatos"),
        };
        let body: AnyElement = if let Some(failure) = &self.failure {
            centred(format!("Não consegui ler os contatos: {failure}"))
        } else if !self.loaded {
            div().flex_1().into_any_element()
        } else if self.contacts.is_empty() {
            // Thunderbird's placeholders for an empty book and for a search that found nobody.
            centred(if self.filter.trim().is_empty() {
                "Nenhum contato disponível".to_owned()
            } else {
                "Nenhum contato encontrado".to_owned()
            })
        } else {
            div()
                .id("contacts-list")
                .test_support()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .pl(px(14.))
                .pr(px(12.))
                .pb(px(20.))
                .children(self.contacts.iter().map(|c| self.contact_row(c, cx)))
                .into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(WIDTH))
            .h_full()
            .border_r_1()
            .border_color(rgba(0x1428500f))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .pt(px(18.))
                    .pr(px(16.))
                    .pb(px(10.))
                    .pl(px(20.))
                    .child(
                        div()
                            .id("contacts-title")
                            .test_support()
                            .aria_label(title.clone())
                            .truncate()
                            .text_size(px(22.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(look::MUTED))
                            .when(self.loaded, |d| d.child(count)),
                    ),
            )
            .child(
                div().px(px(16.)).pb(px(10.)).child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .h(px(36.))
                        .pl(px(14.))
                        .pr(px(6.))
                        .rounded_full()
                        .bg(rgba(0xffffffe0))
                        .border_1()
                        .border_color(rgba(0x1428501a))
                        .shadow(vec![look::shadow(2., 8., -2., 0x14285a2e)])
                        .child(icon("search", look::MUTED, 15.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(&self.search).id("contacts-search").appearance(false)),
                        ),
                ),
            )
            .child(body)
    }

    fn contact_row(&self, contact: &StoredContact, cx: &mut Context<Self>) -> AnyElement {
        let active = self.selected == Some(contact.id);
        let ink = |normal: u32, on_blue: u32| if active { rgba(on_blue) } else { rgb(normal) };
        let name = display_name(contact);
        let address = contact.contact.emails.first().cloned().unwrap_or_default();
        let id = contact.id;
        let row = div()
            .id(SharedString::from(format!("contact-{}", contact.id)))
            .test_support()
            .aria_label(name.clone())
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(10.))
            .py(px(9.))
            .rounded(px(12.))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.select(id, cx)))
            .child(look::avatar(&name, &address, 34.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(1.))
                    .child(
                        div()
                            .id("name")
                            .test_support()
                            .aria_label(name.clone())
                            .truncate()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(ink(look::INK, 0xffffffff))
                            .child(name),
                    )
                    .when(!address.is_empty(), |d| {
                        d.child(
                            div()
                                .truncate()
                                .text_size(px(12.3))
                                .text_color(ink(look::MUTED, 0xffffffc0))
                                .child(address.clone()),
                        )
                    }),
            );
        if active {
            look::accent(div())
                .rounded(px(12.))
                .shadow(vec![look::shadow(10., 24., -10., 0x2563ebbf)])
                .child(row)
                .into_any_element()
        } else {
            row.hover(|r| r.bg(rgba(0x1428500b))).into_any_element()
        }
    }
}

/// A line of text in the middle of the pane, for an empty list.
fn centred(text: String) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .items_center()
        .justify_center()
        .p(px(24.))
        .child(
            div()
                .id("contacts-empty")
                .test_support()
                .aria_label(text.clone())
                .text_size(px(14.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(0x6f7b8f))
                .child(text),
        )
        .into_any_element()
}
