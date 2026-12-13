//! The compose sheet: a card floating over the reader, as in Apple Mail, with Thunderbird's fields.

use gpui_kit::component::input::Textarea;
use gpui_kit::component::input::{Input, InputState, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    InteractiveElement as _, IntoElement, KeyBinding, ParentElement as _, Render, StatefulInteractiveElement as _,
    Styled as _, TestSupportExt as _, Window, actions, div, px, rgb, rgba,
};

use crate::icons::icon;
use crate::look;
use crate::source::Draft;

actions!(compose, [SendDraft, CloseDraft]);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-enter", SendDraft, Some("Compose")),
        KeyBinding::new("escape", CloseDraft, Some("Compose")),
    ]);
}

/// What the sheet asks of the window.
#[derive(Debug, Clone)]
pub enum ComposeEvent {
    Send(Draft),
    /// A keyboard shortcut asked to send while Thunderbird's confirmation is on: the window asks first.
    Ask,
    Close,
}

pub struct Compose {
    to: Entity<InputState>,
    cc: Entity<InputState>,
    subject: Entity<InputState>,
    body: Entity<TextareaState>,
    /// The message it answers or forwards, kept for the send.
    answers: Option<(String, crate::source::Respond)>,
    /// Why the last send was refused before it left (no recipient).
    problem: Option<&'static str>,
    /// Who it goes out as, from the account's identity; empty shows no line.
    from: String,
    /// Ask before a keyboard shortcut sends.
    confirm: bool,
    focus: FocusHandle,
}

impl EventEmitter<ComposeEvent> for Compose {}

impl Compose {
    pub fn new(draft: Draft, from: String, confirm: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = |placeholder: &'static str, value: String, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(value)
            })
        };
        let to = field("nome@exemplo.com", draft.to, window, cx);
        let cc = field("", draft.cc, window, cx);
        let subject = field("", draft.subject, window, cx);
        let body = cx.new(|cx| TextareaState::new(window, cx).default_value(draft.body));
        Self {
            to,
            cc,
            subject,
            body,
            answers: draft.answers,
            problem: None,
            from,
            confirm,
            focus: cx.focus_handle(),
        }
    }

    /// Puts the cursor where the person writes first: the recipient, or the text of an answer.
    pub fn focus_first(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.to.read(cx).value().is_empty() {
            self.to.update(cx, |field, cx| field.focus(window, cx));
        } else {
            self.body.update(cx, |field, cx| field.focus(window, cx));
        }
    }

    /// Writes `text` as the message's text (a quick reply).
    pub fn set_body(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = text.to_owned();
        self.body.update(cx, |field, cx| field.set_value(text, window, cx));
    }

    /// Ctrl+Enter: Thunderbird asks first when the setting says so.
    fn shortcut(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.confirm {
            cx.emit(ComposeEvent::Ask);
        } else {
            self.send(window, cx);
        }
    }

    /// Hands the draft to the window, or says why it cannot go.
    pub fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let draft = Draft {
            to: self.to.read(cx).value().trim().to_owned(),
            cc: self.cc.read(cx).value().trim().to_owned(),
            subject: self.subject.read(cx).value().to_string(),
            body: self.body.read(cx).value().to_string(),
            answers: self.answers.clone(),
        };
        if draft.to.is_empty() {
            self.problem = Some("Informe ao menos um destinatário.");
            self.to.update(cx, |field, cx| field.focus(window, cx));
            cx.notify();
            return;
        }
        self.problem = None;
        cx.emit(ComposeEvent::Send(draft));
    }
}

impl Focusable for Compose {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Compose {
    #[expect(clippy::too_many_lines, reason = "the sheet reads top to bottom as it is drawn")]
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = if self.answers.is_some() {
            "Resposta"
        } else {
            "Nova mensagem"
        };
        let row = |label: &'static str, input: &Entity<InputState>, id: &'static str| {
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .py(px(4.))
                .border_b_1()
                .border_color(rgba(0x14285014))
                .child(
                    div()
                        .w(px(56.))
                        .text_size(px(12.5))
                        .text_color(rgb(look::MUTED))
                        .child(label),
                )
                .child(div().flex_1().child(Input::new(input).id(id).appearance(false)))
        };
        div()
            .id("compose")
            .key_context("Compose")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &SendDraft, window, cx| this.shortcut(window, cx)))
            .on_action(cx.listener(|_, _: &CloseDraft, _, cx| cx.emit(ComposeEvent::Close)))
            .flex()
            .flex_col()
            .w(px(600.))
            .h(px(460.))
            .rounded(px(18.))
            .bg(rgb(0xffffff))
            .border_1()
            .border_color(rgba(0x1428501f))
            .shadow(vec![look::shadow(24., 60., -20., 0x0f2864a0)])
            .child(
                div()
                    .flex()
                    .items_center()
                    .pt(px(14.))
                    .px(px(18.))
                    .pb(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(
                        look::capsule()
                            .child(
                                look::capsule_button("compose-discard", "trash", "Descartar")
                                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(ComposeEvent::Close))),
                            )
                            .child(
                                look::capsule_button("compose-close", "close", "Fechar")
                                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(ComposeEvent::Close))),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .px(px(18.))
                    .when(!self.from.is_empty(), |d| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .py(px(8.))
                                .border_b_1()
                                .border_color(rgba(0x14285014))
                                .child(
                                    div()
                                        .w(px(56.))
                                        .text_size(px(12.5))
                                        .text_color(rgb(look::MUTED))
                                        .child("De"),
                                )
                                .child(
                                    div()
                                        .id("compose-from")
                                        .test_support()
                                        .aria_label(self.from.clone())
                                        .text_size(px(13.))
                                        .child(self.from.clone()),
                                ),
                        )
                    })
                    .child(row("Para", &self.to, "compose-to"))
                    .child(row("Cc", &self.cc, "compose-cc"))
                    .child(row("Assunto", &self.subject, "compose-subject")),
            )
            .child(
                div().flex_1().min_h_0().px(px(14.)).py(px(8.)).child(
                    div()
                        .id("compose-body")
                        .size_full()
                        .child(Textarea::new(&self.body).appearance(false).h_full()),
                ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .px(px(18.))
                    .pb(px(16.))
                    .child(
                        look::accent(div())
                            .rounded_full()
                            .shadow(vec![look::shadow(10., 22., -10., 0x2563ebcc)])
                            .child(
                                div()
                                    .id("compose-send")
                                    .test_support()
                                    .aria_label("Enviar mensagem")
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .h(px(36.))
                                    .pl(px(14.))
                                    .pr(px(18.))
                                    .cursor_pointer()
                                    .text_color(rgb(0xffffff))
                                    .text_size(px(13.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.send(window, cx)))
                                    .child(icon("send", 0xffffff, 15.))
                                    .child("Enviar"),
                            ),
                    )
                    .child(
                        div()
                            .font_family(look::MONO)
                            .text_size(px(11.))
                            .text_color(rgb(look::MUTED))
                            .child("Ctrl Enter"),
                    )
                    .children(self.problem.map(|problem| {
                        div()
                            .id("compose-problem")
                            .test_support()
                            .aria_label(problem)
                            .text_size(px(12.5))
                            .text_color(rgb(0xc2410c))
                            .child(problem)
                    })),
            )
    }
}
