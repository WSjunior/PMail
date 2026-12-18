//! Against a real organization, only reading: nothing in it changes. The `KEY=value` file `PMAIL_ADMIN_ENV` names
//! gives `CONTROLLER` (the domain controller's address) and the account's `USER` and `PASSWORD`; the rest is
//! detected, the controller's certificate trusted as found.

use pmail_admin::{Admin, Config, Login, detect};

fn login_and_controller() -> Option<(String, Login)> {
    let Ok(path) = std::env::var("PMAIL_ADMIN_ENV") else {
        eprintln!("PMAIL_ADMIN_ENV not set: skipped");
        return None;
    };
    let text = std::fs::read_to_string(path).expect("the env file");
    let get = |key: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(&format!("{key}=")))
            .unwrap_or_default()
            .to_owned()
    };
    Some((get("CONTROLLER"), Login::of(&get("USER"), &get("PASSWORD"))))
}

fn detected() -> Option<(Config, Login)> {
    let (controller, login) = login_and_controller()?;
    let certificate = detect::certificate(&controller).expect("the controller's certificate");
    let pin = if certificate.trusted {
        String::new()
    } else {
        certificate.sha256
    };
    let config = detect::detect(&controller, &pin, &login).expect("the organization");
    Some((config, login))
}

#[test]
#[ignore = "reaches a real organization"]
fn detection_finds_the_domain_and_its_exchange() {
    let Some((config, _)) = detected() else { return };
    assert!(config.ready(), "{config:?}");
}

#[test]
#[ignore = "reaches a real organization"]
fn the_organization_is_read_whole() {
    let Some((config, login)) = detected() else { return };
    let admin = Admin::new(config, login).expect("settings");
    let reach = admin.reach();
    assert_eq!(
        (reach.directory.clone(), reach.exchange.clone()),
        (Ok(()), Ok(())),
        "{reach:?}"
    );

    let groups = admin.groups().expect("groups");
    let first = groups.first().expect("a group");
    assert_eq!(admin.group(&first.id).expect("the group again").id, first.id);
    admin.members(&first.id).expect("its members");

    let mailboxes = admin.mailboxes().expect("mailboxes");
    let mine = mailboxes
        .iter()
        .find(|m| m.account.eq_ignore_ascii_case(admin.me()))
        .expect("the account's own mailbox");
    let usage = admin.usage(&mine.id).expect("its usage");
    assert!(usage.items.is_some(), "{usage:?}");
    admin.access(mine).expect("who may use it");

    admin.contacts().expect("mail contacts");
    let found = admin.recipients(admin.me()).expect("recipients");
    assert!(found.iter().any(|r| r.id == mine.id), "{found:?}");
    let domains = admin.domains().expect("domains");
    assert!(domains.iter().any(|d| d.default), "{domains:?}");
    assert_ne!(admin.databases().expect("databases"), Vec::<String>::new());

    let units = admin.units().expect("units");
    assert!(units.iter().any(|u| u.dn.starts_with("CN=Users,")), "{units:?}");
    let users = admin.users(admin.me()).expect("users");
    let me = users
        .iter()
        .find(|u| u.account.eq_ignore_ascii_case(admin.me()))
        .expect("the account's own user");
    assert_eq!(admin.user(&me.dn).expect("the user again").dn, me.dn);
    assert!(
        admin
            .signed_in()
            .expect("who is signed in")
            .eq_ignore_ascii_case(&me.account)
    );
    admin.directory_groups("").expect("directory groups");
}

#[test]
#[ignore = "reaches a real organization"]
fn the_account_signed_in_is_not_reset_here() {
    let Some((config, login)) = detected() else { return };
    let admin = Admin::new(config, login).expect("settings");
    let me = admin.users(admin.me()).expect("users").into_iter().next().expect("me");
    let refused = admin.reset_password(&me.dn, &pmail_admin::Reset::default());
    assert!(matches!(refused, Err(pmail_admin::Error::Invalid(_))), "{refused:?}");
}
