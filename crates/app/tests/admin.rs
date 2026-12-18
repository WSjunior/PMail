//! Administração: the rail's screen over the sample organization, its sections, the cards, the forms that make and
//! change mailboxes, groups, contacts and users, the pickers that add members and delegates, and the questions
//! before what cannot be undone.

mod common;

use gpui_kit::TestAppContext;
use pmail_app::organization::{MailboxKind, Organization as _, SAMPLE_PASSWORD};

const CARLA: &str = "CN=Carla Dias,OU=Pessoas,DC=exemplo,DC=local";
const ANA: &str = "CN=Ana Souza,OU=Pessoas,DC=exemplo,DC=local";
const ME: &str = "CN=Você Admin,OU=Pessoas,DC=exemplo,DC=local";

/// The window with the sample organization administered, on the Administração screen.
fn admin(cx: &mut TestAppContext) -> common::Harness {
    let app = common::open_administered(cx);
    app.click(cx, "rail-admin");
    app
}

/// Opens a section, then picks the row of `id` in it.
fn pick(app: &common::Harness, cx: &mut TestAppContext, section: &str, id: &str) {
    app.click(cx, &format!("admin-section-{section}"));
    app.click(cx, &format!("admin-row-{id}"));
}

/// Replaces what the field `id` holds with `text`.
fn fill(app: &common::Harness, cx: &mut TestAppContext, id: &str, text: &str) {
    app.click(cx, id);
    app.press(cx, "ctrl-a");
    app.press(cx, "backspace");
    app.type_text(cx, text);
}

// The rail.

#[gpui_kit::test]
fn the_rail_should_offer_administration_only_when_an_organization_is_set_up(cx: &mut TestAppContext) {
    let plain = common::open(cx);
    let administered = common::open_administered(cx);

    assert_eq!(
        (plain.shows(cx, "rail-admin"), administered.shows(cx, "rail-admin")),
        (false, true)
    );
}

#[gpui_kit::test]
fn the_screen_should_open_on_the_mailboxes(cx: &mut TestAppContext) {
    let app = admin(cx);

    assert_eq!(
        (app.label(cx, "admin-title"), app.label(cx, "admin-count")),
        (Some("Caixas de correio".to_owned()), Some("6 caixas".to_owned()))
    );
}

#[gpui_kit::test]
fn the_search_should_keep_the_mailboxes_that_match(cx: &mut TestAppContext) {
    let app = admin(cx);

    app.click(cx, "admin-search");
    app.type_text(cx, "finan");

    assert_eq!(
        (app.label(cx, "admin-count"), app.shows(cx, "admin-row-m-fin")),
        (Some("1 caixa".to_owned()), true)
    );
}

// Groups.

#[gpui_kit::test]
fn a_group_should_show_its_members(cx: &mut TestAppContext) {
    let app = admin(cx);

    pick(&app, cx, "groups", "g-vendas");

    assert_eq!(
        (
            app.label(cx, "admin-member-0-name"),
            app.label(cx, "admin-member-1-name")
        ),
        (Some("Ana Souza".to_owned()), Some("Carla Dias".to_owned()))
    );
}

#[gpui_kit::test]
fn the_picker_should_add_who_it_found_to_the_group(cx: &mut TestAppContext) {
    let app = admin(cx);
    pick(&app, cx, "groups", "g-vendas");

    app.click(cx, "admin-member-add");
    app.type_text(cx, "bru");
    app.click(cx, "admin-picker-0");

    assert!(
        app.organizations
            .sample()
            .member_ids("g-vendas")
            .contains(&"m-bruno".to_owned())
    );
}

#[gpui_kit::test]
fn the_cross_beside_a_member_should_take_them_out_of_the_group(cx: &mut TestAppContext) {
    let app = admin(cx);
    pick(&app, cx, "groups", "g-vendas");

    app.click(cx, "admin-member-remove-0");

    assert_eq!(app.organizations.sample().member_ids("g-vendas"), ["m-carla"]);
}

#[gpui_kit::test]
fn a_new_group_should_be_made_and_shown(cx: &mut TestAppContext) {
    let app = admin(cx);
    app.click(cx, "admin-section-groups");

    app.click(cx, "admin-new");
    fill(&app, cx, "admin-form-name", "Suporte");
    app.click(cx, "admin-form-save");

    let made = app
        .organizations
        .sample()
        .kept_groups()
        .into_iter()
        .find(|g| g.name == "Suporte")
        .expect("the group was made");
    assert_eq!(
        (made.address.as_str(), app.label(cx, "admin-card-name")),
        ("suporte@exemplo.com.br", Some("Suporte".to_owned()))
    );
}

#[gpui_kit::test]
fn a_group_without_a_name_should_not_be_made(cx: &mut TestAppContext) {
    let app = admin(cx);
    app.click(cx, "admin-section-groups");

    app.click(cx, "admin-new");
    app.click(cx, "admin-form-save");

    assert_eq!(
        (
            app.label(cx, "admin-form-note"),
            app.organizations.sample().kept_groups().len()
        ),
        (Some("Dê um nome ao grupo.".to_owned()), 2)
    );
}

#[gpui_kit::test]
fn editing_a_group_should_change_who_may_join(cx: &mut TestAppContext) {
    let app = admin(cx);
    pick(&app, cx, "groups", "g-todos");

    app.click(cx, "admin-edit");
    app.click(cx, "admin-form-join-Open");
    app.click(cx, "admin-form-save");

    let todos = app
        .organizations
        .sample()
        .kept_groups()
        .into_iter()
        .find(|g| g.id == "g-todos")
        .expect("the group");
    assert_eq!(todos.join, pmail_app::organization::Restriction::Open);
}

#[gpui_kit::test]
fn deleting_a_group_should_ask_first(cx: &mut TestAppContext) {
    let app = admin(cx);
    pick(&app, cx, "groups", "g-todos");

    app.click(cx, "admin-delete");

    assert_eq!(
        (
            app.shows(cx, "admin-question-text"),
            app.organizations.sample().kept_groups().len()
        ),
        (true, 2)
    );
}

#[gpui_kit::test]
fn answering_the_question_should_delete_the_group(cx: &mut TestAppContext) {
    let app = admin(cx);
    pick(&app, cx, "groups", "g-todos");

    app.click(cx, "admin-delete");
    app.click(cx, "admin-question-confirm");

    let left: Vec<String> = app
        .organizations
        .sample()
        .kept_groups()
        .into_iter()
        .map(|g| g.id)
        .collect();
    assert_eq!(
        (left, app.label(cx, "admin-note")),
        (vec!["g-vendas".to_owned()], Some("Grupo excluído.".to_owned()))
    );
}

// Mailboxes.

#[gpui_kit::test]
fn a_shared_mailbox_should_list_who_has_full_access(cx: &mut TestAppContext) {
    let app = admin(cx);

    app.click(cx, "admin-row-m-fin");

    assert_eq!(app.label(cx, "admin-access-full-0-name").as_deref(), Some("bruno.lima"));
}

#[gpui_kit::test]
fn the_cross_beside_a_delegate_should_take_the_right_away(cx: &mut TestAppContext) {
    let app = admin(cx);
    app.click(cx, "admin-row-m-fin");

    app.click(cx, "admin-access-full-remove-0");

    assert_eq!(
        app.organizations.sample().kept_access("m-fin").full,
        Vec::<String>::new()
    );
}

#[gpui_kit::test]
fn the_picker_should_give_send_as_by_address(cx: &mut TestAppContext) {
    let app = admin(cx);
    app.click(cx, "admin-row-m-fin");

    app.click(cx, "admin-access-sendas-add");
    app.type_text(cx, "ana");
    app.click(cx, "admin-picker-0");

    assert_eq!(
        app.organizations.sample().kept_access("m-fin").send_as,
        ["ana.souza@exemplo.com.br"]
    );
}

#[gpui_kit::test]
fn a_shared_mailbox_should_be_made_without_an_account(cx: &mut TestAppContext) {
    let app = admin(cx);

    app.click(cx, "admin-new");
    app.click(cx, "admin-form-kind-Shared");
    let asks_logon = app.shows(cx, "admin-form-account");
    fill(&app, cx, "admin-form-display", "Suporte");
    app.click(cx, "admin-form-save");

    let made = app
        .organizations
        .sample()
        .kept_mailboxes()
        .into_iter()
        .find(|m| m.display_name == "Suporte")
        .expect("the mailbox was made");
    assert_eq!(
        (asks_logon, made.kind, app.shows(cx, "admin-secret")),
        (false, MailboxKind::Shared, false)
    );
}

#[gpui_kit::test]
fn a_persons_mailbox_should_show_its_first_password_once(cx: &mut TestAppContext) {
    let app = admin(cx);

    app.click(cx, "admin-new");
    fill(&app, cx, "admin-form-first", "Diego");
    fill(&app, cx, "admin-form-last", "Rocha");
    fill(&app, cx, "admin-form-account", "diego.rocha");
    app.click(cx, "admin-form-save");

    assert_eq!(app.label(cx, "admin-secret-password").as_deref(), Some(SAMPLE_PASSWORD));
}

#[gpui_kit::test]
fn a_persons_mailbox_without_a_logon_should_not_be_made(cx: &mut TestAppContext) {
    let app = admin(cx);

    app.click(cx, "admin-new");
    fill(&app, cx, "admin-form-display", "Diego Rocha");
    app.click(cx, "admin-form-save");

    assert_eq!(
        app.label(cx, "admin-form-note").as_deref(),
        Some("Digite o nome de logon da conta.")
    );
}

#[gpui_kit::test]
fn editing_a_mailbox_should_hide_it_from_the_lists(cx: &mut TestAppContext) {
    let app = admin(cx);
    app.click(cx, "admin-row-m-sala");

    app.click(cx, "admin-edit");
    app.click(cx, "admin-form-hidden");
    app.click(cx, "admin-form-save");

    let sala = app
        .organizations
        .sample()
        .kept_mailboxes()
        .into_iter()
        .find(|m| m.id == "m-sala")
        .expect("the mailbox");
    assert!(sala.hidden);
}

#[gpui_kit::test]
fn disabling_a_mailbox_should_keep_its_account(cx: &mut TestAppContext) {
    let app = admin(cx);
    app.click(cx, "admin-row-m-bruno");

    app.click(cx, "admin-delete");
    app.click(cx, "admin-question-confirm");

    let sample = app.organizations.sample();
    assert_eq!(
        (
            sample.kept_mailboxes().iter().any(|m| m.id == "m-bruno"),
            sample.kept_users().iter().any(|u| u.account == "bruno.lima")
        ),
        (false, true)
    );
}

#[gpui_kit::test]
fn removing_ones_own_mailbox_should_be_refused(cx: &mut TestAppContext) {
    let app = admin(cx);
    app.click(cx, "admin-row-m-voce");

    app.click(cx, "admin-delete");
    app.click(cx, "admin-question-confirm");

    assert_eq!(
        (
            app.label(cx, "admin-note"),
            app.organizations
                .sample()
                .kept_mailboxes()
                .iter()
                .any(|m| m.id == "m-voce")
        ),
        (
            Some("O PMail não remove a caixa da conta com que ele mesmo entra.".to_owned()),
            true
        )
    );
}

// Mail contacts.

#[gpui_kit::test]
fn a_contact_should_be_made_with_its_outside_address(cx: &mut TestAppContext) {
    let app = admin(cx);
    app.click(cx, "admin-section-contacts");

    app.click(cx, "admin-new");
    fill(&app, cx, "admin-form-display", "Contador");
    fill(&app, cx, "admin-form-external", "contador@escritorio.example");
    app.click(cx, "admin-form-save");

    assert!(
        app.organizations
            .sample()
            .kept_contacts()
            .iter()
            .any(|c| c.display_name == "Contador" && c.external == "contador@escritorio.example")
    );
}

#[gpui_kit::test]
fn deleting_a_contact_should_remove_it_after_the_question(cx: &mut TestAppContext) {
    let app = admin(cx);
    pick(&app, cx, "contacts", "c-fornecedor");

    app.click(cx, "admin-delete");
    app.click(cx, "admin-question-confirm");

    assert_eq!(app.organizations.sample().kept_contacts(), []);
}

// Directory users.

#[gpui_kit::test]
fn a_locked_account_should_say_so_in_the_list(cx: &mut TestAppContext) {
    let app = admin(cx);

    app.click(cx, "admin-section-users");

    assert_eq!(app.label(cx, "admin-count").as_deref(), Some("4 usuários"));
    pick(&app, cx, "users", CARLA);
    assert_eq!(app.label(cx, "admin-card-kind").as_deref(), Some("Conta bloqueada"));
}

#[gpui_kit::test]
fn desbloquear_should_unlock_the_account(cx: &mut TestAppContext) {
    let app = admin(cx);
    pick(&app, cx, "users", CARLA);

    app.click(cx, "admin-unlock");

    let carla = app.organizations.sample().user(CARLA).expect("the user");
    assert_eq!(
        (carla.locked, app.label(cx, "admin-card-kind")),
        (false, Some("Conta ativa".to_owned()))
    );
}

#[gpui_kit::test]
fn a_reset_should_show_the_new_password_and_ask_for_a_change(cx: &mut TestAppContext) {
    let app = admin(cx);
    pick(&app, cx, "users", ANA);

    app.click(cx, "admin-reset");
    app.click(cx, "admin-reset-confirm");

    let ana = app.organizations.sample().user(ANA).expect("the user");
    assert_eq!(
        (app.label(cx, "admin-secret-password"), ana.must_change),
        (Some(SAMPLE_PASSWORD.to_owned()), true)
    );
}

#[gpui_kit::test]
fn a_reset_unticked_should_not_ask_for_a_change(cx: &mut TestAppContext) {
    let app = admin(cx);
    pick(&app, cx, "users", ANA);

    app.click(cx, "admin-reset");
    app.click(cx, "admin-reset-must-change");
    app.click(cx, "admin-reset-confirm");

    assert!(!app.organizations.sample().user(ANA).expect("the user").must_change);
}

#[gpui_kit::test]
fn resetting_ones_own_password_should_be_refused(cx: &mut TestAppContext) {
    let app = admin(cx);
    pick(&app, cx, "users", ME);

    app.click(cx, "admin-reset");
    app.click(cx, "admin-reset-confirm");

    assert_eq!(
        (
            app.shows(cx, "admin-secret"),
            app.label(cx, "admin-note")
                .is_some_and(|n| n.contains("conta com que o PMail entra"))
        ),
        (false, true)
    );
}

#[gpui_kit::test]
fn desativar_should_disable_the_account_after_the_question(cx: &mut TestAppContext) {
    let app = admin(cx);
    pick(&app, cx, "users", ANA);

    app.click(cx, "admin-enable");
    app.click(cx, "admin-question-confirm");

    assert!(!app.organizations.sample().user(ANA).expect("the user").enabled);
}

#[gpui_kit::test]
fn editing_a_user_should_keep_the_new_title(cx: &mut TestAppContext) {
    let app = admin(cx);
    pick(&app, cx, "users", ANA);

    app.click(cx, "admin-edit");
    fill(&app, cx, "admin-form-title", "Diretora");
    app.click(cx, "admin-form-save");

    assert_eq!(
        app.organizations.sample().user(ANA).expect("the user").title,
        "Diretora"
    );
}

#[gpui_kit::test]
fn the_picker_should_add_the_user_to_a_directory_group(cx: &mut TestAppContext) {
    let app = admin(cx);
    pick(&app, cx, "users", ANA);

    app.click(cx, "admin-user-group-add");
    app.type_text(cx, "acesso");
    app.click(cx, "admin-picker-0");

    assert_eq!(
        app.organizations.sample().user(ANA).expect("the user").groups,
        ["CN=Acesso VPN,OU=Grupos,DC=exemplo,DC=local"]
    );
}
