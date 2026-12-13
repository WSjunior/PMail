//! The account: an env-style file, `$XDG_CONFIG_HOME/pmail/exchange.env`, that names the EWS address and either
//! holds the credentials or a `SECRETS_COMMAND` whose output (env lines too) does, so a password manager keeps them:
//!
//! ```text
//! EWS_URL=https://mail.example.com/EWS/Exchange.asmx
//! SECRETS_COMMAND=gopass cat mail/exchange.env
//! ```
//!
//! Each credential key is read as written or with an `EXCHANGE_` prefix, the file first. Older versions kept the
//! account this way: the app keeps its accounts in its profile and moves such a file there once, and this crate's
//! live tests read one.

use std::collections::HashMap;
use std::hash::BuildHasher;
use std::process::{Command, Stdio};

use crate::Error;

/// What the transport signs in with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub url: String,
    pub username: String,
    pub password: String,
    /// NTLM's domain: what precedes `\` in the user name, else empty, which the server resolves.
    pub domain: String,
}

impl Account {
    /// The account at `url` signing in as `user`, `DOMAIN\user` (split into the domain and the user) or `user`.
    #[must_use]
    pub fn new(url: &str, user: &str, password: &str) -> Self {
        let (domain, username) = user.split_once('\\').unwrap_or(("", user));
        Self {
            url: url.to_owned(),
            username: username.to_owned(),
            password: password.to_owned(),
            domain: domain.to_owned(),
        }
    }

    /// The sign-in user as the server takes it whole: `DOMAIN\user`, or `user` without a domain.
    #[must_use]
    pub fn user(&self) -> String {
        if self.domain.is_empty() {
            self.username.clone()
        } else {
            format!("{}\\{}", self.domain, self.username)
        }
    }
}

/// `KEY=VALUE` lines; blank lines, `#` comments and an `export ` prefix are skipped, and one pair of matching
/// quotes around a value is removed.
#[must_use]
pub fn parse_env(text: &str) -> HashMap<String, String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .filter_map(|line| line.strip_prefix("export ").unwrap_or(line).split_once('='))
        .map(|(key, value)| (key.trim().to_owned(), unquote(value.trim()).to_owned()))
        .collect()
}

fn unquote(value: &str) -> &str {
    ['"', '\'']
        .iter()
        .find_map(|q| value.strip_prefix(*q).and_then(|v| v.strip_suffix(*q)))
        .unwrap_or(value)
}

/// The account from the file's values and the secrets command's.
///
/// # Errors
/// [`Error::Config`] naming the first key neither has.
pub fn account<S: BuildHasher>(
    file: &HashMap<String, String, S>,
    secrets: &HashMap<String, String, S>,
) -> Result<Account, Error> {
    let read = |key: &str| {
        let prefixed = format!("EXCHANGE_{key}");
        [file, secrets]
            .into_iter()
            .find_map(|values| values.get(key).or_else(|| values.get(&prefixed)))
            .filter(|value| !value.is_empty())
            .cloned()
            .ok_or_else(|| Error::Config(format!("falta {key} na conta")))
    };
    let url = file
        .get("EWS_URL")
        .filter(|v| !v.is_empty())
        .cloned()
        .ok_or_else(|| Error::Config("falta EWS_URL na conta".into()))?;
    Ok(Account::new(&url, &read("USERNAME")?, &read("PASSWORD")?))
}

/// Reads the account file at `path` and runs its secrets command, whose output stays in memory.
///
/// # Errors
/// [`Error::Unconfigured`] when there is no file; [`Error::Config`] when it is unreadable, the command fails, or a key is missing.
pub fn read(path: &std::path::Path) -> Result<Account, Error> {
    let text = std::fs::read_to_string(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => Error::Unconfigured(path.display().to_string()),
        _ => Error::Config(format!("não li {}: {e}", path.display())),
    })?;
    let file = parse_env(&text);
    let secrets = match file.get("SECRETS_COMMAND").filter(|c| !c.is_empty()) {
        Some(command) => parse_env(&run(command)?),
        None => HashMap::new(),
    };
    account(&file, &secrets)
}

/// The command's standard output; its stderr goes to the helper's, never into a reply.
fn run(command: &str) -> Result<String, Error> {
    let output = Command::new("sh")
        .args(["-c", command])
        .stdin(Stdio::null())
        .stderr(Stdio::inherit())
        .output()
        .map_err(|e| Error::Config(format!("SECRETS_COMMAND não rodou: {e}")))?;
    if !output.status.success() {
        return Err(Error::Config(format!("SECRETS_COMMAND terminou com {}", output.status)));
    }
    String::from_utf8(output.stdout).map_err(|_| Error::Config("SECRETS_COMMAND não escreveu UTF-8".into()))
}
