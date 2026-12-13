//! The account: an env-style file, `$XDG_CONFIG_HOME/pmail/exchange.env`, that names the EWS address and either
//! holds the credentials or a `SECRETS_COMMAND` whose output (env lines too) does, so a password manager keeps them:
//!
//! ```text
//! EWS_URL=https://mail.example.com/EWS/Exchange.asmx
//! SECRETS_COMMAND=gopass cat mail/exchange.env
//! ```
//!
//! Each credential key is read as written or with an `EXCHANGE_` prefix, the file first.

use std::collections::HashMap;
use std::hash::BuildHasher;
use std::path::PathBuf;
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
    let user = read("USERNAME")?;
    let password = read("PASSWORD")?;
    let (domain, username) = user
        .split_once('\\')
        .map_or_else(|| (String::new(), user.clone()), |(d, u)| (d.to_owned(), u.to_owned()));
    Ok(Account {
        url,
        username,
        password,
        domain,
    })
}

/// The account file's path: `$PMAIL_CONFIG`, else `exchange.env` under `$XDG_CONFIG_HOME/pmail` or `~/.config/pmail`.
#[must_use]
pub fn path() -> Option<PathBuf> {
    let var = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    var("PMAIL_CONFIG").or_else(|| {
        var("XDG_CONFIG_HOME")
            .or_else(|| var("HOME").map(|home| home.join(".config")))
            .map(|config| config.join("pmail").join("exchange.env"))
    })
}

/// Reads the account file and runs its secrets command, whose output stays in memory.
///
/// # Errors
/// [`Error::Unconfigured`] when there is no file; [`Error::Config`] when it is unreadable, the command fails, or a key is missing.
pub fn load() -> Result<Account, Error> {
    let path = path().ok_or_else(|| Error::Config("sem HOME para achar a conta".into()))?;
    let text = std::fs::read_to_string(&path).map_err(|e| match e.kind() {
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
