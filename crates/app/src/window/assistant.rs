//! The assistant panel (✦, Ctrl+J): beside the reader, what is asked goes to the agent picked in Ajustes › Agentes,
//! and its steps and answer come back as lines under the question.

use std::sync::Arc;

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, ClickEvent, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    TestSupportExt as _, Window, anchored, deferred, div, px, rgb,
};

use super::MailWindow;
use crate::assistant::{Ask, Runner, Said};
use crate::icons::icon;
use crate::look;
use crate::prefs::Agent;
use crate::{agents, look::BLUE};

/// The panel's width; the reader gives it up.
pub(super) const WIDTH: f32 = 340.;

/// The panel's state, kept while it is closed so the conversation is there when it opens again.
pub(crate) struct Assistant {
    runner: Arc<dyn Runner>,
    pub(super) open: bool,
    input: Entity<InputState>,
    lines: Vec<Line>,
    /// The agent's conversation, to go on with: only with the agent that started it.
    session: Option<(Agent, String)>,
    /// The agent is working on a question.
    running: bool,
    /// The agent menu is open.
    picking: bool,
    /// Hears the agent working on the last question; dropping it stops listening.
    listening: Option<Task<()>>,
}

enum Line {
    Asked(String),
    Step(String),
    Answer(String),
    Failed(String),
}

impl Assistant {
    pub(super) fn new(
        runner: Arc<dyn Runner>,
        window: &mut Window,
        cx: &mut Context<MailWindow>,
    ) -> (Self, Subscription) {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Pergunte ou peça algo…"));
        let asking = cx.subscribe_in(
            &input,
            window,
            |this: &mut MailWindow, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.ask_assistant(window, cx);
                }
            },
        );
        let assistant = Self {
            runner,
            open: false,
            input,
            lines: Vec::new(),
            session: None,
            running: false,
            picking: false,
            listening: None,
        };
        (assistant, asking)
    }
}

impl MailWindow {
    /// Opens the panel with the question box focused, or closes it.
    pub(super) fn toggle_assistant(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.assistant.open = !self.assistant.open;
        if self.assistant.open {
            self.assistant.input.update(cx, |input, cx| input.focus(window, cx));
        } else {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    /// Hands what was typed to the agent, and listens to it.
    fn ask_assistant(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = self.assistant.input.read(cx).value().trim().to_owned();
        if prompt.is_empty() || self.assistant.running {
            return;
        }
        self.assistant
            .input
            .update(cx, |input, cx| input.set_value("", window, cx));
        let agent = self.prefs.agents.assistant;
        let ask = Ask {
            prompt: prompt.clone(),
            context: self.agent_context(),
            session: self
                .assistant
                .session
                .as_ref()
                .filter(|(started, _)| *started == agent)
                .map(|(_, id)| id.clone()),
        };
        self.assistant.lines.push(Line::Asked(prompt));
        self.assistant.running = true;
        let (said, heard) = async_channel::unbounded();
        self.assistant.runner.run(agent, ask, said);
        self.assistant.listening = Some(cx.spawn(async move |this, cx| {
            while let Ok(what) = heard.recv().await {
                if this.update(cx, |this, cx| this.heard(agent, what, cx)).is_err() {
                    return;
                }
            }
            // The agent went away without ending: say so rather than work forever.
            let _ = this.update(cx, |this, cx| {
                if this.assistant.running {
                    this.heard(agent, Said::Failed("O agente parou sem responder.".into()), cx);
                    this.heard(agent, Said::Done, cx);
                }
            });
        }));
        cx.notify();
    }

    fn heard(&mut self, agent: Agent, what: Said, cx: &mut Context<Self>) {
        let lines = &mut self.assistant.lines;
        match what {
            Said::Session(id) => self.assistant.session = Some((agent, id)),
            Said::Step(step) => lines.push(Line::Step(step)),
            Said::Text(text) if text.trim().is_empty() => {}
            Said::Text(text) => lines.push(Line::Answer(text.trim().to_owned())),
            Said::Failed(why) => {
                // The conversation may be what failed (gone from the agent's history): the next question starts anew.
                self.assistant.session = None;
                lines.push(Line::Failed(why));
            }
            Said::Done => self.assistant.running = false,
        }
        cx.notify();
    }

    /// What the agent is told of the window: the place, and the open message with how to read it.
    fn agent_context(&self) -> String {
        let place = format!("Lugar aberto no PMail: {}.", self.place_title());
        match self.open_message() {
            Some(m) => format!(
                "{place}\nMensagem aberta: “{}”, de {} <{}>, na conta {}. Para lê-la: `pmail ler {}`.",
                m.subject, m.from.name, m.from.address, m.account, m.id
            ),
            None => place,
        }
    }

    /// The line over the conversation that says what the agent sees.
    fn context_line(&self) -> String {
        match self.open_message() {
            Some(m) => format!("Contexto: mensagem aberta “{}” · {}", m.subject, self.place_title()),
            None => format!("Contexto: {}", self.place_title()),
        }
    }

    fn pick_agent(&mut self, agent: Agent, cx: &mut Context<Self>) {
        self.assistant.picking = false;
        if agent != self.prefs.agents.assistant {
            let mut prefs = self.prefs.clone();
            prefs.agents.assistant = agent;
            self.apply(prefs, cx);
        }
        cx.notify();
    }

    pub(super) fn assistant_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let lines = self
            .assistant
            .lines
            .iter()
            .enumerate()
            .map(|(n, line)| line_view(n, line));
        div()
            .id("assistant")
            .test_support()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(WIDTH))
            .h_full()
            .border_l_1()
            .border_color(rgb(0xe1e6f0))
            .bg(rgb(0xfbfcff))
            .child(self.assistant_header(cx))
            .child(
                div()
                    .id("assistant-context")
                    .test_support()
                    .aria_label(self.context_line())
                    .mx(px(14.))
                    .mt(px(10.))
                    .px(px(9.))
                    .py(px(6.))
                    .rounded(px(8.))
                    .bg(rgb(0xeef3ff))
                    .text_size(px(11.5))
                    .text_color(rgb(0x4a5876))
                    .child(self.context_line()),
            )
            .child(
                div()
                    .id("assistant-log")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .gap(px(10.))
                    .px(px(14.))
                    .py(px(12.))
                    .overflow_y_scroll()
                    .children(lines)
                    .when(self.assistant.running, |log| {
                        log.child(
                            div()
                                .id("assistant-working")
                                .test_support()
                                .text_size(px(11.5))
                                .text_color(rgb(0x6d7890))
                                .child("Trabalhando…"),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .mx(px(14.))
                    .mb(px(14.))
                    .mt(px(10.))
                    .pl(px(12.))
                    .pr(px(8.))
                    .py(px(6.))
                    .rounded(px(12.))
                    .border_1()
                    .border_color(rgb(0xdfe5f0))
                    .bg(rgb(0xffffff))
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.assistant.input)
                                .id("assistant-input")
                                .appearance(false),
                        ),
                    )
                    .child(
                        div()
                            .font_family(look::MONO)
                            .text_size(px(11.))
                            .text_color(rgb(0x9aa4b8))
                            .child("Enter"),
                    ),
            )
    }

    fn assistant_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let picker = self.assistant.picking.then(|| {
            let items = [(Agent::Claude, "claude"), (Agent::Codex, "codex")].map(|(agent, key)| {
                look::menu_item(
                    SharedString::from(format!("assistant-agent-{key}")),
                    agents::name(agent),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.pick_agent(agent, cx)))
            });
            div().relative().h_0().child(
                deferred(
                    anchored().snap_to_window_with_margin(px(8.)).child(
                        look::menu("assistant-agent-menu")
                            .children(items)
                            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                                this.assistant.picking = false;
                                cx.notify();
                            })),
                    ),
                )
                .with_priority(1),
            )
        });
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(14.))
            .py(px(12.))
            .border_b_1()
            .border_color(rgb(0xedf0f6))
            .child(icon("sparkle", BLUE, 15.))
            .child(
                div()
                    .flex_1()
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Assistente"),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(
                        look::plain_button("assistant-agent", agents::name(self.prefs.agents.assistant))
                            .gap(px(6.))
                            .child(icon("chevron", look::MUTED, 12.))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.assistant.picking = !this.assistant.picking;
                                cx.notify();
                            })),
                    )
                    .children(picker),
            )
            .child(
                look::capsule_button("assistant-close", "close", "Fechar o assistente (Ctrl+J)")
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.toggle_assistant(window, cx))),
            )
    }
}

/// One line of the conversation: the question in blue on the right, the agent's steps in grey, its answer in a grey
/// bubble, and why it failed in red.
fn line_view(n: usize, line: &Line) -> AnyElement {
    let (kind, text) = match line {
        Line::Asked(text) => ("asked", text),
        Line::Step(text) => ("step", text),
        Line::Answer(text) => ("answer", text),
        Line::Failed(text) => ("failed", text),
    };
    let base = div()
        .id(SharedString::from(format!("assistant-{kind}-{n}")))
        .test_support()
        .aria_label(text.clone());
    match line {
        Line::Asked(_) => base
            .self_end()
            .max_w(gpui_kit::relative(0.85))
            .px(px(11.))
            .py(px(8.))
            .rounded_tl(px(14.))
            .rounded_tr(px(14.))
            .rounded_bl(px(14.))
            .rounded_br(px(4.))
            .bg(rgb(0x2f6bf0))
            .text_color(rgb(0xffffff))
            .child(text.clone())
            .into_any_element(),
        Line::Step(_) => base
            .flex()
            .gap(px(6.))
            .text_size(px(11.5))
            .text_color(rgb(0x6d7890))
            .child(div().text_color(rgb(0x2fa36b)).child("✓"))
            .child(div().flex_1().min_w_0().font_family(look::MONO).child(text.clone()))
            .into_any_element(),
        Line::Answer(_) => base
            .self_start()
            .max_w(gpui_kit::relative(0.92))
            .px(px(11.))
            .py(px(9.))
            .rounded_tl(px(14.))
            .rounded_tr(px(14.))
            .rounded_br(px(14.))
            .rounded_bl(px(4.))
            .bg(rgb(0xf0f3f9))
            .line_height(gpui_kit::relative(1.45))
            .child(text.clone())
            .into_any_element(),
        Line::Failed(_) => base
            .self_start()
            .max_w(gpui_kit::relative(0.92))
            .px(px(11.))
            .py(px(9.))
            .rounded(px(12.))
            .bg(rgb(0xfdecec))
            .text_color(rgb(0xb42318))
            .child(text.clone())
            .into_any_element(),
    }
}
