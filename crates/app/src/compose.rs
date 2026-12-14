//! The compose sheet: a card floating over the reader, as in Apple Mail, with Thunderbird's fields: the account it
//! goes from (its signature following it), and recipients completed from the address books as they are typed.

use std::sync::Arc;

use gpui_kit::component::input::Textarea;
use gpui_kit::component::input::{Input, InputEvent, InputState, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    InteractiveElement as _, IntoElement, KeyBinding, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, TestSupportExt as _, Window, actions, anchored,
    deferred, div, px, rgb, rgba,
};

use crate::icons::icon;
use crate::look;
use crate::prefs::signature_block;
use crate::source::{Draft, Identity, Mailbox, Respond};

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

/// A recipient field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    To,
    Cc,
}

pub struct Compose {
    to: Entity<InputState>,
    cc: Entity<InputState>,
    subject: Entity<InputState>,
    body: Entity<TextareaState>,
    /// The message it answers or forwards, kept for the send.
    answers: Option<(String, Respond)>,
    /// Why the last send was refused before it left (no recipient).
    problem: Option<&'static str>,
    /// The accounts it can go from, and the one chosen; none shows no line.
    identities: Vec<Identity>,
    from: usize,
    /// The "De" list is open.
    picking: bool,
    /// Addresses for the recipient being typed, best first, under the field they complete.
    suggestions: Vec<String>,
    suggesting: Option<Field>,
    /// The lookup under way; a newer keystroke drops it.
    lookup: Option<Task<()>>,
    source: Arc<dyn Mailbox>,
    /// Ask before a keyboard shortcut sends.
    confirm: bool,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

/// Whether the account's signature goes into a message written this way, as Thunderbird's composition settings say.
fn signs(identity: &Identity, respond: Option<Respond>) -> bool {
    match respond {
        None => true,
        Some(Respond::Reply | Respond::ReplyAll) => identity.sign_replies,
        Some(Respond::Forward) => identity.sign_forwards,
    }
}

/// The address being typed: what follows the last comma or semicolon.
fn typing(value: &str) -> &str {
    value.rsplit([',', ';']).next().unwrap_or(value).trim_start()
}

/// The field's value with the address being typed replaced by `line`, ready for the next one.
fn completed(value: &str, line: &str) -> String {
    let kept = value.rfind([',', ';']).map_or("", |at| &value[..=at]);
    let kept = kept.trim_end();
    if kept.is_empty() {
        format!("{line}, ")
    } else {
        format!("{kept} {line}, ")
    }
}

impl EventEmitter<ComposeEvent> for Compose {}

impl Compose {
    /// A sheet for `draft`, written as `respond` says, going from `identities[from]`; its signature goes under what
    /// the person writes, above a forwarded message, as Thunderbird puts it. `source` completes the recipients.
    #[expect(
        clippy::too_many_arguments,
        reason = "everything the sheet opens with, each used once"
    )]
    pub fn new(
        draft: Draft,
        respond: Option<Respond>,
        identities: Vec<Identity>,
        from: usize,
        source: Arc<dyn Mailbox>,
        confirm: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let field = |placeholder: &'static str, value: String, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(value)
            })
        };
        let from = from.min(identities.len().saturating_sub(1));
        let mut text = draft.body;
        if let Some(identity) = identities.get(from)
            && signs(identity, respond)
        {
            text.insert_str(0, &signature_block(&identity.signature));
        }
        let to = field("nome@exemplo.com", draft.to, window, cx);
        let cc = field("", draft.cc, window, cx);
        let subject = field("", draft.subject, window, cx);
        let body = cx.new(|cx| TextareaState::new(window, cx).default_value(text));
        let watch = |field: Field| {
            move |this: &mut Self, _: Entity<InputState>, event: &InputEvent, cx: &mut Context<Self>| match event {
                InputEvent::Change => this.look_up(field, cx),
                InputEvent::Blur => {
                    if this.suggesting == Some(field) {
                        this.suggesting = None;
                        cx.notify();
                    }
                }
                InputEvent::PressEnter { .. } | InputEvent::Focus => {}
            }
        };
        let subscriptions = vec![cx.subscribe(&to, watch(Field::To)), cx.subscribe(&cc, watch(Field::Cc))];
        let picks = |field: Field| {
            move |this: &mut Self,
                  _: &Entity<InputState>,
                  event: &InputEvent,
                  window: &mut Window,
                  cx: &mut Context<Self>| {
                if matches!(event, InputEvent::PressEnter { .. })
                    && this.suggesting == Some(field)
                    && let Some(line) = this.suggestions.first().cloned()
                {
                    this.pick(&line, window, cx);
                }
            }
        };
        let mut subscriptions = subscriptions;
        subscriptions.push(cx.subscribe_in(&to, window, picks(Field::To)));
        subscriptions.push(cx.subscribe_in(&cc, window, picks(Field::Cc)));
        Self {
            to,
            cc,
            subject,
            body,
            answers: draft.answers,
            problem: None,
            identities,
            from,
            picking: false,
            suggestions: Vec::new(),
            suggesting: None,
            lookup: None,
            source,
            confirm,
            focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        }
    }

    fn input(&self, field: Field) -> &Entity<InputState> {
        match field {
            Field::To => &self.to,
            Field::Cc => &self.cc,
        }
    }

    /// Looks the address being typed up in the address books, off the UI thread.
    fn look_up(&mut self, field: Field, cx: &mut Context<Self>) {
        let typed = typing(&self.input(field).read(cx).value()).to_owned();
        if typed.is_empty() {
            self.suggesting = None;
            self.lookup = None;
            cx.notify();
            return;
        }
        let source = self.source.clone();
        self.lookup = Some(cx.spawn(async move |this, cx| {
            let found = cx.background_spawn(async move { source.complete(&typed) }).await;
            this.update(cx, |this, cx| {
                this.suggesting = (!found.is_empty()).then_some(field);
                this.suggestions = found;
                cx.notify();
            })
            .ok();
        }));
    }

    /// Puts a suggestion in place of the address being typed.
    fn pick(&mut self, line: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(field) = self.suggesting.take() else { return };
        let input = self.input(field).clone();
        let value = completed(&input.read(cx).value(), line);
        input.update(cx, |input, cx| {
            input.set_value(value, window, cx);
            input.focus(window, cx);
        });
        self.suggestions.clear();
        cx.notify();
    }

    /// Changes the account it goes from; its signature takes the place of the last one's, as in Thunderbird.
    fn choose(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.picking = false;
        if at == self.from || at >= self.identities.len() {
            cx.notify();
            return;
        }
        let respond = self.answers.as_ref().map(|(_, how)| *how);
        let block = |identity: &Identity| {
            if signs(identity, respond) {
                signature_block(&identity.signature)
            } else {
                String::new()
            }
        };
        let (old, new) = (block(&self.identities[self.from]), block(&self.identities[at]));
        self.from = at;
        let text = self.body.read(cx).value().to_string();
        let text = if old.is_empty() {
            format!("{new}{text}")
        } else if let Some(i) = text.find(&old) {
            format!("{}{new}{}", &text[..i], &text[i + old.len()..])
        } else {
            text
        };
        self.body.update(cx, |field, cx| field.set_value(text, window, cx));
        cx.notify();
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
            from: self
                .identities
                .get(self.from)
                .map_or_else(String::new, |i| i.id.clone()),
            to: self
                .to
                .read(cx)
                .value()
                .trim()
                .trim_end_matches([',', ';'])
                .trim()
                .to_owned(),
            cc: self
                .cc
                .read(cx)
                .value()
                .trim()
                .trim_end_matches([',', ';'])
                .trim()
                .to_owned(),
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
                    .children(self.sender_row(cx))
                    .child(row("Para", &self.to, "compose-to"))
                    .children(self.suggestions_view(Field::To, cx))
                    .child(row("Cc", &self.cc, "compose-cc"))
                    .children(self.suggestions_view(Field::Cc, cx))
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

impl Compose {
    /// "De": the account it goes from; with more than one, a click lists them.
    fn sender_row(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let identity = self.identities.get(self.from)?;
        let many = self.identities.len() > 1;
        let line = identity.line.clone();
        let menu = self.picking.then(|| {
            let items = self.identities.iter().enumerate().map(|(at, identity)| {
                look::menu_item(SharedString::from(format!("compose-from-{at}")), identity.line.clone())
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.choose(at, window, cx)))
            });
            let menu = look::menu("compose-from-menu")
                .children(items)
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.picking = false;
                    cx.notify();
                }));
            div().relative().h_0().child(
                deferred(
                    anchored()
                        .snap_to_window_with_margin(px(8.))
                        .child(div().pl(px(66.)).child(menu)),
                )
                .with_priority(1),
            )
        });
        Some(
            div()
                .flex()
                .flex_col()
                .child(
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
                                .aria_label(line.clone())
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .text_size(px(13.))
                                .when(many, |d| {
                                    d.cursor_pointer()
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                            this.picking = !this.picking;
                                            cx.notify();
                                        }))
                                        .child(line.clone())
                                        .child(icon("chevron", look::MUTED, 12.))
                                })
                                .when(!many, |d| d.child(line)),
                        ),
                )
                .children(menu),
        )
    }

    /// The addresses found for what is typed in `field`, under it.
    fn suggestions_view(&self, field: Field, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if self.suggesting != Some(field) || self.suggestions.is_empty() {
            return None;
        }
        let items = self.suggestions.iter().enumerate().map(|(at, line)| {
            let picked = line.clone();
            look::menu_item(SharedString::from(format!("compose-suggestion-{at}")), line.clone()).on_mouse_down(
                gpui_kit::MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.pick(&picked, window, cx);
                }),
            )
        });
        Some(
            div().relative().h_0().child(
                deferred(
                    anchored().snap_to_window_with_margin(px(8.)).child(
                        div()
                            .pl(px(66.))
                            .child(look::menu("compose-suggestions").min_w(px(320.)).children(items)),
                    ),
                )
                .with_priority(1),
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{completed, typing};

    #[test]
    fn the_address_typed_is_the_one_after_the_last_comma() {
        assert_eq!(typing("ana@example.com, bru"), "bru");
    }

    #[test]
    fn a_suggestion_takes_the_place_of_what_was_typed() {
        assert_eq!(
            completed("ana@example.com, bru", "Bruno <bruno@example.com>"),
            "ana@example.com, Bruno <bruno@example.com>, "
        );
    }

    #[test]
    fn the_first_suggestion_fills_an_empty_field() {
        assert_eq!(
            completed("bru", "Bruno <bruno@example.com>"),
            "Bruno <bruno@example.com>, "
        );
    }
}
