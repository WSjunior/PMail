//! The reading pane: action capsules and the search over the open message, its head, summary, body and attachment.

use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div, px, rgb, rgba,
};
use pmail_core::{Attachment, Message};

use super::{MailWindow, READER_PAD};
use crate::icons::icon;
use crate::look;
use crate::source::{Place, Respond};

impl MailWindow {
    pub(super) fn reader(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let content: AnyElement = match self.open_message() {
            Some(m) => self.message(m, cx).into_any_element(),
            None => div()
                .flex()
                .flex_col()
                .flex_1()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .child(icon("inbox", 0xc3cede, 44.))
                .child(
                    div()
                        .id("nothing-open")
                        .text_size(px(14.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(0x6f7b8f))
                        .child("Nenhuma mensagem aberta"),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(rgb(0x94a3b8))
                        .child("Escolha uma na lista ou use as setas."),
                )
                .into_any_element(),
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(rgb(0xffffff))
            .child(self.toolbar(cx))
            .child(content)
    }

    #[expect(clippy::too_many_lines, reason = "the toolbar reads left to right as it is drawn")]
    fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let back = matches!(self.inbox.place, Place::Archive | Place::Trash);
        let flagged = self.open_message().is_some_and(|m| m.flagged);
        div()
            .flex()
            .flex_none()
            .overflow_hidden()
            .items_center()
            .gap(px(10.))
            .pt(px(14.))
            .px(px(22.))
            .pb(px(6.))
            .child(
                look::capsule().child(
                    look::capsule_button("act-compose", "compose", "Nova mensagem")
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.compose(None, window, cx))),
                ),
            )
            .child(
                look::capsule()
                    .child(
                        look::capsule_button("act-reply", "reply", "Responder ao remetente desta mensagem").on_click(
                            cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.compose(Some(Respond::Reply), window, cx);
                            }),
                        ),
                    )
                    .child(
                        look::capsule_button(
                            "act-reply-all",
                            "replyall",
                            "Responder ao remetente e a todos os destinatários",
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.compose(Some(Respond::ReplyAll), window, cx);
                        })),
                    )
                    .child(
                        look::capsule_button("act-forward", "forward", "Encaminhar mensagem").on_click(cx.listener(
                            |this, _: &ClickEvent, window, cx| this.compose(Some(Respond::Forward), window, cx),
                        )),
                    ),
            )
            .child(
                look::capsule()
                    .child(
                        if back {
                            look::capsule_button("act-archive", "inbox", "Mover para a Entrada")
                        } else {
                            look::capsule_button("act-archive", "archive", "Arquivar esta mensagem")
                        }
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.archive(cx))),
                    )
                    .child(
                        look::capsule_button("act-trash", "trash", "Excluir esta mensagem")
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.trash(cx))),
                    )
                    .child(
                        div()
                            .child(
                                look::capsule_button("act-move", "move", "Mover para").on_click(cx.listener(
                                    |this, _: &ClickEvent, _, cx| {
                                        this.moving = !this.moving && this.open_message().is_some();
                                        cx.notify();
                                    },
                                )),
                            )
                            .when(self.moving, |d| d.child(self.move_menu(cx))),
                    ),
            )
            .child(
                look::capsule().child(
                    if flagged {
                        look::capsule_button_in("act-flag", "flagfill", "Remover a estrela", look::ORANGE)
                    } else {
                        look::capsule_button_in("act-flag", "flag", "Sinalizar esta mensagem", look::ORANGE)
                    }
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_flag(cx))),
                ),
            )
            .child(
                look::capsule().child(
                    if self.assistant.open {
                        look::capsule_button_in("act-assistant", "sparkle", "Assistente (Ctrl+J)", 0xffffff)
                            .bg(gpui_kit::rgb(look::BLUE))
                    } else {
                        look::capsule_button_in("act-assistant", "sparkle", "Assistente (Ctrl+J)", look::BLUE)
                    }
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.toggle_assistant(window, cx))),
                ),
            )
            .child(div().flex_1())
            .child(
                div()
                    .id("search-box")
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .w(px(252.))
                    // A narrow reader (the assistant open beside it) shrinks the search before the capsules.
                    .flex_shrink_1()
                    .min_w(px(120.))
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
                            .child(Input::new(&self.search).id("search").appearance(false)),
                    )
                    .child(
                        div()
                            .font_family(look::MONO)
                            .text_size(px(10.5))
                            .px(px(6.))
                            .py(px(1.))
                            .rounded(px(5.))
                            .bg(rgba(0x14285012))
                            .text_color(rgb(look::MUTED))
                            .child("Ctrl K"),
                    ),
            )
    }

    /// The account's folders to move the open message to.
    fn move_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let items: Vec<AnyElement> = if self.folders.is_empty() {
            vec![
                div()
                    .px(px(10.))
                    .py(px(6.))
                    .text_color(rgb(look::MUTED))
                    .child("Nenhuma pasta")
                    .into_any_element(),
            ]
        } else {
            self.folders
                .iter()
                .map(|folder| {
                    let id = folder.id.clone();
                    #[expect(clippy::cast_precision_loss, reason = "folder depth is small")]
                    let indent = 10. + folder.depth as f32 * 14.;
                    look::menu_item(format!("move-{}", folder.id), folder.name.clone())
                        .pl(px(indent))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.move_to(id.clone(), cx)))
                        .into_any_element()
                })
                .collect()
        };
        gpui_kit::deferred(
            gpui_kit::anchored().snap_to_window_with_margin(px(8.)).child(
                look::menu("move-menu")
                    .mt(px(6.))
                    .max_h(px(360.))
                    .overflow_y_scroll()
                    .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                        this.moving = false;
                        cx.notify();
                    }))
                    .children(items),
            ),
        )
        .with_priority(1)
    }

    fn message(&self, m: &Message, cx: &mut Context<Self>) -> impl IntoElement {
        let body: AnyElement = match &self.body {
            Some(body) if body.key.id == m.id => div()
                .id("body-page")
                .test_support()
                .relative()
                .w_full()
                .h(px(body.page.height))
                .child(super::page::view(
                    body.page.clone(),
                    body.images.clone(),
                    self.selection,
                    cx,
                ))
                .children(body.page.links.iter().enumerate().map(|(i, link)| {
                    let href = link.href.clone();
                    div()
                        .id(SharedString::from(format!("body-link-{i}")))
                        .test_support()
                        .aria_label(href.clone())
                        .absolute()
                        .left(px(link.x))
                        .top(px(link.y))
                        .w(px(link.width))
                        .h(px(link.height))
                        .cursor_pointer()
                        .on_click(move |_, _, cx| cx.open_url(&href))
                }))
                .into_any_element(),
            _ => div()
                .id("page-loading")
                .pt(px(20.))
                .text_size(px(13.))
                .text_color(rgb(0x94a3b8))
                .child("Carregando a mensagem…")
                .into_any_element(),
        };
        div().id("message-body").flex_1().min_h_0().overflow_y_scroll().child(
            div()
                .flex()
                .flex_col()
                .px(px(READER_PAD))
                .pt(px(18.))
                .pb(px(40.))
                .child(
                    div()
                        .id("reader-subject")
                        .test_support()
                        .aria_label(m.subject.clone())
                        .mt(px(8.))
                        .mb(px(16.))
                        .text_size(px(28.))
                        .line_height(gpui_kit::relative(1.2))
                        .font_weight(FontWeight::BOLD)
                        .child(m.subject.clone()),
                )
                .child(head(m, self.inbox.place == Place::Sent))
                .child(Self::divider(cx))
                .when_some(m.summary.clone(), |d, summary| {
                    d.child(Self::summary(&summary, &m.replies, cx))
                })
                .child(body)
                .when_some(m.attachment.clone(), |d, a| d.child(attachment(a, cx))),
        )
    }

    /// A line across with the message's own actions in a capsule at its middle.
    fn divider(cx: &mut Context<Self>) -> impl IntoElement {
        let line = || div().flex_1().h(px(1.)).bg(rgba(0x14285014));
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .mt(px(16.))
            .mb(px(18.))
            .child(line())
            .child(
                look::capsule()
                    .child(
                        look::capsule_button("head-trash", "trash", "Excluir esta mensagem")
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.trash(cx))),
                    )
                    .child(div().w(px(1.)).h(px(16.)).bg(rgba(0x1428501f)))
                    .child(
                        look::capsule_button("head-reply", "reply", "Responder ao remetente desta mensagem").on_click(
                            cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.compose(Some(Respond::Reply), window, cx);
                            }),
                        ),
                    )
                    .child(
                        look::capsule_button(
                            "head-reply-all",
                            "replyall",
                            "Responder ao remetente e a todos os destinatários",
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.compose(Some(Respond::ReplyAll), window, cx);
                        })),
                    )
                    .child(
                        look::capsule_button("head-forward", "forward", "Encaminhar mensagem").on_click(cx.listener(
                            |this, _: &ClickEvent, window, cx| this.compose(Some(Respond::Forward), window, cx),
                        )),
                    ),
            )
            .child(line())
    }

    fn summary(summary: &str, replies: &[String], cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .mb(px(22.))
            .px(px(16.))
            .py(px(14.))
            .rounded(px(16.))
            .bg(gpui_kit::linear_gradient(
                135.,
                gpui_kit::linear_color_stop(rgba(0x2f6bff17), 0.),
                gpui_kit::linear_color_stop(rgba(0x38bdf812), 1.),
            ))
            .border_1()
            .border_color(rgba(0x2f6bff2e))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(icon("sparkle", 0x2563eb, 15.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(0x2563eb))
                            .child("Resumo"),
                    ),
            )
            .child(
                div()
                    .id("detail-summary")
                    .text_size(px(13.5))
                    .line_height(gpui_kit::relative(1.55))
                    .text_color(rgb(0x2f3a4d))
                    .child(summary.to_owned()),
            )
            .when(!replies.is_empty(), |card| {
                card.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(8.))
                        .mt(px(6.))
                        .children(replies.iter().enumerate().map(|(i, reply)| {
                            let text = reply.clone();
                            div()
                                .id(SharedString::from(format!("quick-reply-{i}")))
                                .test_support()
                                .aria_label(text.clone())
                                .text_size(px(12.5))
                                .px(px(12.))
                                .py(px(6.))
                                .rounded_full()
                                .bg(rgb(0xffffff))
                                .text_color(rgb(0x1d4ed8))
                                .border_1()
                                .border_color(rgba(0x2f6bff38))
                                .cursor_pointer()
                                .hover(|b| b.border_color(rgba(0x2f6bff73)))
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    this.quick_reply(text.clone(), window, cx);
                                }))
                                .child(reply.clone())
                        })),
                )
            })
    }
}

/// Who wrote and who got the message. In Sent the person named is the one it went to, as the list shows them, so
/// the line under them says it came from you.
fn head(m: &Message, sent: bool) -> impl IntoElement {
    let who = if sent {
        format!("De: você · {}", m.account)
    } else {
        format!("Para: você · {}", m.account)
    };
    div()
        .flex()
        .items_center()
        .gap(px(14.))
        .child(
            div()
                .rounded_full()
                .shadow(vec![look::shadow(6., 14., -6., 0x0f286466)])
                .child(look::avatar(&m.from.name, &m.from.address, 44.)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w(px(110.))
                .gap(px(1.))
                .child(
                    div()
                        .truncate()
                        .text_size(px(15.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(m.from.name.clone()),
                )
                .child(
                    div()
                        .truncate()
                        .font_family(look::MONO)
                        .text_size(px(12.))
                        .text_color(rgb(look::MUTED))
                        .child(m.from.address.clone()),
                )
                .child(
                    div()
                        .id("head-who")
                        .test_support()
                        .aria_label(who.clone())
                        .truncate()
                        .text_size(px(12.))
                        .text_color(rgb(look::MUTED))
                        .child(who),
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
                        .text_size(px(12.))
                        .text_color(rgb(look::MUTED))
                        .child(m.date.clone()),
                )
                .when(m.flagged, |d| {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .px(px(8.))
                            .py(px(2.))
                            .rounded_full()
                            .bg(rgb(0xfff1e6))
                            .child(icon("flagfill", look::ORANGE, 11.))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(0xc2410c))
                                    .child("Sinalizada"),
                            ),
                    )
                }),
        )
}

/// The message's file: pressing it opens it with the system's program for its kind.
fn attachment(file: Attachment, cx: &mut Context<MailWindow>) -> impl IntoElement {
    let (name, size) = (file.name.clone(), file.size.clone());
    let kind = name
        .rsplit_once('.')
        .map_or(String::new(), |(_, ext)| ext.to_uppercase());
    let (top, bottom) = if kind == "PDF" {
        (0xff6b6b, 0xe24848)
    } else {
        (0x5ab0ff, 0x2f6bff)
    };
    div().flex().mt(px(20.)).child(
        div()
            .id("attachment")
            .test_support()
            .aria_label(format!("Abrir {name}"))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.open_attachment(file.clone(), cx)))
            .flex()
            .items_center()
            .gap(px(12.))
            .pl(px(10.))
            .pr(px(14.))
            .py(px(10.))
            .rounded(px(14.))
            .bg(rgb(0xf3f6fb))
            .border_1()
            .border_color(rgba(0x1428500f))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(36.))
                    .h(px(40.))
                    .rounded(px(8.))
                    .bg(gpui_kit::linear_gradient(
                        180.,
                        gpui_kit::linear_color_stop(rgb(top), 0.),
                        gpui_kit::linear_color_stop(rgb(bottom), 1.),
                    ))
                    .text_color(rgb(0xffffff))
                    .text_size(px(9.5))
                    .font_weight(FontWeight::BOLD)
                    .child(kind),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).child(name))
                    .child(
                        div()
                            .font_family(look::MONO)
                            .text_size(px(11.))
                            .text_color(rgb(look::MUTED))
                            .child(size),
                    ),
            ),
    )
}
