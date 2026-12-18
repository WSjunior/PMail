//! A PowerShell session on Exchange: one runspace pool over a [`Shell`], opened on first use and again when the
//! server let it expire, driven by a current-thread runtime from blocking calls. Exchange's session is restricted
//! (no scripts, only its cmdlets and a few of PowerShell's own), so every call is a pipeline of commands with
//! named parameters.

use std::sync::{Arc, Mutex, PoisonError};

use psrp_rs::{Command, Pipeline, PsValue, RunspacePool};

use crate::winrm::{Connection, Shell};
use crate::{Error, Result};

/// The session: the connection, its runtime and the pool once open.
pub struct Session {
    connection: Arc<Connection>,
    runtime: tokio::runtime::Runtime,
    pool: Mutex<Option<RunspacePool<Shell>>>,
    failure: Arc<Mutex<Option<Error>>>,
}

impl Session {
    /// A session over `connection`; nothing is opened until the first command.
    ///
    /// # Errors
    /// When the runtime cannot start.
    pub fn new(connection: Connection) -> Result<Self> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .map_err(|e| Error::Reply(e.to_string()))?;
        Ok(Self {
            connection: Arc::new(connection),
            runtime,
            pool: Mutex::new(None),
            failure: Arc::new(Mutex::new(None)),
        })
    }

    fn open(&self) -> Result<RunspacePool<Shell>> {
        let (id, fragments) =
            RunspacePool::<Shell>::build_creation_fragments(1, 1).map_err(|e| Error::Reply(e.to_string()))?;
        let shell = Shell::open(self.connection.clone(), id, &fragments, self.failure.clone())?;
        self.runtime
            .block_on(RunspacePool::open_from_transport(shell, id, 1, 1))
            .map_err(|e| self.why(&e))
    }

    /// The transport's own failure when it had one, else psrp-rs' words.
    fn why(&self, error: &psrp_rs::PsrpError) -> Error {
        if let Some(failure) = self.failure.lock().unwrap_or_else(PoisonError::into_inner).take() {
            return failure;
        }
        match error {
            psrp_rs::PsrpError::PipelineFailed(words) => Error::Exchange(clean(words)),
            other => Error::Reply(other.to_string()),
        }
    }

    /// Runs `commands` as one pipeline; the objects it wrote. Opens the pool when it is not, and again once when the
    /// shell had expired: the command never ran then.
    ///
    /// # Errors
    /// When Exchange refuses or fails the command, or the server is out of reach.
    pub fn run(&self, commands: &[Command]) -> Result<Vec<PsValue>> {
        self.run_with(None, |_| commands.to_vec())
    }

    /// Runs the pipeline `build` makes with `secret` as a `SecureString` encrypted for the pool it runs in (the
    /// session key is asked for first), as [`Session::run`] does.
    ///
    /// # Errors
    /// As [`Session::run`], and when the server does not give a session key.
    pub fn run_with(&self, secret: Option<&str>, build: impl Fn(PsValue) -> Vec<Command>) -> Result<Vec<PsValue>> {
        let mut pool = self.pool.lock().unwrap_or_else(PoisonError::into_inner);
        for attempt in 0..2 {
            let mut open = match pool.take() {
                Some(open) => open,
                None => self.open()?,
            };
            let sealed = match secret {
                Some(secret) => match self.seal(&mut open, secret) {
                    Ok(sealed) => sealed,
                    Err(why) => {
                        if matches!(why, Error::ShellGone) && attempt == 0 {
                            continue;
                        }
                        return Err(why);
                    }
                },
                None => PsValue::Null,
            };
            let pipeline = build(sealed).into_iter().fold(Pipeline::empty(), Pipeline::add_command);
            match self.runtime.block_on(pipeline.run_all_streams(&mut open)) {
                Ok(result) => {
                    *pool = Some(open);
                    if let Some(error) = result.errors.first() {
                        return Err(Error::Exchange(record_words(error)));
                    }
                    return Ok(result.output);
                }
                Err(error) => {
                    let why = self.why(&error);
                    if matches!(why, Error::ShellGone) && attempt == 0 {
                        continue;
                    }
                    // A failed command leaves the pool usable; a broken transport does not.
                    if matches!(why, Error::Exchange(_)) {
                        *pool = Some(open);
                    }
                    return Err(why);
                }
            }
        }
        Err(Error::ShellGone)
    }

    /// `secret` encrypted with the pool's session key, asked for when the pool has none.
    fn seal(&self, pool: &mut RunspacePool<Shell>, secret: &str) -> Result<PsValue> {
        if pool.session_key().is_none() {
            self.runtime
                .block_on(pool.request_session_key())
                .map_err(|e| self.why(&e))?;
        }
        pool.encrypt_secure_string(secret)
            .map(PsValue::SecureString)
            .map_err(|e| self.why(&e))
    }

    /// Closes the pool on the server, when one is open.
    pub fn close(&self) {
        if let Some(pool) = self.pool.lock().unwrap_or_else(PoisonError::into_inner).take() {
            let _ = self.runtime.block_on(pool.close());
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.close();
    }
}

/// An error record's message: what PowerShell shows in red, without the cmdlet's position lines.
#[must_use]
pub fn record_words(record: &PsValue) -> String {
    let text = match record {
        PsValue::Object(object) => object
            .properties
            .get("Exception")
            .and_then(|e| match e {
                PsValue::Object(e) => e
                    .properties
                    .get("Message")
                    .map(ToString::to_string)
                    .or(e.to_string.clone()),
                other => Some(other.to_string()),
            })
            .or_else(|| object.to_string.clone())
            .unwrap_or_else(|| record.to_string()),
        other => other.to_string(),
    };
    clean(&text)
}

/// Exchange's message without its tracking prefix (`|Microsoft.Exchange...|`) and the position lines.
fn clean(text: &str) -> String {
    let text = text.trim();
    let text = text
        .strip_prefix('|')
        .and_then(|rest| rest.split_once('|').map(|(_, message)| message))
        .unwrap_or(text);
    text.lines().next().unwrap_or_default().trim().to_owned()
}

/// A command with named parameters; a value of [`PsValue::Null`] leaves its parameter out.
#[must_use]
pub fn command(name: &str, parameters: Vec<(&str, PsValue)>) -> Command {
    parameters
        .into_iter()
        .filter(|(_, value)| !matches!(value, PsValue::Null))
        .fold(Command::new(name), |command, (parameter, value)| {
            command.with_parameter(parameter, value)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exchange_s_tracking_prefix_is_dropped() {
        assert_eq!(
            clean(
                "|Microsoft.Exchange.Data.Directory.ADNoSuchObjectException|Couldn't find object \"x\".\r\nat line 1"
            ),
            "Couldn't find object \"x\"."
        );
    }

    #[test]
    fn a_missing_value_leaves_its_parameter_out() {
        let with = command(
            "Get-Mailbox",
            vec![("Identity", PsValue::String("a".into())), ("Filter", PsValue::Null)],
        );
        let without = Command::new("Get-Mailbox").with_parameter("Identity", PsValue::String("a".into()));
        assert_eq!(format!("{with:?}"), format!("{without:?}"));
    }
}
