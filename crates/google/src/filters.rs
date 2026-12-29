//! Gmail's filters over its REST API: IMAP has no command for them. A folder is a label, by its whole name
//! (`Trabalho/Avisos`).

use std::sync::Arc;

use pmail_core::{Filter, NewFilter, Terms};
use serde::Deserialize;
use ureq::Agent;

use crate::Error;
use crate::auth::Auth;
use crate::http;
use crate::oauth::encode;

const API: &str = "https://gmail.googleapis.com/gmail/v1/users/me";

#[derive(Deserialize)]
struct Listed {
    /// Missing when the account has none.
    #[serde(default)]
    filter: Vec<Item>,
}

#[derive(Deserialize)]
struct Item {
    id: String,
    #[serde(default)]
    criteria: serde_json::Map<String, serde_json::Value>,
    #[serde(default)]
    action: Action,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Action {
    add_label_ids: Vec<String>,
    remove_label_ids: Vec<String>,
    forward: String,
}

#[derive(Deserialize)]
struct Labels {
    #[serde(default)]
    labels: Vec<Label>,
}

#[derive(Deserialize)]
struct Label {
    id: String,
    name: String,
    #[serde(default, rename = "type")]
    kind: String,
}

fn read<'a, T: Deserialize<'a>>(json: &'a str) -> Result<T, Error> {
    serde_json::from_str(json).map_err(|e| Error::Gmail(format!("resposta inesperada: {e}")))
}

/// The filters in a `settings.filters` list, each folder named by the `labels` list.
///
/// # Errors
/// [`Error::Gmail`] when an answer is not the list expected.
pub fn parse(filters: &str, labels: &str) -> Result<Vec<Filter>, Error> {
    let labels: Labels = read(labels)?;
    let listed: Listed = read(filters)?;
    Ok(listed
        .filter
        .into_iter()
        .map(|item| {
            let mut filter = Filter {
                id: item.id,
                enabled: true,
                keep: !item.action.remove_label_ids.iter().any(|l| l == "INBOX"),
                ..Filter::default()
            };
            for (field, value) in item.criteria {
                let value = value.as_str().map_or_else(|| value.to_string(), str::to_owned);
                match field.as_str() {
                    "from" => filter.when.from.push(value),
                    "to" => filter.when.to.push(value),
                    "subject" => filter.when.subject.push(value),
                    _ => filter.also.push(format!("{field}={value}")),
                }
            }
            for id in item.action.add_label_ids {
                match labels.labels.iter().find(|l| l.id == id && l.kind == "user") {
                    Some(label) if filter.folder.is_empty() => filter.folder.clone_from(&label.name),
                    Some(label) => filter.also.push(format!("marcador={}", label.name)),
                    None => filter.also.push(format!("marcador={id}")),
                }
            }
            let removed = item.action.remove_label_ids.iter().filter(|l| *l != "INBOX");
            filter.also.extend(removed.map(|l| format!("tira={l}")));
            if !item.action.forward.is_empty() {
                filter.also.push(format!("encaminha={}", item.action.forward));
            }
            filter
        })
        .collect())
}

/// The id of the person's label named `name`.
///
/// # Errors
/// [`Error::Gmail`] when there is none, or the answer is not a label list.
pub fn label_id(labels: &str, name: &str) -> Result<String, Error> {
    let labels: Labels = read(labels)?;
    labels
        .labels
        .into_iter()
        .find(|l| l.kind == "user" && l.name == name)
        .map(|l| l.id)
        .ok_or_else(|| Error::Gmail(format!("não há marcador {name}")))
}

/// The JSON that creates `new`, filing under the label with id `label`.
#[must_use]
pub fn body(new: &NewFilter, label: &str) -> String {
    let mut criteria = serde_json::Map::new();
    let unless: Vec<String> = fields(&new.unless)
        .map(|(name, words)| format!("{name}:({words})"))
        .collect();
    for (name, words) in fields(&new.when) {
        criteria.insert(name.into(), words.into());
    }
    if !unless.is_empty() {
        criteria.insert("negatedQuery".into(), unless.join(" OR ").into());
    }
    let removed: &[&str] = if new.keep { &[] } else { &["INBOX"] };
    serde_json::json!({
        "criteria": criteria,
        "action": { "addLabelIds": [label], "removeLabelIds": removed },
    })
    .to_string()
}

/// Each field that has words, with them as Gmail's search writes "any of".
fn fields(terms: &Terms) -> impl Iterator<Item = (&'static str, String)> {
    [("from", &terms.from), ("to", &terms.to), ("subject", &terms.subject)]
        .into_iter()
        .filter(|(_, words)| !words.is_empty())
        .map(|(name, words)| {
            let quoted: Vec<String> = words.iter().map(|w| format!("\"{}\"", w.replace('"', " "))).collect();
            (name, quoted.join(" OR "))
        })
}

/// The account's filters.
pub struct Filters {
    auth: Arc<Auth>,
    agent: Agent,
}

type Reply = Result<ureq::http::Response<ureq::Body>, ureq::Error>;

impl Filters {
    #[must_use]
    pub fn new(auth: Arc<Auth>) -> Self {
        Self {
            auth,
            agent: http::agent(),
        }
    }

    fn call(&self, send: impl FnOnce(&Agent, &str) -> Reply) -> Result<String, Error> {
        let (status, text) = http::authorized(&self.auth, &self.agent, send)?;
        answered(status, text)
    }

    fn get(&self, path: &str) -> Result<String, Error> {
        self.call(|agent, bearer| {
            agent
                .get(format!("{API}/{path}"))
                .header("Authorization", bearer)
                .call()
        })
    }

    /// # Errors
    /// Why Google could not answer.
    pub fn list(&self) -> Result<Vec<Filter>, Error> {
        parse(&self.get("settings/filters")?, &self.get("labels")?)
    }

    /// Creates the filter; its id.
    ///
    /// # Errors
    /// [`Error::Scope`] for a sign-in older than this permission, else why Google refused.
    pub fn create(&self, new: &NewFilter) -> Result<String, Error> {
        let label = label_id(&self.get("labels")?, &new.folder)?;
        let made = self.call(|agent, bearer| {
            agent
                .post(format!("{API}/settings/filters"))
                .header("Authorization", bearer)
                .header("Content-Type", "application/json")
                .send(body(new, &label))
        })?;
        read::<Item>(&made).map(|item| item.id)
    }

    /// # Errors
    /// As [`Filters::create`].
    pub fn delete(&self, id: &str) -> Result<(), Error> {
        let url = format!("{API}/settings/filters/{}", encode(id));
        self.call(|agent, bearer| agent.delete(&url).header("Authorization", bearer).call())
            .map(drop)
    }
}

/// The body of a success, else the refusal in words the person can act on.
///
/// # Errors
/// [`Error::Scope`] for a sign-in without this permission, [`Error::Revoked`] for one that ended, else Google's words.
pub fn answered(status: u16, body: String) -> Result<String, Error> {
    #[derive(Deserialize)]
    struct Refused {
        error: Why,
    }
    #[derive(Deserialize)]
    struct Why {
        message: String,
    }
    match status {
        200..=299 => Ok(body),
        401 => Err(Error::Revoked),
        403 if http::lacks_scope(&body) => Err(Error::Scope(
            "os filtros do Gmail (entre de novo com pmail entrar <conta>)".into(),
        )),
        _ => Err(Error::Gmail(
            serde_json::from_str::<Refused>(&body)
                .map_or_else(|_| format!("HTTP {status}"), |refused| refused.error.message),
        )),
    }
}
