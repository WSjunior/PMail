//! Contatos: the profile's address books, as Thunderbird's Address Book shows them. The books stand on the left
//! ("Todos os catálogos de endereços" first), the picked book's contacts and their search in the middle, and the
//! picked contact's card on the right, which turns into Thunderbird's contact form to make or edit one. Every store
//! call runs off the UI thread; the view reads again after its own changes and when the store's change counter
//! moves, which it looks at every two seconds as the window does for mail.

mod books;
mod card;
mod form;
mod list;

use std::sync::Arc;
use std::time::Duration;

use chrono::{Datelike as _, NaiveDate};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    Styled as _, Subscription, Task, Window, div, px, relative, rgb,
};

use self::form::Form;
use crate::look;
use crate::source::{AddressBooks, Book, BookKind, Failure, StoredContact};

/// How often the view looks at the store's change counter.
const WATCH: Duration = Duration::from_secs(2);

/// Thunderbird's name for every book at once.
const ALL_BOOKS: &str = "Todos os catálogos de endereços";

/// What the view asks of the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContactsEvent {
    /// Opens a new message to the `Name <address>` line: the contact card's Escrever.
    Write(String),
}

/// The address books view the rail's Contatos opens.
pub struct ContactsView {
    source: Arc<dyn AddressBooks>,
    books: Vec<Book>,
    /// The book picked; none is every book.
    book: Option<i64>,
    /// The picked book's contacts that match the search, as the store orders them.
    contacts: Vec<StoredContact>,
    /// Whether the first read came back.
    loaded: bool,
    selected: Option<i64>,
    search: Entity<InputState>,
    filter: String,
    /// The contact form, when one is being made or edited.
    form: Option<Form>,
    /// Whether Excluir's question is up.
    asking: bool,
    /// Why the last read failed.
    failure: Option<Failure>,
    /// The store's change counter as last read.
    seen: u64,
    /// Drops a read that a newer one overtook.
    generation: u64,
    _watch: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ContactsEvent> for ContactsView {}

impl ContactsView {
    pub fn new(books: Arc<dyn AddressBooks>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(search_hint(None)));
        let searching = cx.subscribe(&search, |this: &mut Self, search, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.filter = search.read(cx).value().to_string();
                this.load(cx);
            }
        });
        let mut this = Self {
            source: books,
            books: Vec::new(),
            book: None,
            contacts: Vec::new(),
            loaded: false,
            selected: None,
            search,
            filter: String::new(),
            form: None,
            asking: false,
            failure: None,
            seen: 0,
            generation: 0,
            _watch: Self::watch(cx),
            _subscriptions: vec![searching],
        };
        this.load(cx);
        this
    }

    /// Reads the store's change counter every [`WATCH`] while the view lives, and the books and contacts again when
    /// it moved: a sync brought contacts, or another view changed one.
    fn watch(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(WATCH).await;
                let Ok(source) = this.read_with(cx, |this, _| this.source.clone()) else {
                    break;
                };
                let now = cx.background_spawn(async move { source.version() }).await;
                let read = this.update(cx, |this, cx| {
                    if now != this.seen {
                        this.load(cx);
                    }
                });
                if read.is_err() {
                    break;
                }
            }
        })
    }

    /// Reads the books and the picked book's contacts off the UI thread.
    fn load(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        let (source, book, filter) = (self.source.clone(), self.book, self.filter.clone());
        cx.spawn(async move |this, cx| {
            let read = cx
                .background_spawn(async move {
                    // The counter first: a change made while reading moves it again and brings another read.
                    let version = source.version();
                    let books = source.books()?;
                    let contacts = source.contacts(book, &filter)?;
                    Ok::<_, Failure>((version, books, contacts))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.loaded = true;
                match read {
                    Ok((version, books, contacts)) => {
                        this.seen = version;
                        this.failure = None;
                        this.books = books;
                        this.contacts = contacts;
                        if this
                            .selected
                            .is_some_and(|id| !this.contacts.iter().any(|c| c.id == id))
                        {
                            this.selected = None;
                            this.asking = false;
                        }
                        // A book that went away with its account: back to every book.
                        if this.book.is_some_and(|id| !this.books.iter().any(|b| b.id == id)) {
                            this.book = None;
                            this.load(cx);
                        }
                    }
                    Err(error) => this.failure = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Lists one book's contacts, or every book's.
    fn pick_book(&mut self, book: Option<i64>, window: &mut Window, cx: &mut Context<Self>) {
        self.book = book;
        let hint = search_hint(self.book_named(book));
        self.search
            .update(cx, |search, cx| search.set_placeholder(hint, window, cx));
        self.load(cx);
        cx.notify();
    }

    fn book_named(&self, book: Option<i64>) -> Option<&str> {
        book.and_then(|id| self.books.iter().find(|b| b.id == id))
            .map(|b| b.name.as_str())
    }

    fn select(&mut self, id: i64, cx: &mut Context<Self>) {
        self.selected = Some(id);
        self.form = None;
        self.asking = false;
        cx.notify();
    }

    /// The contact whose card is shown.
    fn chosen(&self) -> Option<&StoredContact> {
        let id = self.selected?;
        self.contacts.iter().find(|c| c.id == id)
    }

    /// Whether the contact's book takes changes: Exchange's does not.
    fn writable(&self, contact: &StoredContact) -> bool {
        self.books
            .iter()
            .find(|b| b.id == contact.book_id)
            .is_some_and(Book::writable)
    }

    /// Where a new contact goes: the picked book when it takes changes, else the personal one.
    fn target(&self) -> Option<&Book> {
        self.book
            .and_then(|id| self.books.iter().find(|b| b.id == id))
            .filter(|b| b.writable())
            .or_else(|| self.books.iter().find(|b| b.kind == BookKind::Personal))
    }

    /// Novo contato: the empty form, for the book it will go into.
    fn new_contact(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(book) = self.target().map(|b| b.id) else {
            return;
        };
        let form = Form::new(None, book, &crate::source::Contact::default(), window, cx);
        form.focus(window, cx);
        self.form = Some(form);
        self.asking = false;
        cx.notify();
    }

    /// Editar: the form filled with the contact shown.
    fn edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(contact) = self.chosen().filter(|c| self.writable(c)).cloned() else {
            return;
        };
        let form = Form::new(Some(contact.id), contact.book_id, &contact.contact, window, cx);
        form.focus(window, cx);
        self.form = Some(form);
        self.asking = false;
        cx.notify();
    }

    fn cancel_form(&mut self, cx: &mut Context<Self>) {
        self.form = None;
        cx.notify();
    }

    /// Salvar: keeps the form's contact off the UI thread, then shows its card; a form Thunderbird would refuse
    /// says why and stays open.
    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &mut self.form else {
            return;
        };
        let contact = match form.contact(cx) {
            Ok(contact) => contact,
            Err(note) => {
                form.note = Some(note);
                cx.notify();
                return;
            }
        };
        let (book, id, source) = (form.book, form.id, self.source.clone());
        cx.spawn(async move |this, cx| {
            let saved = cx
                .background_spawn(async move { source.save(book, id, &contact) })
                .await;
            let _ = this.update(cx, |this, cx| {
                match saved {
                    Ok(id) => {
                        this.form = None;
                        this.selected = Some(id);
                        this.load(cx);
                    }
                    Err(error) => {
                        if let Some(form) = &mut this.form {
                            form.note = Some(error);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Excluir: Thunderbird's question first.
    fn ask_delete(&mut self, cx: &mut Context<Self>) {
        if self.chosen().is_some_and(|c| self.writable(c)) {
            self.asking = true;
            cx.notify();
        }
    }

    fn cancel_delete(&mut self, cx: &mut Context<Self>) {
        self.asking = false;
        cx.notify();
    }

    /// The answer to Excluir's question: deletes the contact off the UI thread.
    fn delete(&mut self, cx: &mut Context<Self>) {
        self.asking = false;
        let Some(id) = self.selected else {
            cx.notify();
            return;
        };
        let source = self.source.clone();
        cx.spawn(async move |this, cx| {
            let done = cx.background_spawn(async move { source.delete(id) }).await;
            let _ = this.update(cx, |this, cx| {
                match done {
                    Ok(()) => {
                        if this.selected == Some(id) {
                            this.selected = None;
                        }
                    }
                    Err(error) => this.failure = Some(error),
                }
                this.load(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Escrever: asks the window for a new message to the contact's primary address.
    fn write(&mut self, cx: &mut Context<Self>) {
        let Some(contact) = self.chosen() else {
            return;
        };
        if let Some(address) = contact.contact.emails.first() {
            let line = pmail_core::mail::line(&display_name(contact), address);
            cx.emit(ContactsEvent::Write(line));
        }
    }

    /// Sincronizar: every account's book syncs now, then the view reads again.
    fn sync(&mut self, cx: &mut Context<Self>) {
        let source = self.source.clone();
        cx.spawn(async move |this, cx| {
            cx.background_spawn(async move { source.refresh() }).await;
            let _ = this.update(cx, Self::load);
        })
        .detach();
    }
}

impl Render for ContactsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("contacts")
            .relative()
            .flex()
            .flex_1()
            .min_w_0()
            .size_full()
            .font_family(look::TEXT)
            .text_color(rgb(look::INK))
            .text_size(px(13.))
            .line_height(relative(1.3))
            .child(self.books_pane(cx))
            .child(self.list_pane(cx))
            .child(self.detail_pane(cx))
            .when(self.asking, |root| root.child(self.question(cx)))
    }
}

/// The search field's hint, as Thunderbird words it for the book picked.
fn search_hint(book: Option<&str>) -> String {
    match book {
        Some(name) => format!("Pesquisar em {name}…"),
        None => "Pesquisar em todos os catálogos de endereços…".to_owned(),
    }
}

/// The name a contact is shown by: its display name, else its first and last names, else its primary address.
fn display_name(contact: &StoredContact) -> String {
    let c = &contact.contact;
    let name = c.shown_name();
    if name.is_empty() {
        c.emails.first().cloned().unwrap_or_default()
    } else {
        name
    }
}

/// Thunderbird's display name when none was typed: the first and last names.
fn default_name(first: &str, last: &str) -> String {
    pmail_core::Contact::joined_name(first, last)
}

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

/// A `YYYY-MM-DD` birthday as Thunderbird shows it in Portuguese: "13 de dezembro de 1990"; anything else as kept.
fn birthday_text(birthday: &str) -> String {
    match NaiveDate::parse_from_str(birthday, "%Y-%m-%d") {
        Ok(day) => format!("{} de {} de {}", day.day(), MONTHS[day.month0() as usize], day.year()),
        Err(_) => birthday.to_owned(),
    }
}

/// The day, month and year a kept `YYYY-MM-DD` birthday fills the form's fields with.
fn birthday_parts(birthday: &str) -> (String, String, String) {
    match NaiveDate::parse_from_str(birthday, "%Y-%m-%d") {
        Ok(day) => (day.day().to_string(), day.month().to_string(), day.year().to_string()),
        Err(_) => (String::new(), String::new(), String::new()),
    }
}

/// The birthday the form's day, month and year make: empty when all three are, `YYYY-MM-DD` when they make a real
/// day, and none otherwise.
fn birthday_from(day: &str, month: &str, year: &str) -> Option<String> {
    let (day, month, year) = (day.trim(), month.trim(), year.trim());
    if day.is_empty() && month.is_empty() && year.is_empty() {
        return Some(String::new());
    }
    let date = NaiveDate::from_ymd_opt(year.parse().ok()?, month.parse().ok()?, day.parse().ok()?)?;
    Some(date.format("%Y-%m-%d").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_name_joins_first_and_last() {
        assert_eq!(
            [
                default_name("Ana", "Souza"),
                default_name("", "Souza"),
                default_name(" ", "")
            ],
            ["Ana Souza", "Souza", ""]
        );
    }

    #[test]
    fn a_birthday_reads_as_thunderbird_writes_it() {
        assert_eq!(birthday_text("1990-03-05"), "5 de março de 1990");
    }

    #[test]
    fn a_birthday_fills_the_day_month_and_year() {
        assert_eq!(
            birthday_parts("1990-03-05"),
            ("5".to_owned(), "3".to_owned(), "1990".to_owned())
        );
    }

    #[test]
    fn the_form_makes_a_birthday_only_of_a_real_day() {
        assert_eq!(
            [
                birthday_from("5", "3", "1990"),
                birthday_from("", "", ""),
                birthday_from("31", "2", "1990"),
                birthday_from("5", "", "1990"),
            ],
            [Some("1990-03-05".to_owned()), Some(String::new()), None, None]
        );
    }
}
