//! The list: the section's name and count, its search and its button, then each item with its initials, name, address
//! and kind.

use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div, px, rgb, rgba,
};

use super::{AdminView, Row, Section};
use crate::icons::icon;
use crate::look;

/// The list's width.
const WIDTH: f32 = 360.;

impl AdminView {
    #[expect(clippy::too_many_lines, reason = "the pane reads top to bottom as it is drawn")]
    pub(super) fn list_pane(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.rows();
        let title = self.section.title();
        let body: AnyElement = if let Some(failure) = &self.failure {
            centred(format!("Não consegui ler {}: {failure}", title.to_lowercase()))
        } else if !self.loaded {
            centred("Lendo…".to_owned())
        } else if rows.is_empty() {
            centred(if self.filter.trim().is_empty() {
                "Nada aqui ainda".to_owned()
            } else {
                "Nada encontrado".to_owned()
            })
        } else {
            div()
                .id("admin-list")
                .test_support()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .pl(px(14.))
                .pr(px(12.))
                .pb(px(20.))
                .children(rows.iter().map(|row| self.row(row, cx)))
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
                    .items_center()
                    .gap(px(10.))
                    .pt(px(18.))
                    .pr(px(16.))
                    .pb(px(10.))
                    .pl(px(20.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                div()
                                    .id("admin-title")
                                    .test_support()
                                    .aria_label(title)
                                    .truncate()
                                    .text_size(px(22.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(title),
                            )
                            .child(
                                div()
                                    .id("admin-count")
                                    .test_support()
                                    .aria_label(self.section.count(rows.len()))
                                    .font_family(look::MONO)
                                    .text_size(px(11.5))
                                    .text_color(rgb(look::MUTED))
                                    .when(self.loaded && self.failure.is_none(), |d| {
                                        d.child(self.section.count(rows.len()))
                                    }),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(16.))
                    .pb(px(10.))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w_0()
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
                                    .child(Input::new(&self.search).id("admin-search").appearance(false)),
                            ),
                    )
                    .when_some(self.section.new_label(), |row, label| {
                        row.child(
                            look::accent_button("admin-new", label)
                                .flex_none()
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.new_item(window, cx))),
                        )
                    }),
            )
            .child(body)
    }

    fn row(&self, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let active = self.selected.as_deref() == Some(row.id.as_str());
        let ink = |normal: u32, on_blue: u32| if active { rgba(on_blue) } else { rgb(normal) };
        let id = row.id.clone();
        let avatar: AnyElement = if self.section == Section::Groups {
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(34.))
                .rounded_full()
                .bg(if active { rgba(0xffffff33) } else { rgba(0x2f6bff1f) })
                .child(icon("group", if active { 0xffffff } else { look::BLUE }, 18.))
                .into_any_element()
        } else {
            look::avatar(&row.title, &row.detail, 34.).into_any_element()
        };
        let line = div()
            .id(SharedString::from(format!("admin-row-{}", row.id)))
            .test_support()
            .aria_label(row.title.clone())
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(10.))
            .py(px(9.))
            .rounded(px(12.))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.select(id.clone(), cx)))
            .child(avatar)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(1.))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(ink(look::INK, 0xffffffff))
                            .child(row.title.clone()),
                    )
                    .when(!row.detail.is_empty(), |d| {
                        d.child(
                            div()
                                .truncate()
                                .text_size(px(12.3))
                                .text_color(ink(look::MUTED, 0xffffffc0))
                                .child(row.detail.clone()),
                        )
                    }),
            )
            .when_some(row.badge.clone(), |line, badge| {
                line.child(
                    div()
                        .flex_none()
                        .px(px(7.))
                        .py(px(1.))
                        .rounded_full()
                        .text_size(px(11.))
                        .when(active, |b| b.bg(rgba(0xffffff33)).text_color(rgb(0xffffff)))
                        .when(!active && row.alert, |b| {
                            b.bg(rgba(0xf9731624)).text_color(rgb(0xc2410c))
                        })
                        .when(!active && !row.alert, |b| {
                            b.bg(rgba(0x1428500f)).text_color(rgb(look::LABEL))
                        })
                        .child(badge),
                )
            });
        if active {
            look::accent(div())
                .rounded(px(12.))
                .shadow(vec![look::shadow(10., 24., -10., 0x2563ebbf)])
                .child(line)
                .into_any_element()
        } else {
            line.hover(|r| r.bg(rgba(0x1428500b))).into_any_element()
        }
    }
}

/// A line of text in the middle of the list, when it has nothing to show.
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
                .id("admin-empty")
                .test_support()
                .aria_label(text.clone())
                .text_size(px(14.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(0x6f7b8f))
                .child(text),
        )
        .into_any_element()
}
