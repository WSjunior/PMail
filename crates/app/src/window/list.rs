//! The message list: the place's title and actions, the inbox's category pills, then Spark's sections.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, ClickEvent, Context, Div, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div, px, rgb, rgba,
};
use pmail_core::{Category, Message};

use super::{LIST, MailWindow};
use crate::icons::icon;
use crate::inbox::{Bundle, senders};
use crate::look;
use crate::source::{Act, Place};

const CATEGORIES: [(Category, &str, &str); 4] = [
    (Category::Primary, "Principal", "person"),
    (Category::Shopping, "Compras", "cart"),
    (Category::Transactions, "Transações", "receipt"),
    (Category::Updates, "Novidades", "megaphone"),
];

impl MailWindow {
    pub(super) fn list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let folder_name = self
            .folders
            .iter()
            .find(|f| Place::Folder(f.id.clone()) == self.inbox.place)
            .map(|f| f.name.as_str());
        let unread = self.inbox.unread();
        let view = self.inbox.view();
        let shown = view.order(&self.inbox.expanded).len();
        let subtitle = if self.inbox.searching() {
            plural(shown, "resultado", "resultados")
        } else {
            plural(unread, "não lida", "não lidas")
        };
        let body: AnyElement = if self.loading {
            centred("Buscando mensagens…", None).into_any_element()
        } else if view.is_empty() {
            if self.inbox.searching() {
                centred("Nada encontrado", Some("Confira a grafia ou tente outra busca.")).into_any_element()
            } else {
                centred("Tudo em dia", Some("Nenhuma mensagem aqui.")).into_any_element()
            }
        } else {
            div()
                .id("inbox-list")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .pl(px(14.))
                .pr(px(12.))
                .pb(px(20.))
                .child(self.sections(&view, cx))
                .into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(LIST))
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
                            .gap(px(2.))
                            .child(
                                div()
                                    .id("list-title")
                                    .test_support()
                                    .aria_label(self.inbox.title(folder_name))
                                    .text_size(px(22.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(self.inbox.title(folder_name)),
                            )
                            .child(div().text_size(px(12.)).text_color(rgb(look::MUTED)).child(subtitle)),
                    )
                    .child(
                        look::capsule()
                            .child(
                                look::capsule_button("list-unread", "filter", "Exibir somente mensagens não lidas")
                                    .when(self.inbox.unread_only, |b| b.bg(rgba(0x2f6bff24)))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.inbox.unread_only = !this.inbox.unread_only;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                look::capsule_button("list-read-all", "check", "Marcar todas como lidas").on_click(
                                    cx.listener(|this, _: &ClickEvent, _, cx| {
                                        let ids: Vec<String> = this
                                            .inbox
                                            .messages
                                            .iter()
                                            .filter(|m| m.unread)
                                            .map(|m| m.id.clone())
                                            .collect();
                                        if !ids.is_empty() {
                                            this.act(Act::Read, ids, cx);
                                        }
                                    }),
                                ),
                            ),
                    ),
            )
            .when(self.inbox.tabs(), |list| list.child(self.pills(cx)))
            .child(body)
    }

    fn pills(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .gap(px(6.))
            .pt(px(4.))
            .pr(px(16.))
            .pb(px(12.))
            .pl(px(20.))
            .children(CATEGORIES.map(|(category, label, name)| {
                let on = self.inbox.category == category;
                let pill = div()
                    .id(SharedString::from(format!("cat-{}", category.key())))
                    .test_support()
                    .aria_label(label)
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .h(px(30.))
                    .rounded_full()
                    .cursor_pointer()
                    .text_size(px(12.5))
                    .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(label).build(window, cx))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.pick_category(category, cx)));
                if on {
                    look::accent(div())
                        .rounded_full()
                        .shadow(vec![look::shadow(6., 14., -6., 0x2563ebb3)])
                        .child(
                            pill.px(px(16.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(0xffffff))
                                .child(icon(name, 0xffffff, 15.))
                                .child(label),
                        )
                        .into_any_element()
                } else {
                    pill.px(px(9.))
                        .bg(rgba(0x1428500f))
                        .hover(|p| p.bg(rgba(0x2f6bff1f)))
                        .child(icon(name, 0x46536a, 15.))
                        .into_any_element()
                }
            }))
    }

    fn sections(&self, view: &crate::inbox::View, cx: &mut Context<Self>) -> impl IntoElement {
        let mut rows = div().flex().flex_col();
        if !view.priority.is_empty() {
            rows = rows.child(
                div()
                    .flex()
                    .flex_col()
                    .pt(px(6.))
                    .px(px(4.))
                    .pb(px(4.))
                    .mb(px(4.))
                    .rounded(px(16.))
                    .bg(gpui_kit::linear_gradient(
                        180.,
                        gpui_kit::linear_color_stop(rgb(0xf3f8ff), 0.),
                        gpui_kit::linear_color_stop(rgb(0xe8f1ff), 1.),
                    ))
                    .border_1()
                    .border_color(rgba(0x2f6bff24))
                    .shadow(vec![look::shadow(10., 26., -14., 0x1e50c866)])
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .px(px(8.))
                            .py(px(6.))
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(0x1d4ed8))
                            .child("Prioridade")
                            .child(div().font_family(look::MONO).child(view.priority.len().to_string())),
                    )
                    .children(view.priority.iter().map(|m| self.row(m, cx))),
            );
        }
        let has_today = !view.today.is_empty() || !view.first_groups.is_empty() || !view.later_groups.is_empty();
        if has_today {
            rows = rows.child(section_title("Hoje"));
        }
        rows = rows
            .children(view.first_groups.iter().map(|b| self.group(b, cx)))
            .children(view.today.iter().map(|m| self.row(m, cx)))
            .children(view.later_groups.iter().map(|b| self.group(b, cx)));
        for (title, messages) in [("Ontem", &view.yesterday), ("Anteriores", &view.earlier)] {
            if !messages.is_empty() {
                rows = rows
                    .child(section_title(title))
                    .children(messages.iter().map(|m| self.row(m, cx)));
            }
        }
        rows
    }

    #[expect(clippy::too_many_lines, reason = "a row reads left to right as it is drawn")]
    fn row(&self, m: &Message, cx: &mut Context<Self>) -> AnyElement {
        let active = self.selected.as_deref() == Some(m.id.as_str());
        let ink = |normal: u32, on_blue: u32| if active { rgba(on_blue) } else { rgb(normal) };
        let id = m.id.clone();
        let row = div()
            .id(SharedString::from(format!("message-{}", m.id)))
            .test_support()
            .aria_label(m.subject.clone())
            .flex()
            .items_start()
            .gap(px(10.))
            .px(px(10.))
            .py(px(9.))
            .rounded(px(12.))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.select(id.clone(), cx);
                this.focus.focus(window, cx);
            }))
            .child(look::avatar(&m.from.name, &m.from.address, 34.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(1.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(13.5))
                                    .font_weight(if m.unread {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(ink(look::INK, 0xffffffff))
                                    .child(m.from.name.clone()),
                            )
                            .when(m.vip, |name| {
                                name.child(icon("starfill", if active { 0xffffff } else { look::GOLD }, 11.))
                            }),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(13.))
                            .font_weight(if m.unread {
                                FontWeight::MEDIUM
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(ink(0x273244, 0xffffffee))
                            .child(m.subject.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.3))
                            .text_color(ink(look::MUTED, 0xffffffc0))
                            .child(m.preview.clone()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_end()
                    .gap(px(6.))
                    .flex_none()
                    .child(
                        div()
                            .font_family(look::MONO)
                            .text_size(px(11.))
                            .text_color(ink(look::MUTED, 0xffffffcc))
                            .child(m.time.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .h(px(12.))
                            .when(m.attachment.is_some(), |d| {
                                d.child(icon("clip", if active { 0xffffff } else { 0x94a3b8 }, 12.))
                            })
                            .when(m.flagged, |d| {
                                d.child(
                                    div()
                                        .id(SharedString::from(format!("flag-{}", m.id)))
                                        .test_support()
                                        .aria_label("Sinalizada")
                                        .child(icon("flagfill", if active { 0xffffff } else { look::ORANGE }, 12.)),
                                )
                            })
                            .when(m.unread && !active, |d| {
                                d.child(
                                    div()
                                        .id(SharedString::from(format!("unread-{}", m.id)))
                                        .test_support()
                                        .aria_label("Não lida")
                                        .size(px(8.))
                                        .rounded_full()
                                        .bg(rgb(look::BLUE)),
                                )
                            }),
                    ),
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

    #[expect(clippy::too_many_lines, reason = "a group row reads left to right as it is drawn")]
    fn group(&self, bundle: &Bundle, cx: &mut Context<Self>) -> AnyElement {
        let id = bundle.group.id.clone();
        let open = self.inbox.expanded.contains(&id);
        let (name, tint, ink) = match id.as_str() {
            "notifications" => ("bell", 0xe0edff, 0x1d4ed8),
            "newsletters" => ("news", 0xfff4e5, 0xd97706),
            _ => ("folder", 0xeef2f7, look::LABEL),
        };
        let unread = bundle.messages.iter().any(|m| m.unread);
        let toggle = id.clone();
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .id(SharedString::from(format!("group-{id}")))
                    .test_support()
                    .aria_label(format!("{}, {} mensagens", bundle.group.title, bundle.messages.len()))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .p(px(10.))
                    .rounded(px(12.))
                    .cursor_pointer()
                    .hover(|r| r.bg(rgba(0x1428500b)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.inbox.toggle_group(&toggle);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .size(px(34.))
                            .rounded(px(10.))
                            .bg(rgb(tint))
                            .child(icon(name, ink, 17.)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(4.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .text_size(px(13.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(bundle.group.title.clone()),
                                    )
                                    .child(
                                        div()
                                            .font_family(look::MONO)
                                            .text_size(px(12.))
                                            .text_color(rgb(look::MUTED))
                                            .child(bundle.messages.len().to_string()),
                                    )
                                    .when(unread, |d| {
                                        d.child(div().size(px(7.)).rounded_full().bg(rgb(look::BLUE)))
                                    }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap(px(5.))
                                    .children(senders(&bundle.messages).into_iter().map(|name| {
                                        div()
                                            .truncate()
                                            .text_size(px(11.))
                                            .px(px(8.))
                                            .py(px(2.))
                                            .rounded_full()
                                            .bg(rgba(0x1428500f))
                                            .text_color(rgb(0x56637a))
                                            .child(name)
                                    })),
                            ),
                    )
                    .when(!open, |head| {
                        head.child(
                            div()
                                .flex()
                                .children(bundle.messages.iter().take(3).enumerate().map(|(i, m)| {
                                    div()
                                        .when(i > 0, |d| d.ml(px(-8.)))
                                        .rounded_full()
                                        .border_2()
                                        .border_color(rgb(0xf6f9fe))
                                        .child(look::avatar(&m.from.name, &m.from.address, 22.))
                                })),
                        )
                    })
                    .child(if open {
                        icon("chevron", look::MUTED, 14.).into_any_element()
                    } else {
                        icon("right", look::MUTED, 13.).into_any_element()
                    }),
            )
            .when(open, |group| {
                group.child(
                    div()
                        .flex()
                        .flex_col()
                        .pl(px(14.))
                        .children(bundle.messages.iter().map(|m| self.row(m, cx))),
                )
            })
            .into_any_element()
    }
}

fn section_title(title: &'static str) -> Div {
    div()
        .px(px(8.))
        .pt(px(12.))
        .pb(px(6.))
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(0x6f7b8f))
        .child(title)
}

fn centred(title: &'static str, detail: Option<&'static str>) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .p(px(24.))
        .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(title))
        .when_some(detail, |d, detail| {
            d.child(div().text_size(px(12.5)).text_color(rgb(look::MUTED)).child(detail))
        })
}

fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}
