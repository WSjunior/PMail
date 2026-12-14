//! The calendar: the week around today, moving between weeks, and creating and deleting events.

mod common;

use gpui_kit::TestAppContext;

fn calendar(cx: &mut TestAppContext) -> common::Harness {
    let app = common::open(cx);
    app.click(cx, "rail-calendar");
    app
}

#[gpui_kit::test]
fn the_calendar_should_title_the_month(cx: &mut TestAppContext) {
    let app = calendar(cx);

    assert_eq!(app.label(cx, "calendar-title").as_deref(), Some("Dezembro de 2026"));
}

#[gpui_kit::test]
fn the_week_should_show_todays_events(cx: &mut TestAppContext) {
    let app = calendar(cx);

    assert_eq!(app.label(cx, "event-s1").as_deref(), Some("Reunião com a Marina"));
}

#[gpui_kit::test]
fn the_week_should_show_all_day_events(cx: &mut TestAppContext) {
    let app = calendar(cx);

    assert_eq!(app.label(cx, "event-s5").as_deref(), Some("Feriado"));
}

#[gpui_kit::test]
fn the_week_should_leave_out_the_week_before(cx: &mut TestAppContext) {
    let app = calendar(cx);

    assert!(!app.shows(cx, "event-s4"));
}

#[gpui_kit::test]
fn the_previous_week_should_show_its_events(cx: &mut TestAppContext) {
    let app = calendar(cx);

    app.click(cx, "week-previous");

    assert!(app.shows(cx, "event-s4"));
}

#[gpui_kit::test]
fn the_next_week_should_leave_out_this_weeks_events(cx: &mut TestAppContext) {
    let app = calendar(cx);

    app.click(cx, "week-next");

    assert!(!app.shows(cx, "event-s1"));
}

#[gpui_kit::test]
fn today_should_bring_the_week_back(cx: &mut TestAppContext) {
    let app = calendar(cx);
    app.click(cx, "week-next");
    app.click(cx, "week-next");

    app.click(cx, "week-today");

    assert!(app.shows(cx, "event-s1"));
}

#[gpui_kit::test]
fn picking_an_event_should_show_its_details(cx: &mut TestAppContext) {
    let app = calendar(cx);

    app.click(cx, "event-s3");

    assert_eq!(app.label(cx, "event-title").as_deref(), Some("Revisão do contrato"));
}

#[gpui_kit::test]
fn saving_a_new_event_should_store_it(cx: &mut TestAppContext) {
    let app = calendar(cx);
    app.click(cx, "event-new");
    app.type_text(cx, "Consulta");

    app.click(cx, "event-form-save");

    let stored = app
        .events()
        .into_iter()
        .find(|e| e.title == "Consulta")
        .expect("the event was stored");
    assert_eq!(
        stored.start,
        common::today().and_hms_opt(9, 0, 0).expect("nine o'clock")
    );
}

#[gpui_kit::test]
fn a_saved_event_should_show_in_the_week(cx: &mut TestAppContext) {
    let app = calendar(cx);
    app.click(cx, "event-new");
    app.type_text(cx, "Consulta");

    app.click(cx, "event-form-save");

    let id = app
        .events()
        .into_iter()
        .find(|e| e.title == "Consulta")
        .expect("the event was stored")
        .id;
    assert!(app.shows(cx, &format!("event-{id}")));
}

#[gpui_kit::test]
fn an_event_without_a_title_should_say_why(cx: &mut TestAppContext) {
    let app = calendar(cx);
    app.click(cx, "event-new");

    app.click(cx, "event-form-save");

    assert_eq!(
        app.label(cx, "event-form-problem").as_deref(),
        Some("Informe o título.")
    );
}

#[gpui_kit::test]
fn an_event_that_ends_before_it_starts_should_not_be_stored(cx: &mut TestAppContext) {
    let app = calendar(cx);
    app.click(cx, "event-new");
    app.type_text(cx, "Ao contrário");
    app.click(cx, "event-form-end");
    app.press(cx, "ctrl-a");
    app.type_text(cx, "08:00");

    app.click(cx, "event-form-save");

    assert!(app.events().iter().all(|e| e.title != "Ao contrário"));
}

#[gpui_kit::test]
fn an_all_day_event_should_span_the_day(cx: &mut TestAppContext) {
    let app = calendar(cx);
    app.click(cx, "event-new");
    app.type_text(cx, "Folga");
    app.click(cx, "event-form-all-day");

    app.click(cx, "event-form-save");

    let stored = app
        .events()
        .into_iter()
        .find(|e| e.title == "Folga")
        .expect("the event was stored");
    assert!(stored.all_day);
}

#[gpui_kit::test]
fn cancelling_should_store_nothing(cx: &mut TestAppContext) {
    let app = calendar(cx);
    let before = app.events().len();
    app.click(cx, "event-new");
    app.type_text(cx, "Desisti");

    app.click(cx, "event-form-cancel");

    assert_eq!(app.events().len(), before);
}

#[gpui_kit::test]
fn deleting_an_event_should_remove_it(cx: &mut TestAppContext) {
    let app = calendar(cx);
    app.click(cx, "event-s1");

    app.click(cx, "event-delete");

    assert!(app.events().iter().all(|e| e.id != "s1"));
}

#[gpui_kit::test]
fn a_deleted_event_should_leave_the_week(cx: &mut TestAppContext) {
    let app = calendar(cx);
    app.click(cx, "event-s1");

    app.click(cx, "event-delete");

    assert!(!app.shows(cx, "event-s1"));
}
