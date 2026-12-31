//! The alerts for new mail ([`pmail_core::Conditions`]), the messages waiting to be checked against them, and what
//! each one was told: one delivery per alert and message, kept, so that a message moved, or listed again by a sync
//! that started over, is never told twice.

use pmail_core::{Conditions, Target};
use rusqlite::{OptionalExtension as _, Row, params};

use crate::mail::{MESSAGE, message};
use crate::{Error, MessageRow, Store};

/// An alert to keep.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewAlert {
    /// The account whose mail it is for; every account's when none.
    pub account_id: Option<i64>,
    pub name: String,
    pub conditions: Conditions,
    pub target: Target,
    /// It ends with the first message.
    pub once: bool,
    /// In Unix seconds: mail from before it is not news.
    pub created: i64,
}

/// An alert as kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alert {
    pub id: i64,
    pub alert: NewAlert,
    /// Off once a one-time alert has had its message.
    pub active: bool,
    /// The last message that could not be checked, and why; empty when every one was.
    pub error: String,
}

/// A notice being delivered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delivery {
    pub id: i64,
    pub target: Target,
    /// The notice, as JSON.
    pub notice: String,
    /// How many times it was tried, this one included.
    pub attempts: u32,
}

/// How a try to deliver ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Delivered,
    /// Tried again at `at`, in Unix seconds.
    Retry {
        at: i64,
        why: String,
    },
    Failed(String),
}

/// What became of an alert's deliveries.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Record {
    pub delivered: u32,
    /// When the last one was delivered.
    pub last: Option<i64>,
    pub waiting: u32,
    /// When the first of those waiting is tried.
    pub next: Option<i64>,
    pub failed: u32,
    /// Why the last one that did not arrive did not.
    pub error: String,
}

fn json<T: serde::Serialize>(value: &T) -> Result<String, Error> {
    serde_json::to_string(value).map_err(|e| Error::Data(e.to_string()))
}

/// A column holding JSON.
fn read<T: serde::de::DeserializeOwned>(r: &Row<'_>, column: usize) -> rusqlite::Result<T> {
    let text: String = r.get(column)?;
    serde_json::from_str(&text)
        .map_err(|e| rusqlite::Error::FromSqlConversionFailure(column, rusqlite::types::Type::Text, Box::new(e)))
}

impl Store {
    /// Keeps an alert; its id.
    ///
    /// # Errors
    /// When the database cannot be written.
    pub fn add_alert(&self, new: &NewAlert) -> Result<i64, Error> {
        let (conditions, target) = (json(&new.conditions)?, json(&new.target)?);
        Ok(self.db().query_row(
            "INSERT INTO alerts (account_id, name, conditions, target, once, created)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6) RETURNING id",
            params![new.account_id, new.name, conditions, target, new.once, new.created],
            |r| r.get(0),
        )?)
    }

    /// Every alert, oldest first.
    ///
    /// # Errors
    /// When the database cannot be read.
    pub fn alerts(&self) -> Result<Vec<Alert>, Error> {
        let db = self.db();
        let mut q = db.prepare(
            "SELECT id, account_id, name, conditions, target, once, created, active, error FROM alerts ORDER BY id",
        )?;
        let all = q
            .query_map([], |r| {
                Ok(Alert {
                    id: r.get(0)?,
                    alert: NewAlert {
                        account_id: r.get(1)?,
                        name: r.get(2)?,
                        conditions: read(r, 3)?,
                        target: read(r, 4)?,
                        once: r.get(5)?,
                        created: r.get(6)?,
                    },
                    active: r.get(7)?,
                    error: r.get(8)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(all)
    }

    /// Removes an alert, with what it still had to deliver.
    ///
    /// # Errors
    /// [`Error::Missing`] when there is none with that id.
    pub fn delete_alert(&self, id: i64) -> Result<(), Error> {
        if self.db().execute("DELETE FROM alerts WHERE id = ?1", [id])? == 0 {
            return Err(Error::Missing(format!("o aviso {id}")));
        }
        Ok(())
    }

    /// Says why a message could not be checked against an alert.
    ///
    /// # Errors
    /// When the database cannot be written.
    pub fn set_alert_error(&self, id: i64, why: &str) -> Result<(), Error> {
        self.db()
            .execute("UPDATE alerts SET error = ?2 WHERE id = ?1", params![id, why])?;
        Ok(())
    }

    /// New messages not checked against the alerts yet, oldest first.
    ///
    /// # Errors
    /// When the database cannot be read.
    pub fn alert_candidates(&self) -> Result<Vec<MessageRow>, Error> {
        let db = self.db();
        let mut q = db.prepare(&format!(
            "SELECT {MESSAGE} FROM messages m WHERE m.alerting = 1 ORDER BY m.id"
        ))?;
        Ok(q.query_map([], message)?.collect::<Result<_, _>>()?)
    }

    /// Ends a message's check: queues the notice (JSON) of each alert it is for, at `now`, unless that alert had this
    /// message already. A one-time alert takes its first message and goes off.
    ///
    /// # Errors
    /// When the database cannot be written.
    pub fn settle_alerts(&self, checked: &MessageRow, notices: &[(i64, String)], now: i64) -> Result<(), Error> {
        // What names the message wherever it is moved and however often it is listed.
        let mail = if checked.message_id.is_empty() {
            format!(
                "{}:{}:{}:{}:{}",
                checked.account_id, checked.received, checked.size, checked.from_address, checked.subject
            )
        } else {
            format!("{}:<{}>", checked.account_id, checked.message_id)
        };
        let mut db = self.db();
        let tx = db.transaction()?;
        for (alert, notice) in notices {
            let queued = tx.execute(
                "INSERT INTO alert_deliveries (alert_id, mail, notice, due)
                 SELECT id, ?2, ?3, ?4 FROM alerts WHERE id = ?1 AND active = 1
                 ON CONFLICT (alert_id, mail) DO NOTHING",
                params![alert, mail, notice, now],
            )?;
            if queued > 0 {
                tx.execute("UPDATE alerts SET active = NOT once WHERE id = ?1", [alert])?;
            }
        }
        tx.execute("UPDATE messages SET alerting = 0 WHERE id = ?1", [checked.id])?;
        tx.commit()?;
        Ok(())
    }

    /// Takes a delivery due by `now`, of the alert that has gone longest without a try: an alert with many, or with a
    /// slow program, does not hold the others back. It counts as under way until [`Store::finish_delivery`]: one the
    /// process ended in the middle of may have arrived, and is not taken again.
    ///
    /// # Errors
    /// When the database cannot be written.
    pub fn take_delivery(&self, now: i64) -> Result<Option<Delivery>, Error> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let next: Option<i64> = tx
            .query_row(
                "SELECT d.id FROM alert_deliveries d JOIN alerts a ON a.id = d.alert_id
                 WHERE d.state = 'waiting' AND d.due <= ?1 ORDER BY a.tried, d.due, d.id LIMIT 1",
                [now],
                |r| r.get(0),
            )
            .optional()?;
        let Some(id) = next else {
            return Ok(None);
        };
        tx.execute(
            "UPDATE alert_deliveries SET state = 'sending', attempts = attempts + 1 WHERE id = ?1",
            [id],
        )?;
        tx.execute(
            "UPDATE alerts SET tried = ?2 WHERE id = (SELECT alert_id FROM alert_deliveries WHERE id = ?1)",
            params![id, now],
        )?;
        let taken = tx.query_row(
            "SELECT d.id, a.target, d.notice, d.attempts FROM alert_deliveries d JOIN alerts a ON a.id = d.alert_id
             WHERE d.id = ?1",
            [id],
            |r| {
                Ok(Delivery {
                    id: r.get(0)?,
                    target: read(r, 1)?,
                    notice: r.get(2)?,
                    attempts: r.get(3)?,
                })
            },
        )?;
        tx.commit()?;
        Ok(Some(taken))
    }

    /// When the next delivery waiting is due.
    ///
    /// # Errors
    /// When the database cannot be read.
    pub fn next_delivery(&self) -> Result<Option<i64>, Error> {
        Ok(self.db().query_row(
            "SELECT MIN(due) FROM alert_deliveries WHERE state = 'waiting'",
            [],
            |r| r.get(0),
        )?)
    }

    /// Keeps how a delivery taken ended, at `now`.
    ///
    /// # Errors
    /// When the database cannot be written.
    pub fn finish_delivery(&self, id: i64, outcome: &Outcome, now: i64) -> Result<(), Error> {
        let (state, due, why) = match outcome {
            Outcome::Delivered => ("delivered", now, ""),
            Outcome::Retry { at, why } => ("waiting", *at, why.as_str()),
            Outcome::Failed(why) => ("failed", now, why.as_str()),
        };
        self.db().execute(
            "UPDATE alert_deliveries SET state = ?2, due = ?3, error = ?4 WHERE id = ?1",
            params![id, state, due, why],
        )?;
        Ok(())
    }

    /// Gives up, saying `why`, on the deliveries a service that ended left under way.
    ///
    /// # Errors
    /// When the database cannot be written.
    pub fn end_interrupted_deliveries(&self, why: &str) -> Result<(), Error> {
        self.db().execute(
            "UPDATE alert_deliveries SET state = 'failed', error = ?1 WHERE state = 'sending'",
            [why],
        )?;
        Ok(())
    }

    /// What became of an alert's deliveries.
    ///
    /// # Errors
    /// When the database cannot be read.
    pub fn alert_record(&self, id: i64) -> Result<Record, Error> {
        let db = self.db();
        let mut record = db.query_row(
            "SELECT COUNT(*) FILTER (WHERE state = 'delivered'), MAX(due) FILTER (WHERE state = 'delivered'),
                 COUNT(*) FILTER (WHERE state IN ('waiting', 'sending')), MIN(due) FILTER (WHERE state = 'waiting'),
                 COUNT(*) FILTER (WHERE state = 'failed')
             FROM alert_deliveries WHERE alert_id = ?1",
            [id],
            |r| {
                Ok(Record {
                    delivered: r.get(0)?,
                    last: r.get(1)?,
                    waiting: r.get(2)?,
                    next: r.get(3)?,
                    failed: r.get(4)?,
                    error: String::new(),
                })
            },
        )?;
        record.error = db
            .query_row(
                "SELECT error FROM alert_deliveries WHERE alert_id = ?1 AND error != '' ORDER BY id DESC LIMIT 1",
                [id],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or_default();
        Ok(record)
    }

    /// The newest messages the alerts would look at, of one account or of all: every folder but Sent and Drafts.
    ///
    /// # Errors
    /// When the database cannot be read.
    pub fn received(&self, account_id: Option<i64>, limit: u32) -> Result<Vec<MessageRow>, Error> {
        let db = self.db();
        let mut q = db.prepare(&format!(
            "SELECT {MESSAGE} FROM messages m JOIN folders f ON f.id = m.folder_id
             WHERE (?1 IS NULL OR m.account_id = ?1) AND COALESCE(f.role, '') NOT IN ('sent', 'drafts')
             ORDER BY m.received DESC, m.id DESC LIMIT ?2"
        ))?;
        Ok(q.query_map(params![account_id, limit], message)?
            .collect::<Result<_, _>>()?)
    }
}
