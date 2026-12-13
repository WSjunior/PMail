//! PMail's data: what `app.contract`'s sources answer. `mail` reads the Exchange account through the `pmail-ews`
//! helper and `deliver` sends through it; `inbox` and `groups` are the sample shown without an account. Guide:
//! Exact's docs/reference.md, "Rust data sources".

use exact_runner::{Answer, DataError, DataSource, Outcome, Store, Value};

// Generated from app.contract's shapes; `allow` rather than `expect`, because which lints fire depends on the
// shapes and an unfulfilled `expect` is itself a warning.
#[allow(dead_code, clippy::all, clippy::pedantic)]
mod shapes {
    include!(concat!(env!("OUT_DIR"), "/shapes.rs"));
}
mod mail;
mod picture;
mod sample;
mod view;

use mail::Mailbox;
use shapes::{Account, ContractValue};

/// The app's data source.
#[derive(Default)]
pub struct PMail;

impl DataSource for PMail {
    /// Pasted and dropped files are lent as `doc:` paths, read with the user's consent at the drop; the account is
    /// read and written through the helper.
    fn grants(&self) -> &'static str {
        "fs.read doc:/\nprocess.spawn path:pmail-ews"
    }

    fn query(&mut self, source: &str, args: &[Value]) -> Result<Value, DataError> {
        // Storage and the helper are absent at build: these are read only at run time.
        match source {
            "picture" | "deliver" => return Ok("".into()),
            "mail" => return Ok(account(Mailbox::Sample)),
            _ => {}
        }
        if !matches!(source, "inbox" | "groups") {
            return Err(DataError::UnknownSource(source.into()));
        }
        if !args.is_empty() {
            return Err(DataError::BadArguments(source.into()));
        }
        let inbox = sample::inbox();
        Ok(if source == "inbox" {
            view::messages(&inbox).to_value()
        } else {
            view::groups(&sample::groups(), &inbox).to_value()
        })
    }

    fn answer(&mut self, _: &mut Store, source: &str, args: &[Value]) -> Result<Answer, DataError> {
        match source {
            "picture" => {
                let (path, kind) = picture_args(args)?;
                Ok(picture::request(path, kind).map_or_else(picture::none, Answer::Later))
            }
            "mail" => Ok(Answer::Later(mail::inbox())),
            "deliver" => {
                let [to, subject, html] = deliver_args(args)?;
                Ok(Answer::Later(mail::send(to, subject, html)))
            }
            _ => self.query(source, args).map(Answer::Now),
        }
    }

    fn parse(&mut self, _: &mut Store, source: &str, args: &[Value], outcome: Outcome) -> Result<Answer, DataError> {
        let value = match source {
            "picture" => picture::data_url(picture_args(args)?.1, outcome).into(),
            "mail" => account(mail::read(&outcome)),
            "deliver" => mail::sent(&outcome).into(),
            _ => return Err(DataError::UnknownSource(source.into())),
        };
        Ok(Answer::Now(value))
    }
}

/// `picture`'s `(path, type)`.
fn picture_args(args: &[Value]) -> Result<(&str, &str), DataError> {
    match args {
        [path, kind] => path
            .as_str()
            .zip(kind.as_str())
            .ok_or_else(|| DataError::BadArguments("picture".into())),
        _ => Err(DataError::BadArguments("picture".into())),
    }
}

/// `deliver(to, subject, html, seq)`'s text arguments; the number only makes each send a new ask.
fn deliver_args(args: &[Value]) -> Result<[&str; 3], DataError> {
    match args {
        [to, subject, html, _] => match (to.as_str(), subject.as_str(), html.as_str()) {
            (Some(to), Some(subject), Some(html)) => Ok([to, subject, html]),
            _ => Err(DataError::BadArguments("deliver".into())),
        },
        _ => Err(DataError::BadArguments("deliver".into())),
    }
}

/// The `Account` the view reads.
fn account(mailbox: Mailbox) -> Value {
    let (live, error, messages) = match mailbox {
        Mailbox::Sample => (false, String::new(), Vec::new()),
        Mailbox::Live(messages) => (true, String::new(), view::messages(&messages)),
        Mailbox::Failed(error) => (true, error, Vec::new()),
    };
    Account { live, error, messages }.to_value()
}
