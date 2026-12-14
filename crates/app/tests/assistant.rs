//! The assistant panel: the ✦ button and Ctrl+J open it beside the reader, and what is asked there goes to the agent
//! picked in Ajustes › Agentes, whose steps and answer come back as lines.

mod common;

use gpui_kit::TestAppContext;
use pmail_app::assistant::Said;
use pmail_app::prefs::{Agent, Agents, Prefs};

/// The window with the assistant open and the agent ready to say `script`.
fn asking(cx: &mut TestAppContext, script: Vec<Said>) -> common::Harness {
    let app = common::open(cx);
    app.agent.will_say(script);
    app.press(cx, "ctrl-j");
    app
}

fn ask(app: &common::Harness, cx: &mut TestAppContext, prompt: &str) {
    app.type_text(cx, prompt);
    app.press(cx, "enter");
}

fn answered(text: &str) -> Vec<Said> {
    vec![Said::Session("s1".into()), Said::Text(text.into()), Said::Done]
}

#[gpui_kit::test]
fn ctrl_j_should_open_the_assistant_beside_the_reader(cx: &mut TestAppContext) {
    let app = common::open(cx);

    app.press(cx, "ctrl-j");

    assert!(app.shows(cx, "assistant"));
}

#[gpui_kit::test]
fn the_panels_close_button_should_close_the_assistant(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.click(cx, "act-assistant");

    app.click(cx, "assistant-close");

    assert!(!app.shows(cx, "assistant"));
}

#[gpui_kit::test]
fn the_assistant_should_name_the_open_message_and_the_place(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.click(cx, "message-2");

    app.press(cx, "ctrl-j");

    assert_eq!(
        app.label(cx, "assistant-context").as_deref(),
        Some("Contexto: mensagem aberta “Reunião de sexta mudou para 15h” · Entrada")
    );
}

#[gpui_kit::test]
fn the_agent_should_be_told_which_message_is_open(cx: &mut TestAppContext) {
    let app = common::open(cx);
    app.click(cx, "message-2");
    app.agent.will_say(answered("Ok."));
    app.press(cx, "ctrl-j");

    ask(&app, cx, "resume esta");

    let asked = app.agent.asked();
    assert!(
        asked
            .first()
            .is_some_and(|(_, ask)| ask.context.contains("pmail ler 2")),
        "{asked:?}"
    );
}

#[gpui_kit::test]
fn a_question_should_show_with_the_agents_steps_and_answer(cx: &mut TestAppContext) {
    let app = asking(
        cx,
        vec![
            Said::Session("s1".into()),
            Said::Step("pmail buscar fatura".into()),
            Said::Text("Achei 2 faturas.".into()),
            Said::Done,
        ],
    );

    ask(&app, cx, "quais faturas chegaram?");

    assert_eq!(
        [
            app.label(cx, "assistant-asked-0"),
            app.label(cx, "assistant-step-1"),
            app.label(cx, "assistant-answer-2"),
        ],
        [
            Some("quais faturas chegaram?".into()),
            Some("pmail buscar fatura".into()),
            Some("Achei 2 faturas.".into()),
        ]
    );
}

#[gpui_kit::test]
fn the_next_question_should_go_on_with_the_same_conversation(cx: &mut TestAppContext) {
    let app = asking(cx, answered("Feito."));
    ask(&app, cx, "arquiva a da Venice");

    ask(&app, cx, "e a do Google?");

    let sessions: Vec<_> = app.agent.asked().into_iter().map(|(_, ask)| ask.session).collect();
    assert_eq!(sessions, [None, Some("s1".into())]);
}

#[gpui_kit::test]
fn the_question_should_go_to_the_agent_picked_in_the_settings(cx: &mut TestAppContext) {
    let app = common::open_with(
        cx,
        Prefs {
            agents: Agents {
                assistant: Agent::Codex,
                ..Agents::default()
            },
            ..common::quick()
        },
    );
    app.agent.will_say(answered("Ok."));
    app.press(cx, "ctrl-j");

    ask(&app, cx, "oi");

    assert_eq!(app.agent.asked().first().map(|(agent, _)| *agent), Some(Agent::Codex));
}

#[gpui_kit::test]
fn picking_another_agent_in_the_panel_should_save_it(cx: &mut TestAppContext) {
    let app = asking(cx, Vec::new());

    app.click(cx, "assistant-agent");
    app.click(cx, "assistant-agent-codex");

    assert_eq!(app.prefs(cx).agents.assistant, Agent::Codex);
}

#[gpui_kit::test]
fn another_agent_should_start_a_new_conversation(cx: &mut TestAppContext) {
    let app = asking(cx, answered("Ok."));
    ask(&app, cx, "oi");
    app.click(cx, "assistant-agent");
    app.click(cx, "assistant-agent-codex");

    ask(&app, cx, "oi de novo");

    assert_eq!(app.agent.asked().last().and_then(|(_, ask)| ask.session.clone()), None);
}

#[gpui_kit::test]
fn an_agent_that_fails_should_say_why(cx: &mut TestAppContext) {
    let app = asking(cx, vec![Said::Failed("sem créditos".into()), Said::Done]);

    ask(&app, cx, "oi");

    assert_eq!(app.label(cx, "assistant-failed-1").as_deref(), Some("sem créditos"));
}

#[gpui_kit::test]
fn the_assistant_should_say_it_is_working_until_the_agent_ends(cx: &mut TestAppContext) {
    let app = asking(cx, vec![Said::Step("pmail listar".into())]);

    ask(&app, cx, "oi");

    assert!(app.shows(cx, "assistant-working"));
}

#[gpui_kit::test]
fn a_conversation_the_agent_cannot_go_on_with_should_start_over(cx: &mut TestAppContext) {
    let app = asking(cx, answered("Ok."));
    ask(&app, cx, "oi");
    app.agent
        .will_say(vec![Said::Failed("No conversation found".into()), Said::Done]);
    ask(&app, cx, "e agora?");
    app.agent.will_say(answered("Ok."));

    ask(&app, cx, "de novo");

    assert_eq!(app.agent.asked().last().and_then(|(_, ask)| ask.session.clone()), None);
}
