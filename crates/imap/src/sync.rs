//! Incremental sync of one folder, as Thunderbird's IMAP code does it.
//!
//! The state keeps the folder's `UIDVALIDITY`, the range of UIDs tracked (`lo` up to `hi`), the UIDs the store
//! holds with which of them are unread and flagged (as compact sequence sets), the `HIGHESTMODSEQ` of the last flag
//! check and how many older messages are still to come. Each sync:
//!
//! 1. opens the folder with `EXAMINE`; a new `UIDVALIDITY` is [`Error::Reset`];
//! 2. lists the UIDs from `lo` up (`UID SEARCH UID lo:*`): a kept UID missing there was removed, one above `hi` is new;
//! 3. checks flags: with CONDSTORE only when `HIGHESTMODSEQ` moved, by `CHANGEDSINCE`; without it, the `FLAGS` of
//!    the whole kept range; only differences from the state become changes;
//! 4. fetches new headers by `UID <hi+1>:*`, then older ones below `lo` while the window asks for them, by sequence
//!    number (the messages below `lo` are the first `EXISTS - |UIDs from lo up|`).

use std::collections::BTreeMap;

use imap::types::Flag;
use imap_proto::types::SectionPath;
use pmail_core::sync::{Batch, Change, Header};
use serde::{Deserialize, Serialize};

use crate::Error;
use crate::client::{Link, imap_error};
use crate::header::{self, TextPart};
use crate::uids::Uids;

/// The most headers one batch brings.
const BATCH: usize = 200;

/// What a folder's sync left, handed back by the store on the next sync.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct State {
    /// The folder's `UIDVALIDITY`: when it changes, every UID kept is stale.
    pub validity: u32,
    /// The lowest UID tracked: every message from here up is kept. 0 before the first message.
    #[serde(default)]
    pub lo: u32,
    /// The highest UID fetched; newer messages are above it.
    #[serde(default)]
    pub hi: u32,
    /// The UIDs the store holds, all at `lo` or above.
    #[serde(default)]
    pub known: Uids,
    #[serde(default)]
    pub unread: Uids,
    #[serde(default)]
    pub flagged: Uids,
    /// The folder's `HIGHESTMODSEQ` at the last flag check, when the server has CONDSTORE.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modseq: Option<u64>,
    /// Older messages still to fetch below `lo`, what is left of the first window or of a call to `older`.
    #[serde(default)]
    pub todo: u32,
}

impl State {
    fn read(text: &str) -> Result<Self, Error> {
        serde_json::from_str(text).map_err(|e| Error::State(e.to_string()))
    }

    fn write(&self) -> Result<String, Error> {
        serde_json::to_string(self).map_err(|e| Error::State(e.to_string()))
    }
}

/// The changes to `folder` since `state`; with none, its newest `window` messages.
pub(crate) fn sync(link: &mut Link<'_>, folder: &str, state: Option<&str>, window: u32) -> Result<Batch, Error> {
    let opened = link.examine(folder)?;
    let validity = opened.uid_validity.unwrap_or(0);
    let mut state = match state {
        Some(text) => State::read(text)?,
        None => State {
            validity,
            todo: window,
            ..State::default()
        },
    };
    if state.validity != validity {
        return Err(Error::Reset);
    }
    let mut changes = Vec::new();
    let tracked = tracked(link, &state)?;
    removals(&mut state, &tracked, &mut changes);
    flags(link, &mut state, opened.highest_mod_seq, &mut changes)?;
    state.modseq = opened.highest_mod_seq.filter(|_| link.caps.condstore);
    let mut heads = Vec::new();
    let new: Vec<u32> = tracked.iter().copied().filter(|&uid| uid > state.hi).collect();
    let mut more = new.len() > BATCH;
    if let Some(&last) = new.get(..BATCH.min(new.len())).and_then(<[u32]>::last) {
        let set = if more {
            format!("{}:{last}", state.hi + 1)
        } else {
            format!("{}:*", state.hi + 1)
        };
        let hi = state.hi;
        heads = fetch_heads(link, true, &set, |uid| uid > hi && uid <= last)?;
        state.hi = last;
    }
    if !more {
        let budget = BATCH - heads.len();
        more = fill(link, &mut state, opened.exists, tracked.len(), budget, &mut heads)?;
    }
    finish(link, state, changes, heads, more)
}

/// The `count` messages just below the lowest kept, and the removals found on the way.
pub(crate) fn older(link: &mut Link<'_>, folder: &str, state: &str, count: u32) -> Result<Batch, Error> {
    let opened = link.examine(folder)?;
    let mut state = State::read(state)?;
    if opened.uid_validity.unwrap_or(0) != state.validity {
        return Err(Error::Reset);
    }
    let mut changes = Vec::new();
    let tracked = tracked(link, &state)?;
    removals(&mut state, &tracked, &mut changes);
    state.todo = count;
    let mut heads = Vec::new();
    let more = fill(link, &mut state, opened.exists, tracked.len(), BATCH, &mut heads)?;
    finish(link, state, changes, heads, more)
}

/// The batch: removals and flag changes first, then the headers newest first.
fn finish(
    link: &mut Link<'_>,
    mut state: State,
    mut changes: Vec<Change>,
    mut heads: Vec<(u32, Header)>,
    more: bool,
) -> Result<Batch, Error> {
    // Unsolicited answers (other messages' flags, new counts) the next sync reads afresh anyway.
    link.session.take_all_unsolicited().for_each(drop);
    heads.sort_by_key(|(uid, _)| std::cmp::Reverse(*uid));
    state.known.extend(heads.iter().map(|(uid, _)| *uid));
    state
        .unread
        .extend(heads.iter().filter(|(_, h)| h.unread).map(|(uid, _)| *uid));
    state
        .flagged
        .extend(heads.iter().filter(|(_, h)| h.flagged).map(|(uid, _)| *uid));
    changes.extend(heads.into_iter().map(|(_, h)| Change::Upsert(h)));
    Ok(Batch {
        changes,
        state: state.write()?,
        more,
    })
}

/// The UIDs on the server from `lo` up, ascending; none before the first message.
fn tracked(link: &mut Link<'_>, state: &State) -> Result<Vec<u32>, Error> {
    if state.lo == 0 {
        return Ok(Vec::new());
    }
    let found = link
        .session
        .uid_search(format!("UID {}:*", state.lo))
        .map_err(imap_error)?;
    // `lo:*` with nothing at `lo` or above still names the highest message.
    let mut uids: Vec<u32> = found.into_iter().filter(|&uid| uid >= state.lo).collect();
    uids.sort_unstable();
    Ok(uids)
}

/// A kept UID the server no longer has is removed.
fn removals(state: &mut State, tracked: &[u32], changes: &mut Vec<Change>) {
    let there: Uids = tracked.iter().copied().collect();
    changes.extend(
        state
            .known
            .iter()
            .filter(|&uid| !there.contains(uid))
            .map(|uid| Change::Remove(uid.to_string())),
    );
    state.known = state.known.keep(&there);
    state.unread = state.unread.keep(&there);
    state.flagged = state.flagged.keep(&there);
}

/// The kept messages whose read or flag state differs from the state's.
fn flags(link: &mut Link<'_>, state: &mut State, modseq: Option<u64>, changes: &mut Vec<Change>) -> Result<(), Error> {
    let (Some(lo), Some(hi)) = (state.known.min(), state.known.max()) else {
        return Ok(());
    };
    let query = match (link.caps.condstore, state.modseq, modseq) {
        (true, Some(was), Some(now)) if was == now => return Ok(()),
        (true, Some(was), Some(_)) => format!("(UID FLAGS) (CHANGEDSINCE {was})"),
        _ => "(UID FLAGS)".to_owned(),
    };
    let fetches = link
        .session
        .uid_fetch(format!("{lo}:{hi}"), query)
        .map_err(imap_error)?;
    for fetch in fetches.iter() {
        let Some(uid) = fetch.uid.filter(|&uid| state.known.contains(uid)) else {
            continue;
        };
        let unread = !fetch.flags().contains(&Flag::Seen);
        let flagged = fetch.flags().contains(&Flag::Flagged);
        if state.unread.contains(uid) != unread || state.flagged.contains(uid) != flagged {
            changes.push(Change::Flags {
                id: uid.to_string(),
                unread,
                flagged: Some(flagged),
            });
            state.unread.set(uid, unread);
            state.flagged.set(uid, flagged);
        }
    }
    Ok(())
}

/// Up to `budget` of the messages below `lo` the state still wants, newest of them first; whether more wait.
/// They are the first `exists - tracked` messages by sequence number.
fn fill(
    link: &mut Link<'_>,
    state: &mut State,
    exists: u32,
    tracked: usize,
    budget: usize,
    heads: &mut Vec<(u32, Header)>,
) -> Result<bool, Error> {
    let below = exists.saturating_sub(u32::try_from(tracked).unwrap_or(u32::MAX));
    if below == 0 && state.lo != 0 {
        state.todo = 0;
    }
    let n = state.todo.min(below).min(u32::try_from(budget).unwrap_or(u32::MAX));
    if n == 0 {
        return Ok(state.todo > 0 && below > 0);
    }
    let lo = state.lo;
    let got = fetch_heads(link, false, &format!("{}:{below}", below - n + 1), |uid| {
        lo == 0 || uid < lo
    })?;
    let (Some(min), Some(max)) = (got.iter().map(|h| h.0).min(), got.iter().map(|h| h.0).max()) else {
        // The server listed nothing where messages should be: stop asking rather than loop.
        state.todo = 0;
        return Ok(false);
    };
    state.lo = min;
    state.hi = state.hi.max(max);
    state.todo = if below == n { 0 } else { state.todo - n };
    heads.extend(got);
    Ok(state.todo > 0)
}

/// The headers of the messages in `set` (UIDs when `by_uid`, else sequence numbers) whose UID passes `keep`, with
/// their previews.
fn fetch_heads(
    link: &mut Link<'_>,
    by_uid: bool,
    set: &str,
    keep: impl Fn(u32) -> bool,
) -> Result<Vec<(u32, Header)>, Error> {
    let fetches = if by_uid {
        link.session.uid_fetch(set, header::ITEMS)
    } else {
        link.session.fetch(set, header::ITEMS)
    }
    .map_err(imap_error)?;
    let mut heads = Vec::new();
    let mut parts = Vec::new();
    for fetch in fetches.iter() {
        let Some(head) = header::header(fetch) else {
            continue;
        };
        let Some(uid) = fetch.uid.filter(|&uid| keep(uid)) else {
            continue;
        };
        if let Some(part) = fetch.bodystructure().and_then(header::text_part) {
            parts.push((uid, part));
        }
        heads.push((uid, head));
    }
    previews(link, &mut heads, &parts, TextPart::budget)?;
    // HTML that spends its start on styles: once more, further, for the previews still empty.
    let empty: Vec<(u32, TextPart)> = parts
        .into_iter()
        .filter(|(uid, part)| part.html && heads.iter().any(|(u, h)| u == uid && h.preview.is_empty()))
        .collect();
    previews(link, &mut heads, &empty, |_| header::FURTHER)?;
    Ok(heads)
}

/// Fills the previews of `parts` from the first `budget` bytes of each, one fetch per section.
fn previews(
    link: &mut Link<'_>,
    heads: &mut [(u32, Header)],
    parts: &[(u32, TextPart)],
    budget: impl Fn(&TextPart) -> usize,
) -> Result<(), Error> {
    let mut groups: BTreeMap<(&str, usize), Vec<(u32, &TextPart)>> = BTreeMap::new();
    for (uid, part) in parts {
        groups
            .entry((part.section.as_str(), budget(part)))
            .or_default()
            .push((*uid, part));
    }
    for ((section, budget), group) in groups {
        let set: Uids = group.iter().map(|(uid, _)| *uid).collect();
        let fetches = link
            .session
            .uid_fetch(set.to_string(), format!("BODY.PEEK[{section}]<0.{budget}>"))
            .map_err(imap_error)?;
        let path = SectionPath::Part(section.split('.').filter_map(|n| n.parse().ok()).collect(), None);
        for fetch in fetches.iter() {
            let (Some(uid), Some(start)) = (fetch.uid, fetch.section(&path)) else {
                continue;
            };
            let part = group.iter().find(|(u, _)| *u == uid).map(|(_, p)| *p);
            let head = heads.iter_mut().find(|(u, _)| *u == uid).map(|(_, h)| h);
            if let (Some(part), Some(head)) = (part, head) {
                head.preview = header::preview(part, start);
            }
        }
    }
    Ok(())
}
