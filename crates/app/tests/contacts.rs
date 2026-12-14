//! Contatos: the address books, the list, the contact's card, the form that makes and edits a contact, and the
//! question before deleting, over the real profile on an in-memory store.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    App, AppContext as _, Entity, ScrollDelta, TestAppContext, Window, WindowHandle, base::Root, point, px, size,
};
use pmail_app::accounts::Profile;
use pmail_app::contacts::{ContactsEvent, ContactsView};
use pmail_app::source::{AddressBooks, Book, BookKind, Contact, Failure, StoredContact};
use pmail_core::{ContactBatch, ContactChange, RemoteContact};
use pmail_store::{NewAccount, Server, Store};

/// The profile's books, counting the syncs asked for.
struct Books {
    profile: Profile,
    refreshed: AtomicUsize,
}

impl AddressBooks for Books {
    fn books(&self) -> Result<Vec<Book>, Failure> {
        self.profile.books()
    }

    fn contacts(&self, book: Option<i64>, filter: &str) -> Result<Vec<StoredContact>, Failure> {
        self.profile.contacts(book, filter)
    }

    fn contact(&self, id: i64) -> Result<StoredContact, Failure> {
        self.profile.contact(id)
    }

    fn save(&self, book: i64, id: Option<i64>, contact: &Contact) -> Result<i64, Failure> {
        self.profile.save(book, id, contact)
    }

    fn delete(&self, id: i64) -> Result<(), Failure> {
        self.profile.delete(id)
    }

    fn refresh(&self) {
        self.refreshed.fetch_add(1, Ordering::SeqCst);
        self.profile.refresh();
    }

    fn version(&self) -> u64 {
        self.profile.version()
    }
}

struct Harness {
    handle: WindowHandle<Root>,
    store: Arc<Store>,
    books: Arc<Books>,
    written: Arc<Mutex<Vec<String>>>,
    _view: Entity<ContactsView>,
}

fn store() -> Arc<Store> {
    Arc::new(Store::in_memory().expect("an in-memory profile"))
}

/// The view over a fresh profile.
fn open(cx: &mut TestAppContext) -> Harness {
    open_over(cx, store())
}

/// The view over `store`, which the test may have filled first.
fn open_over(cx: &mut TestAppContext, store: Arc<Store>) -> Harness {
    cx.update(|cx| {
        gpui_kit::init(cx);
        pmail_app::bind_keys(cx);
    });
    let books = Arc::new(Books {
        profile: Profile::over(store.clone()),
        refreshed: AtomicUsize::new(0),
    });
    let written = Arc::new(Mutex::new(Vec::new()));
    let mut view = None;
    let source: Arc<dyn AddressBooks> = books.clone();
    let heard = written.clone();
    let handle = cx.open_window(size(px(1280.), px(820.)), |window, cx| {
        let contacts = cx.new(|cx| ContactsView::new(source, window, cx));
        view = Some(contacts.clone());
        Root::new(contacts, window, cx)
    });
    let view = view.expect("the window built its view");
    cx.update(|cx| {
        cx.subscribe(&view, move |_, event: &ContactsEvent, _| match event {
            ContactsEvent::Write(line) => heard.lock().expect("the lock").push(line.clone()),
        })
        .detach();
    });
    cx.run_until_parked();
    Harness {
        handle,
        store,
        books,
        written,
        _view: view,
    }
}

impl Harness {
    fn act<R>(&self, cx: &mut TestAppContext, act: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        let out = cx
            .update_window(self.handle.into(), |_, window, cx| {
                window.render_frame(cx);
                act(window, cx)
            })
            .expect("the window is open");
        cx.run_until_parked();
        out
    }

    fn click(&self, cx: &mut TestAppContext, id: &str) {
        let id = id.to_owned();
        self.act(cx, |window, cx| window.click(id, cx));
    }

    fn press(&self, cx: &mut TestAppContext, key: &str) {
        self.act(cx, |window, cx| window.press(key, cx));
    }

    fn type_text(&self, cx: &mut TestAppContext, text: &str) {
        self.act(cx, |window, cx| window.input(text, cx));
    }

    /// Clicks the field `id` and types `text` over what it held.
    fn fill(&self, cx: &mut TestAppContext, id: &str, text: &str) {
        self.click(cx, id);
        self.press(cx, "ctrl-a");
        self.press(cx, "backspace");
        self.type_text(cx, text);
    }

    /// Scrolls the element `id` down by `pixels`, as a wheel would.
    fn scroll_down(&self, cx: &mut TestAppContext, id: &str, pixels: f32) {
        let id = id.to_owned();
        self.act(cx, |window, cx| {
            window.scroll(id, ScrollDelta::Pixels(point(px(0.), px(-pixels))), cx);
        });
    }

    fn shows(&self, cx: &mut TestAppContext, id: &str) -> bool {
        let id = id.to_owned();
        self.act(cx, |window, _| window.try_find(id).is_some())
    }

    fn label(&self, cx: &mut TestAppContext, id: &str) -> Option<String> {
        let id = id.to_owned();
        self.act(cx, |window, _| {
            window.try_find(id).and_then(|e| e.label().map(str::to_owned))
        })
    }

    fn value(&self, cx: &mut TestAppContext, id: &str) -> Option<String> {
        let id = id.to_owned();
        self.act(cx, |window, _| {
            window.try_find(id).and_then(|e| e.value().map(str::to_owned))
        })
    }

    /// The names the list shows, top to bottom.
    fn names(&self, cx: &mut TestAppContext) -> Vec<String> {
        self.act(cx, |window, _| {
            if window.try_find("contacts-list").is_none() {
                return Vec::new();
            }
            window
                .within("contacts-list")
                .find_all("name")
                .into_iter()
                .filter_map(|e| e.label().map(str::to_owned))
                .collect()
        })
    }

    fn book(&self, kind: BookKind) -> Book {
        self.store
            .books()
            .expect("the books")
            .into_iter()
            .find(|b| b.kind == kind)
            .expect("a book of that kind")
    }

    /// Every contact kept, of every book.
    fn kept(&self) -> Vec<StoredContact> {
        self.store.contacts(None, "").expect("the contacts")
    }

    /// Keeps a contact in the personal book behind the view's back; its id.
    fn keep(&self, contact: &Contact) -> i64 {
        let book = self.book(BookKind::Personal).id;
        self.store.save_contact(book, None, contact).expect("kept")
    }
}

/// Lets the view's two-second look at the store come round.
fn wait_for_the_poll(cx: &mut TestAppContext) {
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
}

fn ana() -> Contact {
    Contact {
        name: "Ana Souza".into(),
        first: "Ana".into(),
        last: "Souza".into(),
        nickname: "aninha".into(),
        emails: vec!["ana@example.com".into(), "ana.souza@trabalho.com".into()],
        phones: vec!["+55 62 99999-0000".into()],
        organization: "Estúdio Costa".into(),
        title: "Designer".into(),
        address: "Rua 1, Goiânia".into(),
        birthday: "1990-12-13".into(),
        notes: "Prefere WhatsApp".into(),
        ..Contact::default()
    }
}

fn bruno() -> Contact {
    Contact {
        name: "Bruno Lima".into(),
        first: "Bruno".into(),
        last: "Lima".into(),
        emails: vec!["bruno@example.com".into()],
        ..Contact::default()
    }
}

/// An Exchange account with its read-only Contacts folder holding Carla; the book's id.
fn exchange_book(store: &Store) -> i64 {
    let account = store
        .add_account(&NewAccount {
            name: "Trabalho".into(),
            full_name: "Waldir".into(),
            email: "eu@empresa.com".into(),
            server: Server::Exchange {
                url: "https://mail.empresa.com/EWS/Exchange.asmx".into(),
                username: "eu".into(),
            },
        })
        .expect("an account");
    let book = store
        .ensure_book(account, BookKind::Exchange, "Contatos", "contacts")
        .expect("the book");
    store
        .apply_contacts(
            book,
            &ContactBatch {
                changes: vec![ContactChange::Upsert(RemoteContact {
                    id: "item-1".into(),
                    etag: "1".into(),
                    contact: Contact {
                        uid: "carla".into(),
                        name: "Carla Dias".into(),
                        emails: vec!["carla@empresa.com".into()],
                        ..Contact::default()
                    },
                })],
                state: "s1".into(),
                more: false,
            },
        )
        .expect("synced");
    book
}

fn row(id: i64) -> String {
    format!("contact-{id}")
}

// The books pane.

#[gpui_kit::test]
fn the_books_pane_should_list_every_book_after_all_of_them(cx: &mut TestAppContext) {
    let app = open(cx);
    let (personal, collected) = (app.book(BookKind::Personal), app.book(BookKind::Collected));

    let labels = [
        app.label(cx, "contacts-book-all"),
        app.label(cx, &format!("contacts-book-{}", personal.id)),
        app.label(cx, &format!("contacts-book-{}", collected.id)),
    ];

    assert_eq!(
        labels,
        [
            Some("Todos os catálogos de endereços".to_owned()),
            Some("Catálogo pessoal".to_owned()),
            Some("Endereços coletados".to_owned()),
        ]
    );
}

#[gpui_kit::test]
fn an_exchange_book_should_be_marked_read_only(cx: &mut TestAppContext) {
    let store = store();
    let book = exchange_book(&store);
    let app = open_over(cx, store);

    assert_eq!(
        app.label(cx, &format!("contacts-book-{book}-readonly")).as_deref(),
        Some("somente leitura")
    );
}

#[gpui_kit::test]
fn a_book_whose_sync_failed_should_say_why(cx: &mut TestAppContext) {
    let store = store();
    let book = exchange_book(&store);
    store
        .set_book_error(book, "Entre de novo na conta para liberar os contatos.")
        .expect("kept");
    let app = open_over(cx, store);

    assert_eq!(
        app.label(cx, &format!("contacts-book-{book}-error")).as_deref(),
        Some("Entre de novo na conta para liberar os contatos.")
    );
}

#[gpui_kit::test]
fn picking_a_book_should_list_only_its_contacts(cx: &mut TestAppContext) {
    let store = store();
    let book = exchange_book(&store);
    let app = open_over(cx, store);
    app.keep(&ana());

    app.click(cx, &format!("contacts-book-{book}"));

    assert_eq!(app.names(cx), ["Carla Dias"]);
}

#[gpui_kit::test]
fn all_books_should_list_every_contact_by_name(cx: &mut TestAppContext) {
    let store = store();
    exchange_book(&store);
    let app = open_over(cx, store);
    app.keep(&bruno());
    app.keep(&ana());
    wait_for_the_poll(cx);

    assert_eq!(app.names(cx), ["Ana Souza", "Bruno Lima", "Carla Dias"]);
}

#[gpui_kit::test]
fn sincronizar_should_sync_every_account_book(cx: &mut TestAppContext) {
    let app = open(cx);

    app.click(cx, "contacts-sync");

    assert_eq!(app.books.refreshed.load(Ordering::SeqCst), 1);
}

#[gpui_kit::test]
fn a_contact_kept_elsewhere_should_show_after_the_poll(cx: &mut TestAppContext) {
    let app = open(cx);
    app.keep(&ana());

    wait_for_the_poll(cx);

    assert_eq!(app.names(cx), ["Ana Souza"]);
}

// The list and its search.

#[gpui_kit::test]
fn the_search_should_find_a_contact_by_name(cx: &mut TestAppContext) {
    let store = store();
    let app = open_over(cx, store);
    app.keep(&ana());
    app.keep(&bruno());
    wait_for_the_poll(cx);

    app.fill(cx, "contacts-search", "lima");

    assert_eq!(app.names(cx), ["Bruno Lima"]);
}

#[gpui_kit::test]
fn the_search_should_find_a_contact_by_nickname(cx: &mut TestAppContext) {
    let app = open(cx);
    app.keep(&ana());
    app.keep(&bruno());
    wait_for_the_poll(cx);

    app.fill(cx, "contacts-search", "aninha");

    assert_eq!(app.names(cx), ["Ana Souza"]);
}

#[gpui_kit::test]
fn the_search_should_find_a_contact_by_address(cx: &mut TestAppContext) {
    let app = open(cx);
    app.keep(&ana());
    app.keep(&bruno());
    wait_for_the_poll(cx);

    app.fill(cx, "contacts-search", "trabalho.com");

    assert_eq!(app.names(cx), ["Ana Souza"]);
}

#[gpui_kit::test]
fn a_search_with_no_match_should_say_so(cx: &mut TestAppContext) {
    let app = open(cx);
    app.keep(&ana());
    wait_for_the_poll(cx);

    app.fill(cx, "contacts-search", "zzz");

    assert_eq!(
        app.label(cx, "contacts-empty").as_deref(),
        Some("Nenhum contato encontrado")
    );
}

// The card.

#[gpui_kit::test]
fn picking_a_contact_should_show_its_card(cx: &mut TestAppContext) {
    let app = open(cx);
    let id = app.keep(&ana());
    wait_for_the_poll(cx);

    app.click(cx, &row(id));

    let card = [
        "contact-card-name",
        "contact-card-nickname",
        "contact-card-email-0",
        "contact-card-email-1",
        "contact-card-phone-0",
        "contact-card-address",
        "contact-card-notes",
        "contact-card-birthday",
        "contact-card-title",
        "contact-card-organization",
    ]
    .map(|id| app.label(cx, id).unwrap_or_default());
    assert_eq!(
        card,
        [
            "Ana Souza",
            "aninha",
            "ana@example.com",
            "ana.souza@trabalho.com",
            "+55 62 99999-0000",
            "Rua 1, Goiânia",
            "Prefere WhatsApp",
            "13 de dezembro de 1990",
            "Designer",
            "Estúdio Costa",
        ]
    );
}

#[gpui_kit::test]
fn escrever_should_ask_for_a_message_to_the_contact(cx: &mut TestAppContext) {
    let app = open(cx);
    let id = app.keep(&ana());
    wait_for_the_poll(cx);
    app.click(cx, &row(id));

    app.click(cx, "contact-card-write");

    assert_eq!(*app.written.lock().expect("the lock"), ["Ana Souza <ana@example.com>"]);
}

#[gpui_kit::test]
fn escrever_should_quote_a_name_with_a_comma(cx: &mut TestAppContext) {
    let app = open(cx);
    let id = app.keep(&Contact {
        name: "Souza, Ana".into(),
        emails: vec!["ana@example.com".into()],
        ..Contact::default()
    });
    wait_for_the_poll(cx);
    app.click(cx, &row(id));

    app.click(cx, "contact-card-write");

    assert_eq!(
        *app.written.lock().expect("the lock"),
        ["\"Souza, Ana\" <ana@example.com>"]
    );
}

#[gpui_kit::test]
fn a_contact_with_no_address_should_offer_no_escrever(cx: &mut TestAppContext) {
    let app = open(cx);
    let id = app.keep(&Contact {
        name: "Sem Email".into(),
        phones: vec!["123".into()],
        ..Contact::default()
    });
    wait_for_the_poll(cx);
    app.click(cx, &row(id));

    assert!(!app.shows(cx, "contact-card-write"));
}

#[gpui_kit::test]
fn a_contact_of_a_read_only_book_should_offer_no_edit_or_delete(cx: &mut TestAppContext) {
    let store = store();
    let book = exchange_book(&store);
    let app = open_over(cx, store);
    let carla = app.store.contacts(Some(book), "").expect("the book")[0].id;

    app.click(cx, &row(carla));

    assert_eq!(
        [
            app.shows(cx, "contact-card-write"),
            app.shows(cx, "contact-card-edit"),
            app.shows(cx, "contact-card-delete"),
        ],
        [true, false, false]
    );
}

#[gpui_kit::test]
fn a_contact_of_a_writable_book_should_offer_edit_and_delete(cx: &mut TestAppContext) {
    let app = open(cx);
    let id = app.keep(&ana());
    wait_for_the_poll(cx);

    app.click(cx, &row(id));

    assert!(app.shows(cx, "contact-card-edit") && app.shows(cx, "contact-card-delete"));
}

// The form.

#[gpui_kit::test]
fn a_new_contact_should_be_kept_in_the_personal_book(cx: &mut TestAppContext) {
    let app = open(cx);
    app.click(cx, "contacts-new");
    app.fill(cx, "contact-form-first", "Ana");
    app.fill(cx, "contact-form-last", "Souza");
    app.fill(cx, "contact-form-email-0", "ana@example.com");

    app.click(cx, "contact-form-save");

    let kept = app.kept();
    assert_eq!(
        kept.iter()
            .map(|c| (c.book_id, c.contact.name.as_str(), c.contact.emails.clone()))
            .collect::<Vec<_>>(),
        [(
            app.book(BookKind::Personal).id,
            "Ana Souza",
            vec!["ana@example.com".to_owned()]
        )]
    );
}

#[gpui_kit::test]
fn a_saved_contact_should_show_in_the_list_and_its_card(cx: &mut TestAppContext) {
    let app = open(cx);
    app.click(cx, "contacts-new");
    app.fill(cx, "contact-form-first", "Ana");
    app.fill(cx, "contact-form-last", "Souza");
    app.fill(cx, "contact-form-email-0", "ana@example.com");

    app.click(cx, "contact-form-save");

    assert_eq!(
        (
            app.names(cx),
            app.label(cx, "contact-card-name"),
            app.label(cx, "contact-card-email-0")
        ),
        (
            vec!["Ana Souza".to_owned()],
            Some("Ana Souza".to_owned()),
            Some("ana@example.com".to_owned())
        )
    );
}

#[gpui_kit::test]
fn the_display_name_typed_should_win_over_first_and_last(cx: &mut TestAppContext) {
    let app = open(cx);
    app.click(cx, "contacts-new");
    app.fill(cx, "contact-form-first", "Ana");
    app.fill(cx, "contact-form-name", "Aninha da Costa");

    app.click(cx, "contact-form-save");

    assert_eq!(app.kept()[0].contact.name, "Aninha da Costa");
}

#[gpui_kit::test]
fn every_field_of_the_form_should_be_kept(cx: &mut TestAppContext) {
    let app = open(cx);
    app.click(cx, "contacts-new");
    app.fill(cx, "contact-form-first", "Ana");
    app.fill(cx, "contact-form-last", "Souza");
    app.fill(cx, "contact-form-nickname", "aninha");
    app.fill(cx, "contact-form-email-0", "ana@example.com");
    app.click(cx, "contact-form-email-add");
    app.fill(cx, "contact-form-email-1", "ana.souza@trabalho.com");
    app.click(cx, "contact-form-phone-add");
    app.fill(cx, "contact-form-phone-0", "+55 62 99999-0000");
    app.fill(cx, "contact-form-address", "Rua 1, Goiânia");
    app.fill(cx, "contact-form-birthday-day", "13");
    app.fill(cx, "contact-form-birthday-month", "12");
    app.fill(cx, "contact-form-birthday-year", "1990");
    app.scroll_down(cx, "contact-form", 600.);
    app.fill(cx, "contact-form-notes", "Prefere WhatsApp");
    app.fill(cx, "contact-form-title", "Designer");
    app.fill(cx, "contact-form-organization", "Estúdio Costa");

    app.click(cx, "contact-form-save");

    let kept = app.kept()[0].contact.clone();
    assert_eq!(
        kept,
        Contact {
            uid: kept.uid.clone(),
            ..ana()
        }
    );
}

#[gpui_kit::test]
fn a_removed_address_line_should_not_be_kept(cx: &mut TestAppContext) {
    let app = open(cx);
    app.click(cx, "contacts-new");
    app.fill(cx, "contact-form-first", "Ana");
    app.fill(cx, "contact-form-email-0", "velho@example.com");
    app.click(cx, "contact-form-email-add");
    app.fill(cx, "contact-form-email-1", "ana@example.com");

    app.click(cx, "contact-form-email-remove-0");
    app.click(cx, "contact-form-save");

    assert_eq!(app.kept()[0].contact.emails, ["ana@example.com"]);
}

#[gpui_kit::test]
fn an_empty_form_should_be_refused(cx: &mut TestAppContext) {
    let app = open(cx);
    app.click(cx, "contacts-new");

    app.click(cx, "contact-form-save");

    assert_eq!(
        (app.kept().len(), app.label(cx, "contact-form-note")),
        (
            0,
            Some(
                "Você deve inserir pelo menos um dos seguintes itens: Endereço de email, primeiro nome, último \
                 nome, nome de exibição ou organização."
                    .to_owned()
            )
        )
    );
}

#[gpui_kit::test]
fn a_half_typed_birthday_should_be_refused(cx: &mut TestAppContext) {
    let app = open(cx);
    app.click(cx, "contacts-new");
    app.fill(cx, "contact-form-first", "Ana");
    app.fill(cx, "contact-form-birthday-day", "31");
    app.fill(cx, "contact-form-birthday-month", "2");

    app.click(cx, "contact-form-save");

    assert!(app.kept().is_empty() && app.shows(cx, "contact-form-note"));
}

#[gpui_kit::test]
fn cancelar_should_close_the_form_without_keeping(cx: &mut TestAppContext) {
    let app = open(cx);
    app.click(cx, "contacts-new");
    app.fill(cx, "contact-form-first", "Ana");

    app.click(cx, "contact-form-cancel");

    assert!(app.kept().is_empty() && !app.shows(cx, "contact-form-first"));
}

#[gpui_kit::test]
fn a_new_contact_should_go_into_the_book_picked(cx: &mut TestAppContext) {
    let app = open(cx);
    let collected = app.book(BookKind::Collected).id;
    app.click(cx, &format!("contacts-book-{collected}"));
    app.click(cx, "contacts-new");
    app.fill(cx, "contact-form-email-0", "ana@example.com");

    app.click(cx, "contact-form-save");

    assert_eq!(app.kept()[0].book_id, collected);
}

#[gpui_kit::test]
fn a_new_contact_with_a_read_only_book_picked_should_go_into_the_personal_book(cx: &mut TestAppContext) {
    let store = store();
    let book = exchange_book(&store);
    let app = open_over(cx, store);
    app.click(cx, &format!("contacts-book-{book}"));
    app.click(cx, "contacts-new");
    app.fill(cx, "contact-form-email-0", "ana@example.com");

    app.click(cx, "contact-form-save");

    assert_eq!(
        app.store.contacts(None, "ana@").expect("the contacts")[0].book_id,
        app.book(BookKind::Personal).id
    );
}

#[gpui_kit::test]
fn editar_should_fill_the_form_with_the_contact(cx: &mut TestAppContext) {
    let app = open(cx);
    let id = app.keep(&ana());
    wait_for_the_poll(cx);
    app.click(cx, &row(id));

    app.click(cx, "contact-card-edit");

    assert_eq!(
        [
            "contact-form-first",
            "contact-form-last",
            "contact-form-name",
            "contact-form-email-1",
            "contact-form-birthday-year",
        ]
        .map(|id| app.value(cx, id).unwrap_or_default()),
        ["Ana", "Souza", "Ana Souza", "ana.souza@trabalho.com", "1990"]
    );
}

#[gpui_kit::test]
fn an_edited_contact_should_be_kept_changed(cx: &mut TestAppContext) {
    let app = open(cx);
    let id = app.keep(&ana());
    wait_for_the_poll(cx);
    app.click(cx, &row(id));
    app.click(cx, "contact-card-edit");
    app.fill(cx, "contact-form-name", "Ana Costa");
    app.fill(cx, "contact-form-last", "Costa");

    app.click(cx, "contact-form-save");

    let kept = app.kept();
    assert_eq!(
        (
            kept.len(),
            kept[0].id,
            kept[0].contact.name.as_str(),
            kept[0].contact.last.as_str(),
            app.label(cx, "contact-card-name")
        ),
        (1, id, "Ana Costa", "Costa", Some("Ana Costa".to_owned()))
    );
}

// Deleting.

#[gpui_kit::test]
fn excluir_should_ask_first(cx: &mut TestAppContext) {
    let app = open(cx);
    let id = app.keep(&ana());
    wait_for_the_poll(cx);
    app.click(cx, &row(id));

    app.click(cx, "contact-card-delete");

    assert_eq!(
        (app.label(cx, "contact-delete-question"), app.kept().len()),
        (Some("Tem certeza que quer excluir o contato Ana Souza?".to_owned()), 1)
    );
}

#[gpui_kit::test]
fn answering_excluir_should_delete_the_contact(cx: &mut TestAppContext) {
    let app = open(cx);
    let id = app.keep(&ana());
    wait_for_the_poll(cx);
    app.click(cx, &row(id));
    app.click(cx, "contact-card-delete");

    app.click(cx, "contact-delete-confirm");

    assert_eq!(
        (
            app.kept().len(),
            app.names(cx).len(),
            app.shows(cx, "contact-card-name")
        ),
        (0, 0, false)
    );
}

#[gpui_kit::test]
fn cancelling_the_question_should_keep_the_contact(cx: &mut TestAppContext) {
    let app = open(cx);
    let id = app.keep(&ana());
    wait_for_the_poll(cx);
    app.click(cx, &row(id));
    app.click(cx, "contact-card-delete");

    app.click(cx, "contact-delete-cancel");

    assert_eq!((app.kept().len(), app.shows(cx, "contact-delete-question")), (1, false));
}
