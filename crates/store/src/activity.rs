//! What agents did through the `pmail` commands, for the settings' activity: one row per command that read or
//! changed mail.

use serde::{Deserialize, Serialize};

use crate::{Error, Store};

/// One command an agent ran.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Activity {
    /// When, in Unix seconds.
    pub at: i64,
    /// What kind of work ("busca", "movida", "rascunho"…).
    pub kind: String,
    /// How many messages it touched.
    pub count: u32,
    /// The command, as run.
    pub line: String,
}

impl Store {
    /// Keeps that an agent did `count` of `kind` at `at`, running `line`.
    ///
    /// # Errors
    /// When the database cannot be written.
    pub fn log_activity(&self, at: i64, kind: &str, count: u32, line: &str) -> Result<(), Error> {
        self.db().execute(
            "INSERT INTO activity (at, kind, count, line) VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![at, kind, count, line],
        )?;
        Ok(())
    }

    /// How much of each kind agents did since `since` (Unix seconds), by kind.
    ///
    /// # Errors
    /// When the database cannot be read.
    pub fn activity_totals(&self, since: i64) -> Result<Vec<(String, u64)>, Error> {
        let db = self.db();
        let mut q = db.prepare("SELECT kind, SUM(count) FROM activity WHERE at >= ?1 GROUP BY kind ORDER BY kind")?;
        let totals = q
            .query_map([since], |r| {
                Ok((r.get(0)?, u64::try_from(r.get::<_, i64>(1)?).unwrap_or(0)))
            })?
            .collect::<Result<_, _>>()?;
        Ok(totals)
    }

    /// The last `limit` commands agents ran, newest first.
    ///
    /// # Errors
    /// When the database cannot be read.
    pub fn activity(&self, limit: u32) -> Result<Vec<Activity>, Error> {
        let db = self.db();
        let mut q = db.prepare("SELECT at, kind, count, line FROM activity ORDER BY at DESC, id DESC LIMIT ?1")?;
        let rows = q
            .query_map([limit], |r| {
                Ok(Activity {
                    at: r.get(0)?,
                    kind: r.get(1)?,
                    count: r.get(2)?,
                    line: r.get(3)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    }
}
