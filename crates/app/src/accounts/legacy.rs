//! The one-time move of what PMail kept before the profile existed: the Exchange account in `exchange.env`, the
//! Google account in `google.json` with its token in the system keyring, and the settings in `settings.json`, all in
//! `~/.config/pmail`. Each one moved is then removed, so the profile is the only place left.

use std::path::Path;

use pmail_store::logins::host;
use pmail_store::{Account, Kind, NewAccount, Server, Store};
use serde::Deserialize;

use crate::prefs::{self, Prefs};

/// The keyring service older versions kept the Google refresh token under, one entry per address.
const KEYRING_SERVICE: &str = "PMail Google";

/// The settings file as it was: the first account's identity mixed with the app's settings.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Settings {
    name: String,
    full_name: String,
    email: String,
    signature: String,
    check_on: Option<bool>,
    minutes: Option<u32>,
    delete_now: bool,
    sign_replies: Option<bool>,
    sign_forwards: bool,
    auto_read: Option<bool>,
    read_delay: bool,
    read_seconds: Option<u32>,
    confirm_send: Option<bool>,
}

/// The Google account as `google.json` kept it, without its token.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct KeptGoogle {
    email: String,
    /// The person's name, as the account setup took it.
    #[serde(default)]
    name: String,
}

/// The Google account the file at `path` keeps; none when there is no file.
fn read_google(path: &Path) -> Result<Option<KeptGoogle>, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text)
            .map(Some)
            .map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("não li {}: {e}", path.display())),
    }
}

fn keyring_entry(email: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(KEYRING_SERVICE, email).map_err(|e| format!("chaveiro do sistema: {e}"))
}

/// The Google account `google.json` in `folder` keeps, with its refresh token from the system keyring.
fn google(folder: &Path) -> Result<Option<Google>, String> {
    let Some(kept) = read_google(&folder.join("google.json"))? else {
        return Ok(None);
    };
    match keyring_entry(&kept.email)?.get_password() {
        Ok(refresh) => Ok(Some(Google {
            email: kept.email,
            name: kept.name,
            refresh,
        })),
        Err(keyring::Error::NoEntry) => Err(format!("o token de {} não está mais no chaveiro", kept.email)),
        Err(e) => Err(format!("chaveiro do sistema: {e}")),
    }
}

/// Forgets the Google token older versions kept in the system keyring.
fn forget_token(email: &str) -> Result<(), String> {
    match keyring_entry(email)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(format!("chaveiro do sistema: {e}")),
    }
}

/// Moves what the older files keep into `store`; what fails says so on stderr and stays where it was, for the next
/// run.
pub(super) fn migrate(store: &Store) {
    let Some(folder) = pmail_google::oauth::config_dir() else {
        return;
    };
    let exchange = if folder.join("exchange.env").is_file() {
        pmail_ews::config::read(&folder.join("exchange.env"))
            .map(|a| {
                Some(Exchange {
                    username: a.user(),
                    url: a.url,
                    password: a.password,
                })
            })
            .map_err(|e| e.to_string())
    } else {
        Ok(None)
    };
    if let Err(error) = &exchange {
        eprintln!("pmail: a conta Exchange antiga não foi lida ({error})");
    }
    let google = google(&folder);
    if let Err(error) = &google {
        eprintln!("pmail: a conta Google antiga não foi lida ({error})");
    }
    let moved = move_into(store, &folder, exchange, google);
    if let Err(error) = moved {
        eprintln!("pmail: as contas antigas não foram levadas para o perfil ({error})");
    }
}

/// The Exchange account as `exchange.env` and its secrets command gave it.
pub(super) struct Exchange {
    pub url: String,
    /// `DOMAIN\user` or `user`.
    pub username: String,
    pub password: String,
}

/// The Google account as `google.json` and the keyring gave it.
pub(super) struct Google {
    pub email: String,
    /// The person's name.
    pub name: String,
    pub refresh: String,
}

/// The settings file as read: none when there is no file, `Err` when it is there but cannot be read or parsed.
fn read_settings(path: &Path) -> Result<Option<Settings>, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text)
            .map(Some)
            .map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("não li {}: {e}", path.display())),
    }
}

/// Moves the accounts read and the settings in `folder` into `store`, then removes the files moved. An account is
/// `Err` when its old file is there but could not be read.
///
/// Each account goes in with its password or token and the identity the settings kept, in one transaction, and only
/// then is its old file removed; the settings file goes last, once it was read whole and no old account is left
/// behind, since it holds the identity of an account still to move.
pub(super) fn move_into(
    store: &Store,
    folder: &Path,
    exchange: Result<Option<Exchange>, String>,
    google: Result<Option<Google>, String>,
) -> Result<(), pmail_store::Error> {
    let settings_file = folder.join("settings.json");
    let settings = read_settings(&settings_file);
    if let Err(error) = &settings {
        eprintln!("pmail: as configurações antigas não foram lidas ({error})");
    }
    let settings_ref = settings.as_ref().ok().and_then(Option::as_ref);
    let kept = store.accounts()?;
    let mut pending = exchange.is_err() || google.is_err();
    // The old settings named the first account: Exchange when there was one, also when an earlier run moved it.
    let google_first = matches!(exchange, Ok(None)) && !kept.iter().any(|a| a.kind() == Kind::Exchange);
    if let Ok(Some(exchange)) = exchange {
        if move_exchange(store, &kept, &exchange, settings_ref)? {
            remove(&folder.join("exchange.env"));
        } else {
            pending = true;
        }
    }
    if let Ok(Some(google)) = google {
        if move_google(store, &kept, &google, settings_ref, google_first)? {
            if let Err(error) = forget_token(&google.email) {
                eprintln!("pmail: o token antigo do Google não saiu do chaveiro ({error})");
            }
            remove(&folder.join("google.json"));
        } else {
            pending = true;
        }
    }
    if let Ok(Some(s)) = &settings {
        if store.pref(prefs::KEY)?.is_none() {
            let defaults = Prefs::default();
            let prefs = Prefs {
                auto_read: s.auto_read.unwrap_or(defaults.auto_read),
                read_delay: s.read_delay,
                read_seconds: s.read_seconds.unwrap_or(defaults.read_seconds),
                confirm_send: s.confirm_send.unwrap_or(defaults.confirm_send),
                ..defaults
            };
            store.set_pref(prefs::KEY, &prefs.render())?;
        }
        if !pending {
            remove(&settings_file);
        }
    }
    Ok(())
}

/// Puts the Exchange account in the profile, unless one with its server and user is there; whether its password is
/// kept now, so its file can go.
fn move_exchange(
    store: &Store,
    kept: &[Account],
    exchange: &Exchange,
    settings: Option<&Settings>,
) -> Result<bool, pmail_store::Error> {
    let server = Server::Exchange {
        url: exchange.url.clone(),
        username: exchange.username.clone(),
    };
    let email = settings
        .map(|s| s.email.trim().to_owned())
        .filter(|e| !e.is_empty())
        .unwrap_or_else(|| address_of(&exchange.username, &exchange.url));
    let logins = server.logins(&email);
    if kept.iter().any(|a| a.server == server) {
        fill(store, &logins, &exchange.password)?;
    } else {
        let name = settings
            .map(|s| s.name.trim().to_owned())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| email.clone());
        let full_name = settings.map_or_else(String::new, |s| s.full_name.clone());
        store.add_account_with(
            &NewAccount {
                name,
                full_name,
                email,
                server,
            },
            |account| carry(account, settings),
            &secrets(&logins, &exchange.password),
        )?;
    }
    stored(store, &logins)
}

/// Puts the Google account in the profile, unless one with its address is there, carrying the settings when they
/// named it (`first`); whether its token is kept now, so its file and keyring entry can go.
fn move_google(
    store: &Store,
    kept: &[Account],
    google: &Google,
    settings: Option<&Settings>,
    first: bool,
) -> Result<bool, pmail_store::Error> {
    let logins = Server::Google.logins(&google.email);
    if kept
        .iter()
        .any(|a| a.server == Server::Google && a.email.eq_ignore_ascii_case(&google.email))
    {
        fill(store, &logins, &google.refresh)?;
    } else {
        let full_name = if google.name.trim().is_empty() {
            settings.map_or_else(String::new, |s| s.full_name.clone())
        } else {
            google.name.clone()
        };
        store.add_account_with(
            &NewAccount {
                name: google.email.clone(),
                full_name,
                email: google.email.clone(),
                server: Server::Google,
            },
            |account| carry(account, settings.filter(|_| first)),
            &secrets(&logins, &google.refresh),
        )?;
    }
    stored(store, &logins)
}

/// Each login with the one secret, as [`Store::add_account_with`] takes them.
fn secrets(logins: &[(String, String)], secret: &str) -> Vec<(String, String, String)> {
    logins
        .iter()
        .map(|(origin, username)| (origin.clone(), username.clone(), secret.to_owned()))
        .collect()
}

/// Keeps `secret` under the logins that have none: what an earlier run left when it stopped between an account and
/// its password.
fn fill(store: &Store, logins: &[(String, String)], secret: &str) -> Result<(), pmail_store::Error> {
    for (origin, username) in logins {
        if store.password(origin, username)?.is_none() {
            store.set_password(origin, username, secret)?;
        }
    }
    Ok(())
}

/// Whether every one of `logins` has its secret in the store.
fn stored(store: &Store, logins: &[(String, String)]) -> Result<bool, pmail_store::Error> {
    for (origin, username) in logins {
        if store.password(origin, username)?.is_none() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Gives the account the identity and checks the old settings kept, if they name it.
fn carry(account: &mut Account, settings: Option<&Settings>) {
    let Some(s) = settings else {
        return;
    };
    s.signature.clone_into(&mut account.signature);
    account.check_new = s.check_on.unwrap_or(account.check_new);
    account.check_minutes = s.minutes.filter(|m| *m > 0).unwrap_or(account.check_minutes);
    account.delete_now = s.delete_now;
    account.sign_replies = s.sign_replies.unwrap_or(account.sign_replies);
    account.sign_forwards = s.sign_forwards;
}

/// The address of an Exchange user the file did not name: the user at the server's domain, without its first label
/// (`junior` at `mail.example.com` is `junior@example.com`).
fn address_of(username: &str, url: &str) -> String {
    let user = username.rsplit('\\').next().unwrap_or(username);
    if user.contains('@') {
        return user.to_owned();
    }
    let server = host(url);
    let domain = server.split_once('.').map_or(server, |(_, rest)| rest);
    format!("{user}@{domain}")
}

fn remove(path: &Path) {
    if let Err(error) = std::fs::remove_file(path)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        eprintln!("pmail: {} não foi apagado ({error})", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    fn exchange() -> Exchange {
        Exchange {
            url: "https://mail.example.com/EWS/Exchange.asmx".into(),
            username: "ana".into(),
            password: "segredo".into(),
        }
    }

    #[test]
    fn the_exchange_account_moves_in_with_its_password() {
        let store = Store::in_memory().unwrap();
        let folder = scratch();

        move_into(&store, folder.path(), Ok(Some(exchange())), Ok(None)).unwrap();

        assert_eq!(
            store.password("ews://mail.example.com", "ana").unwrap().as_deref(),
            Some("segredo")
        );
    }

    #[test]
    fn the_exchange_address_comes_from_the_server_without_settings() {
        let store = Store::in_memory().unwrap();
        let folder = scratch();

        move_into(&store, folder.path(), Ok(Some(exchange())), Ok(None)).unwrap();

        assert_eq!(store.accounts().unwrap()[0].email, "ana@example.com");
    }

    #[test]
    fn the_old_settings_name_the_first_account() {
        let store = Store::in_memory().unwrap();
        let folder = scratch();
        std::fs::write(
            folder.path().join("settings.json"),
            r#"{"name":"Trabalho","fullName":"Ana Lima","signature":"Ana","minutes":3}"#,
        )
        .unwrap();

        move_into(&store, folder.path(), Ok(Some(exchange())), Ok(None)).unwrap();

        let account = &store.accounts().unwrap()[0];
        assert_eq!(
            (
                account.name.as_str(),
                account.full_name.as_str(),
                account.signature.as_str(),
                account.check_minutes
            ),
            ("Trabalho", "Ana Lima", "Ana", 3)
        );
    }

    #[test]
    fn the_app_settings_move_into_the_prefs() {
        let store = Store::in_memory().unwrap();
        let folder = scratch();
        std::fs::write(folder.path().join("settings.json"), r#"{"confirmSend":false}"#).unwrap();

        move_into(&store, folder.path(), Ok(None), Ok(None)).unwrap();

        assert!(!Prefs::parse(store.pref(prefs::KEY).unwrap().as_deref()).confirm_send);
    }

    #[test]
    fn the_files_moved_are_removed() {
        let store = Store::in_memory().unwrap();
        let folder = scratch();
        std::fs::write(folder.path().join("settings.json"), "{}").unwrap();
        std::fs::write(folder.path().join("exchange.env"), "EWS_URL=x").unwrap();

        move_into(&store, folder.path(), Ok(Some(exchange())), Ok(None)).unwrap();

        assert!(!folder.path().join("settings.json").exists() && !folder.path().join("exchange.env").exists());
    }

    #[test]
    fn an_account_already_in_the_profile_is_not_added_again() {
        let store = Store::in_memory().unwrap();
        let folder = scratch();

        move_into(&store, folder.path(), Ok(Some(exchange())), Ok(None)).unwrap();
        move_into(&store, folder.path(), Ok(Some(exchange())), Ok(None)).unwrap();

        assert_eq!(store.accounts().unwrap().len(), 1);
    }

    #[test]
    fn the_settings_stay_while_an_old_account_could_not_be_read() {
        let store = Store::in_memory().unwrap();
        let folder = scratch();
        std::fs::write(folder.path().join("settings.json"), r#"{"name":"Trabalho"}"#).unwrap();

        move_into(&store, folder.path(), Err("sem senha".into()), Ok(None)).unwrap();

        assert!(folder.path().join("settings.json").exists());
    }

    #[test]
    fn broken_settings_are_left_where_they_are() {
        let store = Store::in_memory().unwrap();
        let folder = scratch();
        std::fs::write(folder.path().join("settings.json"), "{").unwrap();

        move_into(&store, folder.path(), Ok(Some(exchange())), Ok(None)).unwrap();

        assert!(folder.path().join("settings.json").exists());
    }

    #[test]
    fn an_account_kept_without_its_password_gets_it_before_the_file_goes() {
        let store = Store::in_memory().unwrap();
        let folder = scratch();
        let old = exchange();
        // What an earlier run left when it stopped between the account and its password.
        store
            .add_account(&NewAccount {
                name: "ana@example.com".into(),
                full_name: String::new(),
                email: "ana@example.com".into(),
                server: Server::Exchange {
                    url: old.url.clone(),
                    username: old.username.clone(),
                },
            })
            .unwrap();
        std::fs::write(folder.path().join("exchange.env"), "EWS_URL=x").unwrap();

        move_into(&store, folder.path(), Ok(Some(old)), Ok(None)).unwrap();

        assert_eq!(
            store.password("ews://mail.example.com", "ana").unwrap().as_deref(),
            Some("segredo")
        );
    }

    #[test]
    fn another_user_on_the_same_server_is_another_account() {
        let store = Store::in_memory().unwrap();
        let folder = scratch();
        move_into(&store, folder.path(), Ok(Some(exchange())), Ok(None)).unwrap();
        let bia = Exchange {
            username: "bia".into(),
            ..exchange()
        };

        move_into(&store, folder.path(), Ok(Some(bia)), Ok(None)).unwrap();

        assert_eq!(store.accounts().unwrap().len(), 2);
    }

    #[test]
    fn the_kept_google_address_and_name_are_read() {
        let folder = scratch();
        let path = folder.path().join("google.json");
        std::fs::write(&path, r#"{"email":"ana@gmail.com","name":"Ana Souza"}"#).unwrap();

        assert_eq!(
            read_google(&path).unwrap(),
            Some(KeptGoogle {
                email: "ana@gmail.com".into(),
                name: "Ana Souza".into()
            })
        );
    }

    #[test]
    fn no_google_file_is_no_google_account() {
        let folder = scratch();

        assert_eq!(read_google(&folder.path().join("google.json")).unwrap(), None);
    }

    #[test]
    fn a_broken_google_file_is_an_error() {
        let folder = scratch();
        let path = folder.path().join("google.json");
        std::fs::write(&path, "{").unwrap();

        assert!(read_google(&path).is_err());
    }

    #[test]
    fn a_domain_user_keeps_its_domain() {
        assert_eq!(
            address_of("CORP\\ana", "https://mail.example.com/EWS"),
            "ana@example.com"
        );
    }
}
