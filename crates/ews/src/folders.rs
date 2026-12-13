//! The mailbox's own folders, as a sync keeps them: mail folders only, each under its parent, by name.

use std::collections::{HashMap, HashSet};

use pmail_core::sync::{RemoteFolder, Role};

use crate::soap::Folder;

/// The mail folders a sync keeps, depth first and by name: all but `hidden` (the Outbox) and whatever lies under
/// `gone` (Deleted Items), each with the role `roles` gives its id. A folder whose parent is outside the list (the
/// mailbox's top folder) has none.
#[must_use]
pub fn remote(all: Vec<Folder>, roles: &[(String, Role)], hidden: &[String], gone: &[String]) -> Vec<RemoteFolder> {
    ordered(&mail(all, hidden, gone))
        .into_iter()
        .map(|(f, _, parent)| RemoteFolder {
            id: f.id.clone(),
            parent: parent.map(str::to_owned),
            name: f.name.clone(),
            role: roles.iter().find(|(id, _)| *id == f.id).map(|(_, role)| *role),
            unread: f.unread,
            total: f.total,
        })
        .collect()
}

/// The mail folders (`IPF.Note`, or no class) but `hidden` and whatever lies under `gone`.
fn mail(all: Vec<Folder>, hidden: &[String], gone: &[String]) -> Vec<Folder> {
    let hidden: HashSet<&str> = hidden.iter().map(String::as_str).collect();
    let parents: HashMap<String, String> = all.iter().map(|f| (f.id.clone(), f.parent.clone())).collect();
    let under_gone = |id: &str| {
        let mut at = parents.get(id);
        // A folder's chain of parents is as long as the mailbox is deep; the bound only guards a broken reply.
        for _ in 0..parents.len() {
            match at {
                Some(parent) if gone.contains(parent) => return true,
                Some(parent) => at = parents.get(parent),
                None => return false,
            }
        }
        false
    };
    all.into_iter()
        .filter(|f| (f.class.is_empty() || f.class.starts_with("IPF.Note")) && !hidden.contains(f.id.as_str()))
        .filter(|f| !under_gone(&f.id))
        .collect()
}

/// The folders depth first and by name, each with its depth and its parent among them.
fn ordered(mail: &[Folder]) -> Vec<(&Folder, u32, Option<&str>)> {
    let ids: HashSet<&str> = mail.iter().map(|f| f.id.as_str()).collect();
    let mut children: HashMap<&str, Vec<&Folder>> = HashMap::new();
    for f in mail {
        let parent = if ids.contains(f.parent.as_str()) {
            f.parent.as_str()
        } else {
            ""
        };
        children.entry(parent).or_default().push(f);
    }
    for list in children.values_mut() {
        list.sort_by_key(|f| f.name.to_lowercase());
    }
    let mut entries = Vec::with_capacity(mail.len());
    walk(&children, "", 0, &mut entries);
    entries
}

fn walk<'a>(
    children: &HashMap<&str, Vec<&'a Folder>>,
    parent: &str,
    depth: u32,
    entries: &mut Vec<(&'a Folder, u32, Option<&'a str>)>,
) {
    for f in children.get(parent).map_or(&[][..], Vec::as_slice) {
        entries.push((f, depth, (depth > 0).then_some(f.parent.as_str())));
        walk(children, &f.id, depth + 1, entries);
    }
}
