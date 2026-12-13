//! PMail's data: what `app.contract`'s sources answer. `mail` reads a folder of the Exchange account through the
//! `pmail-ews` helper, `folders` lists its own folders, `page` is a message's HTML for the reading pane, `act`
//! marks, flags and moves its messages and `deliver` sends; `inbox` and `groups` are the sample shown without an
//! account. Guide: Exact's docs/reference.md, "Rust data sources".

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
use shapes::{Account, ContractValue, MailFolder};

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
            "picture" | "deliver" | "act" | "page" => return Ok("".into()),
            "folders" => return Ok(Vec::<MailFolder>::new().to_value()),
            "mail" => return Ok(account(Mailbox::Sample, mail_args(args)?.0)),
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
            "mail" => {
                let (folder, limit) = mail_args(args)?;
                Ok(Answer::Later(mail::list(folder, limit)))
            }
            "folders" => Ok(Answer::Later(mail::folders())),
            "page" => {
                let [id] = texts(args, "page")?;
                Ok(Answer::Later(mail::body(id)))
            }
            "act" => {
                let [verb, ids] = texts(args, "act")?;
                Ok(Answer::Later(mail::act(verb, ids)))
            }
            "deliver" => {
                let [to, subject, html, respond, original] = texts(args, "deliver")?;
                Ok(Answer::Later(mail::send(&mail::Draft {
                    to,
                    subject,
                    html,
                    respond,
                    original,
                })))
            }
            _ => self.query(source, args).map(Answer::Now),
        }
    }

    fn parse(&mut self, _: &mut Store, source: &str, args: &[Value], outcome: Outcome) -> Result<Answer, DataError> {
        let value = match source {
            "picture" => picture::data_url(picture_args(args)?.1, outcome).into(),
            "mail" => account(mail::read(&outcome), mail_args(args)?.0),
            "act" => mail::done(&outcome).into(),
            "folders" => mail::folder_list(&outcome)
                .into_iter()
                .map(|f| MailFolder {
                    id: f.id,
                    name: f.name,
                    depth: f.depth.into(),
                    unread: f.unread.into(),
                })
                .collect::<Vec<_>>()
                .to_value(),
            "deliver" => mail::sent(&outcome).into(),
            "page" => mail::page(&outcome).into(),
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

/// `mail(folder, limit)`: the folder's name for the helper and how many of its newest messages to read.
fn mail_args(args: &[Value]) -> Result<(&str, u32), DataError> {
    match args {
        [folder, limit] => match (folder.as_str(), limit.as_number()) {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "the view asks a page of 50 at a time, clamped to what EWS answers in one request"
            )]
            (Some(folder), Some(limit)) => Ok((folder, limit.clamp(1.0, 1000.0) as u32)),
            _ => Err(DataError::BadArguments("mail".into())),
        },
        _ => Err(DataError::BadArguments("mail".into())),
    }
}

/// A source's text arguments, all `N` of them.
fn texts<'a, const N: usize>(args: &'a [Value], source: &str) -> Result<[&'a str; N], DataError> {
    let bad = || DataError::BadArguments(source.into());
    let texts: Vec<&str> = args
        .iter()
        .map(|a| a.as_str().ok_or_else(bad))
        .collect::<Result<_, _>>()?;
    texts.try_into().map_err(|_| bad())
}

/// The `Account` the view reads, for the folder it asked.
fn account(mailbox: Mailbox, folder: &str) -> Value {
    let (live, error, messages, more) = match mailbox {
        Mailbox::Sample => (false, String::new(), Vec::new(), false),
        Mailbox::Live { messages, more } => (true, String::new(), view::messages(&messages), more),
        Mailbox::Failed(error) => (true, error, Vec::new(), false),
    };
    Account {
        live,
        error,
        folder: folder.into(),
        more,
        messages,
    }
    .to_value()
}
