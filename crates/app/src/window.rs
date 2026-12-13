//! The three panes: the sidebar, the message list and the open message.
//!
//! The look follows Apple Mail's frame (a loose light sidebar, the message on white) with Spark's list (a raised
//! Priority block, then Today, Yesterday and Earlier).

use std::sync::Arc;

use gpui_kit::component::input::{Input, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, ClickEvent, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, RenderImage, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window, div, img, px, rgb, rgba,
};
use pmail_core::{Message, Section};
use smallvec::smallvec;

use crate::body;
use crate::look;

const SIDEBAR: f32 = 232.;
const LIST: f32 = 420.;
/// The reading pane's side padding: the body is laid out in what is left.
const READER_PAD: f32 = 46.;

pub struct MailWindow {
    messages: Vec<Message>,
    selected: Option<usize>,
    search: Entity<InputState>,
    /// The open message's body, painted for one width; `None` while it paints.
    body: Option<PaintedBody>,
    /// The body being painted now, so a frame does not start the same work twice.
    painting: Option<BodyKey>,
}

#[derive(Debug, Clone, PartialEq)]
struct BodyKey {
    id: String,
    /// Logical pixels.
    width: u32,
    scale: f32,
}

struct PaintedBody {
    key: BodyKey,
    image: Arc<RenderImage>,
    height: Pixels,
}

impl MailWindow {
    pub fn new(messages: Vec<Message>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Buscar"));
        Self {
            messages,
            selected: None,
            search,
            body: None,
            painting: None,
        }
    }

    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        self.selected = Some(index);
        self.body = None;
        cx.notify();
    }

    /// Starts painting the open message's body when what is on screen is for another message, width or scale.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the pane is a few thousand pixels"
    )]
    fn paint_body(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(message) = self.selected.and_then(|i| self.messages.get(i)) else {
            return;
        };
        let width = (f32::from(window.viewport_size().width) - SIDEBAR - LIST - 2. * READER_PAD).max(240.);
        let key = BodyKey {
            id: message.id.clone(),
            width: width as u32,
            scale: window.scale_factor(),
        };
        if self.body.as_ref().is_some_and(|b| b.key == key) || self.painting.as_ref() == Some(&key) {
            return;
        }
        self.painting = Some(key.clone());
        let html = body::from_text(&message.body);
        cx.spawn(async move |this, cx| {
            let job = key.clone();
            #[expect(clippy::cast_precision_loss, reason = "a pane's width fits an f32")]
            let painted = cx
                .background_spawn(async move { body::paint(&html, job.width as f32, job.scale) })
                .await;
            this.update(cx, |this, cx| {
                if this.painting.as_ref() != Some(&key) {
                    return;
                }
                this.painting = None;
                if let Some(body) = PaintedBody::new(key, painted) {
                    this.body = Some(body);
                }
                cx.notify();
            })
        })
        .detach();
    }

    fn sidebar(&self) -> impl IntoElement {
        let unread = |account: Option<&str>| {
            self.messages
                .iter()
                .filter(|m| m.unread && account.is_none_or(|a| m.account == a))
                .count()
        };
        let accounts = ["Pessoal", "Trabalho", "Projetos"];
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w(px(SIDEBAR))
            .m(px(10.))
            .p(px(10.))
            .gap(px(2.))
            .rounded(px(18.))
            .bg(rgba(0xffffff94))
            .child(heading("Favoritos"))
            .child(side_item(
                "box-inbox",
                "Entrada unificada",
                look::BLUE,
                unread(None),
                true,
            ))
            .child(side_item(
                "box-vip",
                "VIPs",
                look::GOLD,
                self.messages.iter().filter(|m| m.vip).count(),
                false,
            ))
            .child(side_item(
                "box-flagged",
                "Sinalizados",
                look::ORANGE,
                self.messages.iter().filter(|m| m.flagged).count(),
                false,
            ))
            .child(heading("Contas"))
            .children(accounts.iter().map(|&account| {
                side_item(
                    format!("box-{account}"),
                    account,
                    look::account_dot(account),
                    unread(Some(account)),
                    false,
                )
            }))
    }

    /// Spark's sections: the raised Priority block, then Today, Yesterday and Earlier.
    fn sections(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let in_section = |section: Section| {
            self.messages
                .iter()
                .enumerate()
                .filter(move |(_, m)| m.section == section)
                .collect::<Vec<_>>()
        };
        let priority = in_section(Section::Priority);
        let mut rows = div().flex().flex_col();
        if !priority.is_empty() {
            rows = rows.child(
                div()
                    .flex()
                    .flex_col()
                    .p(px(4.))
                    .mb(px(4.))
                    .rounded(px(16.))
                    .bg(rgb(0xedf4ff))
                    .border_1()
                    .border_color(rgba(0x2f6bff24))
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
                            .child(div().font_family(look::MONO).child(priority.len().to_string())),
                    )
                    .children(priority.into_iter().map(|(i, m)| self.row(i, m, cx))),
            );
        }
        for (section, title) in [
            (Section::Today, "Hoje"),
            (Section::Yesterday, "Ontem"),
            (Section::Earlier, "Anteriores"),
        ] {
            let messages = in_section(section);
            if messages.is_empty() {
                continue;
            }
            rows = rows
                .child(
                    div()
                        .px(px(8.))
                        .pt(px(12.))
                        .pb(px(6.))
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(0x6f7b8f))
                        .child(title),
                )
                .children(messages.into_iter().map(|(i, m)| self.row(i, m, cx)));
        }
        rows
    }

    fn list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let unread = self.messages.iter().filter(|m| m.unread).count();
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w(px(LIST))
            .h_full()
            .border_r_1()
            .border_color(rgba(0x1428500f))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .pt(px(18.))
                    .px(px(20.))
                    .pb(px(10.))
                    .child(
                        div()
                            .text_size(px(22.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Entrada unificada"),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(look::MUTED))
                            .child(if unread == 1 {
                                "1 não lida".to_owned()
                            } else {
                                format!("{unread} não lidas")
                            }),
                    ),
            )
            .child(div().px(px(16.)).pb(px(10.)).child(Input::new(&self.search)))
            .child(
                div()
                    .id("inbox-list")
                    .flex_1()
                    .overflow_y_scroll()
                    .pl(px(14.))
                    .pr(px(12.))
                    .pb(px(20.))
                    .child(self.sections(cx)),
            )
    }

    fn row(&self, index: usize, message: &Message, cx: &mut Context<Self>) -> AnyElement {
        let active = self.selected == Some(index);
        let ink = |normal: u32, on_blue: u32| if active { rgba(on_blue) } else { rgb(normal) };
        let weight = |unread, read| if message.unread { unread } else { read };
        div()
            .id(SharedString::from(format!("message-{}", message.id)))
            .test_support()
            .aria_label(message.subject.clone())
            .flex()
            .gap(px(10.))
            .px(px(10.))
            .py(px(9.))
            .rounded(px(12.))
            .when_else(
                active,
                |row| row.bg(rgb(0x3070f6)),
                |row| row.hover(|row| row.bg(rgba(0x2f6bff10))),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.select(index, cx)))
            .child(avatar(&message.from.name, &message.from.address))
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
                            .font_weight(weight(FontWeight::SEMIBOLD, FontWeight::NORMAL))
                            .text_color(ink(0x0014_1b2b, 0xffff_ffff))
                            .child(message.from.name.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(13.))
                            .font_weight(weight(FontWeight::MEDIUM, FontWeight::NORMAL))
                            .text_color(ink(0x0027_3244, 0xffff_ffee))
                            .child(message.subject.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.3))
                            .text_color(ink(0x007c_8798, 0xffff_ffc0))
                            .child(message.preview.clone()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_end()
                    .gap(px(6.))
                    .flex_shrink_0()
                    .child(
                        div()
                            .font_family(look::MONO)
                            .text_size(px(11.))
                            .text_color(ink(0x007c_8798, 0xffff_ffcc))
                            .child(message.time.clone()),
                    )
                    .when(message.unread && !active, |column| {
                        column.child(div().size(px(8.)).rounded(px(4.)).bg(rgb(look::BLUE)))
                    }),
            )
            .into_any_element()
    }

    fn reader(&self) -> impl IntoElement {
        let pane = div().id("reader").flex_1().min_w_0().h_full().bg(rgb(0xffffff));
        let Some(message) = self.selected.and_then(|i| self.messages.get(i)) else {
            return pane
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(0x6f7b8f))
                        .child("Nenhuma mensagem aberta"),
                );
        };
        let body = match &self.body {
            Some(body) => img(body.image.clone()).w_full().h(body.height).into_any_element(),
            None => div()
                .text_size(px(13.))
                .text_color(rgb(0x94a3b8))
                .child("Carregando a mensagem…")
                .into_any_element(),
        };
        pane.overflow_y_scroll().child(
            div()
                .flex()
                .flex_col()
                .px(px(READER_PAD))
                .pt(px(32.))
                .pb(px(40.))
                .child(
                    div()
                        .id("reader-subject")
                        .test_support()
                        .aria_label(message.subject.clone())
                        .text_size(px(22.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(message.subject.clone()),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .mt(px(14.))
                        .mb(px(22.))
                        .child(avatar(&message.from.name, &message.from.address))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .child(
                                    div()
                                        .text_size(px(13.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(message.from.name.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(rgb(look::MUTED))
                                        .child(message.from.address.clone()),
                                ),
                        )
                        .child(
                            div()
                                .font_family(look::MONO)
                                .text_size(px(11.5))
                                .text_color(rgb(look::MUTED))
                                .child(message.date.clone()),
                        ),
                )
                .child(body),
        )
    }
}

impl Render for MailWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.paint_body(window, cx);
        div()
            .flex()
            .size_full()
            .font_family(look::TEXT)
            .text_color(rgb(0x141b2b))
            .bg(rgb(0xe9f0fb))
            .child(self.sidebar())
            .child(self.list(cx))
            .child(self.reader())
    }
}

impl PaintedBody {
    #[expect(clippy::cast_precision_loss, reason = "an image's height fits an f32")]
    fn new(key: BodyKey, painted: body::Painted) -> Option<Self> {
        let height = px(painted.height as f32 / key.scale);
        let frame = image::RgbaImage::from_raw(painted.width, painted.height, painted.bgra)?;
        let image = Arc::new(RenderImage::new(smallvec![image::Frame::new(frame)]));
        Some(Self { key, image, height })
    }
}

fn heading(title: &'static str) -> impl IntoElement {
    div()
        .px(px(10.))
        .pt(px(14.))
        .pb(px(6.))
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(0x7c8798))
        .child(title)
}

fn side_item(id: impl Into<SharedString>, label: &str, dot: u32, count: usize, active: bool) -> impl IntoElement {
    div()
        .id(id.into())
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(10.))
        .py(px(7.))
        .rounded(px(10.))
        .text_size(px(13.5))
        .when_else(
            active,
            |item| item.bg(rgba(0x2f6bff1f)),
            |item| item.hover(|item| item.bg(rgba(0x1428500d))),
        )
        .child(div().size(px(8.)).rounded(px(4.)).bg(rgb(dot)))
        .child(div().flex_1().truncate().child(label.to_owned()))
        .when(count > 0, |item| {
            item.child(
                div()
                    .font_family(look::MONO)
                    .text_size(px(11.5))
                    .text_color(rgb(look::MUTED))
                    .child(count.to_string()),
            )
        })
}

fn avatar(name: &str, address: &str) -> impl IntoElement {
    let (from, to) = look::tint(address);
    div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .size(px(34.))
        .rounded(px(17.))
        .bg(gpui_kit::linear_gradient(
            180.,
            gpui_kit::linear_color_stop(from, 0.),
            gpui_kit::linear_color_stop(to, 1.),
        ))
        .text_size(px(12.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(0xffffff))
        .child(look::initials(name))
}
