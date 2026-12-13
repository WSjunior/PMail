//! The account: an env-style file, `$XDG_CONFIG_HOME/pmail/exchange.env`, that names the EWS address and either
//! holds the credentials or a `SECRETS_COMMAND` whose output (env lines too) does, so a password manager keeps them:
//!
//! ```text
//! EWS_URL=https://mail.example.com/EWS/Exchange.asmx
//! SECRETS_COMMAND=gopass cat mail/exchange.env
//! ```
//!
//! Each credential key is read as written or with an `EXCHANGE_` prefix, the file first. The app's server
//! settings write the file through `pmail-ews account save` ([`settle`], [`render`], [`save`]).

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
    from_file(&parse_env(&text))
}

/// The account a file's values sign in with, after its secrets command.
fn from_file(file: &HashMap<String, String>) -> Result<Account, Error> {
    let secrets = match file.get("SECRETS_COMMAND").filter(|c| !c.is_empty()) {
        Some(command) => parse_env(&run(command)?),
        None => HashMap::new(),
    };
    account(file, &secrets)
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

/// The account form the app's server settings send: the password left empty keeps the saved one, or the saved
/// secrets command.
#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct Form {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
}

/// Where the password comes from.
#[derive(Clone, PartialEq, Eq)]
pub enum Secret {
    Password(String),
    Command(String),
}

/// An account ready to be written.
#[derive(Clone, PartialEq, Eq)]
pub struct Settings {
    pub url: String,
    pub username: String,
    pub secret: Secret,
}

/// What the server settings show of the saved account: never the password.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Shown {
    pub configured: bool,
    pub url: String,
    pub username: String,
    pub has_password: bool,
}

/// The form against the saved account's values.
///
/// # Errors
/// [`Error::Config`] saying what is missing or wrong.
pub fn settle<S: BuildHasher>(form: Form, current: &HashMap<String, String, S>) -> Result<Settings, Error> {
    let url = form.url.trim().to_owned();
    if !url.starts_with("https://") {
        return Err(Error::Config(
            "o endereço do servidor precisa começar com https://".into(),
        ));
    }
    let username = form.username.trim().to_owned();
    let saved = |keys: &[&str]| keys.iter().find_map(|key| current.get(*key).filter(|v| !v.is_empty()));
    let secret = if !form.password.is_empty() {
        Secret::Password(form.password)
    } else if let Some(password) = saved(&["PASSWORD", "EXCHANGE_PASSWORD"]) {
        Secret::Password(password.clone())
    } else if let Some(command) = saved(&["SECRETS_COMMAND"]) {
        Secret::Command(command.clone())
    } else {
        return Err(Error::Config("falta a senha".into()));
    };
    if username.is_empty() && matches!(secret, Secret::Password(_)) {
        return Err(Error::Config("falta o usuário".into()));
    }
    let settings = Settings { url, username, secret };
    render(&settings)?;
    Ok(settings)
}

/// The account file's text. Each value goes in single quotes, of which [`parse_env`] removes one pair, so a value
/// keeps its spaces, quotes and `#`.
///
/// # Errors
/// [`Error::Config`] for a value with a line break, which would end its line.
pub fn render(settings: &Settings) -> Result<String, Error> {
    let (key, secret) = match &settings.secret {
        Secret::Password(password) => ("EXCHANGE_PASSWORD", password),
        Secret::Command(command) => ("SECRETS_COMMAND", command),
    };
    let mut lines = vec![("EWS_URL", &settings.url)];
    if !settings.username.is_empty() {
        lines.push(("EXCHANGE_USERNAME", &settings.username));
    }
    lines.push((key, secret));
    if lines.iter().any(|(_, value)| value.contains(['\n', '\r'])) {
        return Err(Error::Config("um campo da conta tem quebra de linha".into()));
    }
    let mut text = String::from("# PMail's Exchange account, written by its account screen.\n");
    for (key, value) in lines {
        text.push_str(key);
        text.push_str("='");
        text.push_str(value);
        text.push_str("'\n");
    }
    Ok(text)
}

/// The saved account as the server settings show it; the user, when the file has none, from what its secrets
/// command printed ([`secrets`]).
#[must_use]
pub fn shown<S: BuildHasher>(file: &HashMap<String, String, S>, secrets: &HashMap<String, String, S>) -> Shown {
    let read = |key: &str| {
        let prefixed = format!("EXCHANGE_{key}");
        [file, secrets]
            .into_iter()
            .find_map(|values| {
                values
                    .get(key)
                    .or_else(|| values.get(&prefixed))
                    .filter(|v| !v.is_empty())
            })
            .cloned()
            .unwrap_or_default()
    };
    let command = file.get("SECRETS_COMMAND").is_some_and(|c| !c.is_empty());
    Shown {
        configured: file.get("EWS_URL").is_some_and(|v| !v.is_empty()),
        url: file.get("EWS_URL").cloned().unwrap_or_default(),
        username: read("USERNAME"),
        has_password: command
            || ["PASSWORD", "EXCHANGE_PASSWORD"]
                .iter()
                .any(|k| file.get(*k).is_some_and(|v| !v.is_empty())),
    }
}

/// What the file's secrets command prints; none without one, or when it fails (a locked password store), since
/// only the user name is read from it here.
#[must_use]
pub fn secrets<S: BuildHasher>(file: &HashMap<String, String, S>) -> HashMap<String, String> {
    file.get("SECRETS_COMMAND")
        .filter(|c| !c.is_empty())
        .and_then(|command| run(command).ok())
        .map_or_default(|text| parse_env(&text))
}

/// Writes the account file readable by its owner only, replacing the old one whole.
///
/// # Errors
/// [`Error::Config`] when the folder or the file cannot be written.
pub fn save(text: &str) -> Result<(), Error> {
    let path = path().ok_or_else(|| Error::Config("sem HOME para guardar a conta".into()))?;
    let failed = |e: std::io::Error| Error::Config(format!("não gravei {}: {e}", path.display()));
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).map_err(failed)?;
    }
    let fresh = path.with_extension("env.new");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    std::io::Write::write_all(&mut options.open(&fresh).map_err(failed)?, text.as_bytes()).map_err(failed)?;
    std::fs::rename(&fresh, &path).map_err(failed)
}

/// The saved file's values; none when there is no file.
///
/// # Errors
/// [`Error::Config`] when it exists and cannot be read.
pub fn saved() -> Result<HashMap<String, String>, Error> {
    let path = path().ok_or_else(|| Error::Config("sem HOME para achar a conta".into()))?;
    match std::fs::read_to_string(&path) {
        Ok(text) => Ok(parse_env(&text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(HashMap::new()),
        Err(e) => Err(Error::Config(format!("não li {}: {e}", path.display()))),
    }
}

/// The account `settings` sign in with, its command run as [`load`] runs it.
///
/// # Errors
/// [`Error::Config`] when the command fails or a key is missing.
pub fn resolve(settings: &Settings) -> Result<Account, Error> {
    from_file(&parse_env(&render(settings)?))
}
