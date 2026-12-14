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

#[test]
fn a_new_account_splits_the_domain_and_gives_the_whole_user_back() {
    let account = Account::new("https://x/EWS/Exchange.asmx", "CORP\\ana", "secret");
    let plain = Account::new("https://x/EWS/Exchange.asmx", "ana", "secret");

    assert_eq!(
        (
            account.domain.as_str(),
            account.username.as_str(),
            account.user(),
            plain.user()
        ),
        ("CORP", "ana", "CORP\\ana".to_owned(), "ana".to_owned())
    );
}
