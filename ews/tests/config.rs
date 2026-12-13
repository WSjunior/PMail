//! The account file and the secrets it may fetch from a password manager.

use std::collections::HashMap;

use pmail_ews::Error;
use pmail_ews::config::{self, Account};

fn env(text: &str) -> HashMap<String, String> {
    config::parse_env(text)
}

#[test]
fn env_text_reads_keys_values_quotes_comments_and_export() {
    let values = env(
        "# account\nEWS_URL=https://mail.example.com/EWS/Exchange.asmx\nexport USERNAME=\"ana\"\n\nPASSWORD='p=ss'\n",
    );
    assert_eq!(values["EWS_URL"], "https://mail.example.com/EWS/Exchange.asmx");
    assert_eq!(values["USERNAME"], "ana");
    assert_eq!(values["PASSWORD"], "p=ss");
    assert_eq!(values.len(), 3);
}

#[test]
fn account_takes_everything_from_the_file() {
    let file = env("EWS_URL=https://x/EWS/Exchange.asmx\nUSERNAME=ana\nPASSWORD=secret\n");
    let account = config::account(&file, &HashMap::new()).unwrap();
    assert_eq!(
        account,
        Account {
            url: "https://x/EWS/Exchange.asmx".into(),
            username: "ana".into(),
            password: "secret".into(),
            domain: String::new(),
        }
    );
}

#[test]
fn account_fills_credentials_from_the_secrets_with_the_exchange_prefix() {
    let file = env("EWS_URL=https://x/EWS/Exchange.asmx\n");
    let secrets = env("EXCHANGE_USERNAME=ana\nEXCHANGE_PASSWORD=secret\nEXCHANGE_URL=https://admin/powershell\n");
    let account = config::account(&file, &secrets).unwrap();
    assert_eq!(account.url, "https://x/EWS/Exchange.asmx");
    assert_eq!(account.username, "ana");
    assert_eq!(account.password, "secret");
}

#[test]
fn a_domain_before_a_backslash_is_split_from_the_user() {
    let file = env("EWS_URL=https://x/EWS/Exchange.asmx\nUSERNAME=CORP\\ana\nPASSWORD=secret\n");
    let account = config::account(&file, &HashMap::new()).unwrap();
    assert_eq!((account.domain.as_str(), account.username.as_str()), ("CORP", "ana"));
}

#[test]
fn a_missing_password_names_the_key_and_never_a_value() {
    let file = env("EWS_URL=https://x/EWS/Exchange.asmx\nUSERNAME=ana\n");
    let error = config::account(&file, &HashMap::new()).unwrap_err();
    assert!(matches!(error, Error::Config(ref m) if m.contains("PASSWORD") && !m.contains("ana")));
}

fn form(url: &str, username: &str, password: &str) -> config::Form {
    config::Form {
        url: url.into(),
        username: username.into(),
        password: password.into(),
    }
}

const URL: &str = "https://mail.example.com/EWS/Exchange.asmx";

#[test]
fn a_saved_password_reads_back_as_the_same_account() {
    let settings = config::settle(form(URL, "CORP\\ana", "p'a\"ss = #1"), &HashMap::new()).unwrap();
    let file = env(&config::render(&settings).unwrap());
    let account = config::account(&file, &HashMap::new()).unwrap();
    assert_eq!(
        account,
        Account {
            url: URL.into(),
            username: "ana".into(),
            password: "p'a\"ss = #1".into(),
            domain: "CORP".into(),
        }
    );
}

#[test]
fn an_empty_password_keeps_a_saved_secrets_command() {
    let current = env(&format!(
        "EWS_URL={URL}\nSECRETS_COMMAND=gopass cat mail/exchange.env\n"
    ));
    let settings = config::settle(form(URL, "ana", ""), &current).unwrap();
    let file = env(&config::render(&settings).unwrap());
    assert_eq!(file["SECRETS_COMMAND"], "gopass cat mail/exchange.env");
}

#[test]
fn a_typed_password_takes_the_place_of_a_secrets_command() {
    let current = env(&format!(
        "EWS_URL={URL}\nSECRETS_COMMAND=gopass cat mail/exchange.env\n"
    ));
    let settings = config::settle(form(URL, "ana", "new"), &current).unwrap();
    let file = env(&config::render(&settings).unwrap());
    assert!(!file.contains_key("SECRETS_COMMAND"));
}

#[test]
fn an_empty_password_keeps_the_saved_one() {
    let current = env(&format!(
        "EWS_URL={URL}\nEXCHANGE_USERNAME=ana\nEXCHANGE_PASSWORD=old\n"
    ));
    let settings = config::settle(form(URL, "ana", ""), &current).unwrap();
    let file = env(&config::render(&settings).unwrap());
    assert_eq!(file["EXCHANGE_PASSWORD"], "old");
}

#[test]
fn an_account_with_no_password_and_no_command_is_refused() {
    assert!(matches!(
        config::settle(form(URL, "ana", ""), &HashMap::new()),
        Err(Error::Config(_))
    ));
}

#[test]
fn a_server_address_that_is_not_https_is_refused() {
    assert!(matches!(
        config::settle(
            form("http://mail.example.com/EWS/Exchange.asmx", "ana", "x"),
            &HashMap::new()
        ),
        Err(Error::Config(_))
    ));
}

#[test]
fn a_value_with_a_line_break_is_refused() {
    assert!(matches!(
        config::settle(form(URL, "ana", "x\nEWS_URL=https://evil"), &HashMap::new()),
        Err(Error::Config(_))
    ));
}

#[test]
fn the_shown_account_never_carries_the_password() {
    let current = env(&format!(
        "EWS_URL={URL}\nEXCHANGE_USERNAME=ana\nEXCHANGE_PASSWORD=secret\n"
    ));
    let shown = config::shown(&current, &HashMap::new());
    assert_eq!(shown.username, "ana");
    assert!(shown.has_password);
    assert!(!format!("{shown:?}").contains("secret"));
}

#[test]
fn the_shown_account_takes_the_user_its_secrets_command_prints() {
    let current = env(&format!(
        "EWS_URL={URL}\nSECRETS_COMMAND=gopass cat mail/exchange.env\n"
    ));
    let secrets = env("USERNAME=CORP\\ana\nPASSWORD=secret\n");
    let shown = config::shown(&current, &secrets);
    assert_eq!(shown.username, "CORP\\ana");
}

#[test]
fn a_secrets_command_counts_as_a_saved_password() {
    let current = env(&format!(
        "EWS_URL={URL}\nSECRETS_COMMAND=gopass cat mail/exchange.env\n"
    ));
    assert!(config::shown(&current, &HashMap::new()).has_password);
}
