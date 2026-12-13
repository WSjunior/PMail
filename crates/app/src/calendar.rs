//! The calendar: a week from Sunday, as Thunderbird's pt-BR week starts, with all-day events above the hours, and a
//! side panel that shows the picked event, the form for a new one, or the day's agenda.

use std::sync::Arc;

use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime, Timelike};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, ClickEvent, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
    Window, div, px, rgb, rgba,
};

use crate::icons::icon;
use crate::look;
use crate::source::{Event, Mailbox, NewEvent};

/// The hours the grid shows; earlier and later events sit at its edges.
const FIRST_HOUR: u32 = 6;
const LAST_HOUR: u32 = 23;
const HOUR: f32 = 40.;
const HOURS_COLUMN: f32 = 52.;

const MONTHS: [&str; 12] = [
    "janeiro",
    "fevereiro",
    "março",
    "abril",
    "maio",
    "junho",
    "julho",
    "agosto",
    "setembro",
    "outubro",
    "novembro",
    "dezembro",
];
const WEEKDAYS: [&str; 7] = ["dom", "seg", "ter", "qua", "qui", "sex", "sáb"];

pub struct CalendarView {
    source: Arc<dyn Mailbox>,
    today: NaiveDate,
    /// The Sunday the shown week starts on.
    week: NaiveDate,
    events: Vec<Event>,
    picked: Option<String>,
    form: Option<EventForm>,
    /// The last error or confirmation.
    note: Option<String>,
}

struct EventForm {
    title: Entity<InputState>,
    date: Entity<InputState>,
    start: Entity<InputState>,
    end: Entity<InputState>,
    location: Entity<InputState>,
    notes: Entity<InputState>,
    all_day: bool,
    problem: Option<String>,
    /// The event is on its way: a second Save waits for its answer.
    saving: bool,
}

impl CalendarView {
    pub fn new(source: Arc<dyn Mailbox>, today: NaiveDate, _window: &mut Window, _cx: &mut Context<Self>) -> Self {
        Self {
            source,
            today,
            week: sunday(today),
            events: Vec::new(),
            picked: None,
            form: None,
            note: None,
        }
    }

    #[must_use]
    pub fn events(&self) -> &[Event] {
        &self.events
    }

    #[must_use]
    pub fn week(&self) -> NaiveDate {
        self.week
    }

    /// Reads events from another account, the one the server settings just saved.
    pub fn set_source(&mut self, source: Arc<dyn Mailbox>, cx: &mut Context<Self>) {
        self.source = source;
        self.reload(cx);
    }

    /// Asks the source for the shown week's events.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let (source, week) = (self.source.clone(), self.week);
        let from = week.and_time(NaiveTime::MIN);
        let to = from + Duration::days(7);
        cx.spawn(async move |this, cx| {
            let events = cx.background_spawn(async move { source.events(from, to) }).await;
            this.update(cx, |this, cx| {
                // An answer for a week no longer shown is dropped; the shown week's own answer is on its way.
                if this.week != week {
                    return;
                }
                match events {
                    Ok(events) => this.events = events,
                    Err(error) => this.note = Some(format!("Não consegui ler o calendário: {error}")),
                }
                cx.notify();
            })
        })
        .detach();
    }

    fn shift(&mut self, weeks: i64, cx: &mut Context<Self>) {
        self.week = if weeks == 0 {
            sunday(self.today)
        } else {
            self.week + Duration::weeks(weeks)
        };
        self.picked = None;
        self.reload(cx);
        cx.notify();
    }

    fn open_form(&mut self, day: NaiveDate, hour: u32, window: &mut Window, cx: &mut Context<Self>) {
        let field = |value: String, placeholder: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(value)
            })
        };
        let title = field(String::new(), "Novo evento", window, cx);
        title.update(cx, |t, cx| t.focus(window, cx));
        self.form = Some(EventForm {
            title,
            date: field(day.format("%d/%m/%Y").to_string(), "dd/mm/aaaa", window, cx),
            start: field(format!("{hour:02}:00"), "hh:mm", window, cx),
            end: field(format!("{:02}:00", (hour + 1).min(23)), "hh:mm", window, cx),
            location: field(String::new(), "", window, cx),
            notes: field(String::new(), "", window, cx),
            all_day: false,
            problem: None,
            saving: false,
        });
        self.picked = None;
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &mut self.form else { return };
        if form.saving {
            return;
        }
        let event = match form.read(cx) {
            Ok(event) => event,
            Err(problem) => {
                form.problem = Some(problem.into());
                cx.notify();
                return;
            }
        };
        form.saving = true;
        let source = self.source.clone();
        cx.spawn(async move |this, cx| {
            let created = cx.background_spawn(async move { source.create_event(&event) }).await;
            this.update(cx, |this, cx| {
                match created {
                    Ok(id) => {
                        this.form = None;
                        this.picked = Some(id);
                        this.note = Some("Evento salvo".into());
                        this.reload(cx);
                    }
                    Err(error) => {
                        if let Some(form) = &mut this.form {
                            form.saving = false;
                            form.problem = Some(error);
                        }
                    }
                }
                cx.notify();
            })
        })
        .detach();
    }

    fn delete(&mut self, id: String, cx: &mut Context<Self>) {
        let source = self.source.clone();
        cx.spawn(async move |this, cx| {
            let gone = cx.background_spawn(async move { source.delete_event(&id) }).await;
            this.update(cx, |this, cx| {
                match gone {
                    Ok(()) => {
                        this.picked = None;
                        this.note = Some("Evento excluído".into());
                        this.reload(cx);
                    }
                    Err(error) => this.note = Some(format!("Não consegui excluir: {error}")),
                }
                cx.notify();
            })
        })
        .detach();
    }

    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let end = self.week + Duration::days(6);
        let month = MONTHS[self.week.month0() as usize];
        let range = if self.week.month() == end.month() {
            format!("{} – {} de {month}", self.week.day(), end.day())
        } else {
            format!(
                "{} de {month} – {} de {}",
                self.week.day(),
                end.day(),
                MONTHS[end.month0() as usize]
            )
        };
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .pt(px(18.))
            .px(px(20.))
            .pb(px(12.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .gap(px(2.))
                    .child(
                        div()
                            .id("calendar-title")
                            .test_support()
                            .aria_label(format!("{} de {}", capitalise(month), self.week.year()))
                            .text_size(px(22.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("{} de {}", capitalise(month), self.week.year())),
                    )
                    .child(div().text_size(px(12.)).text_color(rgb(look::MUTED)).child(range)),
            )
            .child(
                look::capsule()
                    .child(
                        div()
                            .id("week-today")
                            .test_support()
                            .aria_label("Hoje")
                            .px(px(12.))
                            .h(px(28.))
                            .flex()
                            .items_center()
                            .rounded_full()
                            .cursor_pointer()
                            .text_size(px(12.5))
                            .hover(|b| b.bg(rgba(0x2f6bff1a)))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.shift(0, cx)))
                            .child("Hoje"),
                    )
                    .child(
                        look::capsule_button("week-previous", "left", "Semana anterior")
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.shift(-1, cx))),
                    )
                    .child(
                        look::capsule_button("week-next", "right", "Próxima semana")
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.shift(1, cx))),
                    ),
            )
            .child(
                look::accent(div())
                    .rounded_full()
                    .shadow(vec![look::shadow(6., 14., -6., 0x2563ebb3)])
                    .child(
                        div()
                            .id("event-new")
                            .test_support()
                            .aria_label("Novo evento")
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .h(px(32.))
                            .px(px(14.))
                            .cursor_pointer()
                            .text_color(rgb(0xffffff))
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                let day = if (this.week..this.week + Duration::days(7)).contains(&this.today) {
                                    this.today
                                } else {
                                    this.week
                                };
                                this.open_form(day, 9, window, cx);
                            }))
                            .child(icon("plus", 0xffffff, 14.))
                            .child("Novo evento"),
                    ),
            )
    }

    fn grid(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let days: Vec<NaiveDate> = (0..7).map(|i| self.week + Duration::days(i)).collect();
        let head = div().flex().pl(px(HOURS_COLUMN)).children(days.iter().map(|day| {
            let today = *day == self.today;
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .py(px(6.))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(look::MUTED))
                        .child(WEEKDAYS[day.weekday().num_days_from_sunday() as usize]),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(26.))
                        .rounded_full()
                        .font_family(look::MONO)
                        .text_size(px(12.5))
                        .when(today, |d| {
                            d.bg(rgb(look::BLUE))
                                .text_color(rgb(0xffffff))
                                .font_weight(FontWeight::SEMIBOLD)
                        })
                        .child(day.day().to_string()),
                )
        }));
        let all_day = div()
            .flex()
            .min_h(px(28.))
            .border_b_1()
            .border_color(rgba(0x14285014))
            .child(
                div()
                    .w(px(HOURS_COLUMN))
                    .text_size(px(10.5))
                    .text_color(rgb(look::MUTED))
                    .pt(px(6.))
                    .child("dia todo"),
            )
            .children(days.iter().map(|day| {
                let start = day.and_time(NaiveTime::MIN);
                let end = start + Duration::days(1);
                div().flex_1().flex().flex_col().gap(px(2.)).p(px(2.)).children(
                    self.events
                        .iter()
                        .filter(|e| e.all_day && e.start < end && e.end > start)
                        .map(|e| Self::chip(e, cx)),
                )
            }));
        let hours = LAST_HOUR - FIRST_HOUR + 1;
        #[expect(clippy::cast_precision_loss, reason = "a day has 24 hours")]
        let height = hours as f32 * HOUR;
        let mut columns = Vec::with_capacity(days.len());
        for day in &days {
            columns.push(self.day_column(*day, height, cx).into_any_element());
        }
        let body = div()
            .id("calendar-hours")
            .flex()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(
                div()
                    .w(px(HOURS_COLUMN))
                    .flex_none()
                    .h(px(height))
                    .children((FIRST_HOUR..=LAST_HOUR).map(|h| {
                        div()
                            .h(px(HOUR))
                            .pr(px(8.))
                            .text_size(px(10.5))
                            .font_family(look::MONO)
                            .text_color(rgb(look::MUTED))
                            .child(format!("{h:02}:00"))
                    })),
            )
            .children(columns);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .px(px(12.))
            .pb(px(12.))
            .child(head)
            .child(all_day)
            .child(body)
    }

    fn day_column(&self, day: NaiveDate, height: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let start = day.and_time(NaiveTime::MIN);
        let end = start + Duration::days(1);
        div()
            .relative()
            .flex_1()
            .h(px(height))
            .border_l_1()
            .border_color(rgba(0x14285012))
            .when(day == self.today, |d| d.bg(rgba(0x2f6bff08)))
            .children((FIRST_HOUR..=LAST_HOUR).map(|h| {
                div()
                    .id(SharedString::from(format!("slot-{}-{h}", day.format("%Y-%m-%d"))))
                    .h(px(HOUR))
                    .border_b_1()
                    .border_color(rgba(0x1428500d))
                    .hover(|s| s.bg(rgba(0x2f6bff0d)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.open_form(day, h, window, cx)))
            }))
            .children(
                self.events
                    .iter()
                    .filter(|e| !e.all_day && e.start < end && e.end > start)
                    .map(|e| {
                        let top = offset(e.start.max(start));
                        let bottom = offset(e.end.min(end)).max(top + HOUR / 2.);
                        div()
                            .absolute()
                            .top(px(top))
                            .left(px(2.))
                            .right(px(4.))
                            .h(px(bottom - top))
                            .child(self.block(e, cx))
                    }),
            )
    }

    fn block(&self, e: &Event, cx: &mut Context<Self>) -> impl IntoElement {
        let picked = self.picked.as_deref() == Some(e.id.as_str());
        let id = e.id.clone();
        div()
            .id(SharedString::from(format!("event-{}", e.id)))
            .test_support()
            .aria_label(e.title.clone())
            .size_full()
            // Over the hour slots: a click picks the event, not the empty hour under it.
            .occlude()
            .overflow_hidden()
            .px(px(6.))
            .py(px(3.))
            .rounded(px(7.))
            .border_l_2()
            .border_color(rgb(look::BLUE))
            .bg(if picked { rgb(0xbcd2ff) } else { rgb(0xd6e4ff) })
            .cursor_pointer()
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.picked = Some(id.clone());
                this.form = None;
                cx.notify();
            }))
            .child(
                div()
                    .truncate()
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(0x1d3a8a))
                    .child(e.title.clone()),
            )
            .child(
                div()
                    .font_family(look::MONO)
                    .text_size(px(10.5))
                    .text_color(rgb(0x3b5bb5))
                    .child(format!("{} – {}", e.start.format("%H:%M"), e.end.format("%H:%M"))),
            )
    }

    fn chip(e: &Event, cx: &mut Context<Self>) -> AnyElement {
        let id = e.id.clone();
        div()
            .id(SharedString::from(format!("event-{}", e.id)))
            .test_support()
            .aria_label(e.title.clone())
            .truncate()
            .px(px(6.))
            .py(px(2.))
            .rounded(px(6.))
            .bg(rgb(0xfff1e6))
            .text_color(rgb(0xc2410c))
            .text_size(px(11.5))
            .font_weight(FontWeight::MEDIUM)
            .cursor_pointer()
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.picked = Some(id.clone());
                this.form = None;
                cx.notify();
            }))
            .child(e.title.clone())
            .into_any_element()
    }

    fn panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let content: AnyElement = if let Some(form) = &self.form {
            Self::form_view(form, cx).into_any_element()
        } else if let Some(event) = self
            .picked
            .as_ref()
            .and_then(|id| self.events.iter().find(|e| &e.id == id))
        {
            Self::details(event, cx).into_any_element()
        } else {
            self.agenda().into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(300.))
            .h_full()
            .bg(rgb(0xffffff))
            .border_l_1()
            .border_color(rgba(0x14285014))
            .p(px(20.))
            .gap(px(12.))
            .child(content)
            .when_some(self.note.clone(), |panel, note| {
                panel.child(
                    div()
                        .id("calendar-note")
                        .mt_auto()
                        .text_size(px(12.))
                        .text_color(rgb(look::MUTED))
                        .child(note),
                )
            })
    }

    fn agenda(&self) -> impl IntoElement {
        let start = self.today.and_time(NaiveTime::MIN);
        let end = start + Duration::days(1);
        let today: Vec<&Event> = self.events.iter().filter(|e| e.start < end && e.end > start).collect();
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(look::heading("Hoje"))
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!(
                        "{} de {}",
                        self.today.day(),
                        MONTHS[self.today.month0() as usize]
                    )),
            )
            .when(today.is_empty(), |d| {
                d.child(
                    div()
                        .text_size(px(12.5))
                        .text_color(rgb(look::MUTED))
                        .child("Nenhum evento hoje."),
                )
            })
            .children(today.into_iter().map(|e| {
                div()
                    .flex()
                    .gap(px(10.))
                    .child(div().w(px(3.)).rounded_full().bg(rgb(look::BLUE)))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(e.title.clone()),
                            )
                            .child(
                                div()
                                    .font_family(look::MONO)
                                    .text_size(px(11.))
                                    .text_color(rgb(look::MUTED))
                                    .child(when(e)),
                            ),
                    )
            }))
    }

    fn details(e: &Event, cx: &mut Context<Self>) -> impl IntoElement {
        let id = e.id.clone();
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(look::heading("Evento"))
            .child(
                div()
                    .id("event-title")
                    .test_support()
                    .aria_label(e.title.clone())
                    .text_size(px(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(e.title.clone()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(icon("clock", look::MUTED, 15.))
                    .child(div().text_size(px(13.)).child(when(e))),
            )
            .when(!e.location.is_empty(), |d| {
                d.child(
                    div()
                        .text_size(px(13.))
                        .text_color(rgb(0x46536a))
                        .child(format!("Local: {}", e.location)),
                )
            })
            .child(
                div().flex().child(
                    look::capsule().child(
                        look::capsule_button("event-delete", "trash", "Excluir evento")
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.delete(id.clone(), cx))),
                    ),
                ),
            )
    }

    fn form_view(form: &EventForm, cx: &mut Context<Self>) -> impl IntoElement {
        let field = |label: &'static str, input: &Entity<InputState>, id: &'static str| {
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(div().text_size(px(12.)).text_color(rgb(look::MUTED)).child(label))
                .child(Input::new(input).id(id))
        };
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(look::heading("Novo evento"))
            .child(field("Título", &form.title, "event-form-title"))
            .child(field("Data", &form.date, "event-form-date"))
            .when(!form.all_day, |d| {
                d.child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(div().flex_1().child(field("Início", &form.start, "event-form-start")))
                        .child(div().flex_1().child(field("Término", &form.end, "event-form-end"))),
                )
            })
            .child(
                Checkbox::new("event-form-all-day")
                    .label("Dia inteiro")
                    .checked(form.all_day)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        if let Some(form) = &mut this.form {
                            form.all_day = *checked;
                            cx.notify();
                        }
                    })),
            )
            .child(field("Local", &form.location, "event-form-location"))
            .child(field("Descrição", &form.notes, "event-form-notes"))
            .when_some(form.problem.clone(), |d, problem| {
                d.child(
                    div()
                        .id("event-form-problem")
                        .test_support()
                        .aria_label(problem.clone())
                        .text_size(px(12.5))
                        .text_color(rgb(0xc2410c))
                        .child(problem),
                )
            })
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(
                        look::accent(div()).rounded_full().child(
                            div()
                                .id("event-form-save")
                                .test_support()
                                .aria_label("Salvar")
                                .px(px(16.))
                                .h(px(32.))
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .text_color(rgb(0xffffff))
                                .font_weight(FontWeight::MEDIUM)
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.save(cx)))
                                .child("Salvar"),
                        ),
                    )
                    .child(
                        div()
                            .id("event-form-cancel")
                            .test_support()
                            .aria_label("Cancelar")
                            .px(px(14.))
                            .h(px(32.))
                            .flex()
                            .items_center()
                            .rounded_full()
                            .cursor_pointer()
                            .bg(rgba(0x1428500f))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.form = None;
                                cx.notify();
                            }))
                            .child("Cancelar"),
                    ),
            )
    }
}

impl EventForm {
    /// The event the form describes, or what is wrong with it.
    fn read(&self, cx: &gpui_kit::App) -> Result<NewEvent, &'static str> {
        let value = |input: &Entity<InputState>| input.read(cx).value().trim().to_owned();
        let title = value(&self.title);
        if title.is_empty() {
            return Err("Informe o título.");
        }
        let date =
            NaiveDate::parse_from_str(&value(&self.date), "%d/%m/%Y").map_err(|_| "Data inválida: use dd/mm/aaaa.")?;
        let (start, end) = if self.all_day {
            (
                date.and_time(NaiveTime::MIN),
                (date + Duration::days(1)).and_time(NaiveTime::MIN),
            )
        } else {
            let time =
                |text: String| NaiveTime::parse_from_str(&text, "%H:%M").map_err(|_| "Hora inválida: use hh:mm.");
            (
                date.and_time(time(value(&self.start))?),
                date.and_time(time(value(&self.end))?),
            )
        };
        if end <= start {
            return Err("O término vem antes do início.");
        }
        Ok(NewEvent {
            title,
            start,
            end,
            location: value(&self.location),
            all_day: self.all_day,
            notes: value(&self.notes),
        })
    }
}

impl Render for CalendarView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("calendar")
            .flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(self.header(cx))
                    .child(self.grid(cx)),
            )
            .child(self.panel(cx))
    }
}

/// The Sunday on or before `day`.
#[must_use]
pub fn sunday(day: NaiveDate) -> NaiveDate {
    day - Duration::days(i64::from(day.weekday().num_days_from_sunday()))
}

/// How far down the hour grid `at` sits.
#[expect(clippy::cast_precision_loss, reason = "minutes in a day fit an f32")]
fn offset(at: NaiveDateTime) -> f32 {
    let minutes = (at.hour() * 60 + at.minute()).clamp(FIRST_HOUR * 60, (LAST_HOUR + 1) * 60) - FIRST_HOUR * 60;
    minutes as f32 / 60. * HOUR
}

fn when(e: &Event) -> String {
    if e.all_day {
        format!("{}, dia inteiro", e.start.format("%d/%m"))
    } else {
        format!(
            "{} · {} – {}",
            e.start.format("%d/%m"),
            e.start.format("%H:%M"),
            e.end.format("%H:%M")
        )
    }
}

fn capitalise(word: &str) -> String {
    let mut chars = word.chars();
    chars.next().map_or_default(|c| c.to_uppercase().chain(chars).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_week_starts_on_the_sunday_before() {
        let saturday = NaiveDate::from_ymd_opt(2026, 12, 19).unwrap();

        assert_eq!(sunday(saturday), NaiveDate::from_ymd_opt(2026, 12, 13).unwrap());
    }

    #[test]
    fn an_hour_sits_its_height_below_the_first() {
        let ten = NaiveDate::from_ymd_opt(2026, 12, 13)
            .unwrap()
            .and_hms_opt(10, 30, 0)
            .unwrap();

        assert!((offset(ten) - 4.5 * HOUR).abs() < f32::EPSILON);
    }
}
