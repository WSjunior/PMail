//! The books pane: Novo contato, then every book under "Todos os catálogos de endereços", in the sidebar's glass.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, ClickEvent, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div, px, rgb,
};

use super::{ALL_BOOKS, ContactsView};
use crate::icons::icon;
use crate::look;
use crate::source::{Book, BookKind};

/// The books pane's width: the mail sidebar's.
const WIDTH: f32 = 232.;

impl ContactsView {
    pub(super) fn books_pane(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let rows: Vec<AnyElement> = self.books.iter().map(|book| self.book_row(book, cx)).collect();
        look::glass_panel(WIDTH)
            .id("contacts-books")
            .m(px(10.))
            .overflow_y_scroll()
            .child(
                div().flex().px(px(4.)).pb(px(10.)).child(
                    look::accent_button("contacts-new", "Novo contato")
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.new_contact(window, cx))),
                ),
            )
            .child(
                look::heading("Catálogos de endereços")
                    .px(px(10.))
                    .pt(px(6.))
                    .pb(px(6.)),
            )
            .child(
                look::side_row("contacts-book-all".into(), self.book.is_none())
                    .aria_label(ALL_BOOKS)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.pick_book(None, window, cx)))
                    .child(icon("contacts", look::BLUE, 17.))
                    .child(look::row_label(ALL_BOOKS, self.book.is_none())),
            )
            .children(rows)
            .child(div().flex_1())
            .child(
                div().flex().px(px(4.)).pt(px(12.)).child(
                    look::plain_button("contacts-sync", "Sincronizar")
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.sync(cx))),
                ),
            )
    }

    /// One book: its name, "somente leitura" when its contacts cannot be changed here, and why its last sync failed.
    fn book_row(&self, book: &Book, cx: &mut Context<Self>) -> AnyElement {
        let active = self.book == Some(book.id);
        let id = book.id;
        let mark = match book.kind {
            BookKind::Personal => "person",
            BookKind::Collected => "history",
            BookKind::CardDav | BookKind::Exchange => "contacts",
        };
        look::side_row(SharedString::from(format!("contacts-book-{}", book.id)), active)
            .aria_label(book.name.clone())
            .items_start()
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.pick_book(Some(id), window, cx)))
            .child(div().pt(px(1.)).child(icon(mark, 0x64748b, 17.)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(1.))
                    .child(look::row_label(&book.name, active))
                    .when(!book.writable(), |names| {
                        names.child(
                            div()
                                .id(SharedString::from(format!("contacts-book-{}-readonly", book.id)))
                                .test_support()
                                .aria_label("somente leitura")
                                .text_size(px(11.))
                                .text_color(rgb(look::MUTED))
                                .child("somente leitura"),
                        )
                    })
                    .when(!book.error.is_empty(), |names| {
                        names.child(
                            div()
                                .id(SharedString::from(format!("contacts-book-{}-error", book.id)))
                                .test_support()
                                .aria_label(book.error.clone())
                                .text_size(px(11.))
                                .text_color(rgb(look::ORANGE))
                                .child(book.error.clone()),
                        )
                    }),
            )
            .into_any_element()
    }
}
