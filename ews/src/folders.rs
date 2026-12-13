//! The mailbox's own folders as the sidebar lists them: mail folders only, each under its parent, by name.

use std::collections::{HashMap, HashSet};

use crate::soap::Folder;

/// One folder in the sidebar's order.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Entry {
    pub id: String,
    pub name: String,
    /// How far under a top folder it sits: 0 for a top one.
    pub depth: u32,
    pub unread: u32,
}

/// The mail folders but `hidden` (the ones the sidebar has its own row for), depth first and by name. A folder whose
/// parent is hidden or outside the list is a top one.
#[must_use]
pub fn tree(all: Vec<Folder>, hidden: &[String]) -> Vec<Entry> {
    let hidden: HashSet<&str> = hidden.iter().map(String::as_str).collect();
    let mail: Vec<Folder> = all
        .into_iter()
        .filter(|f| (f.class.is_empty() || f.class.starts_with("IPF.Note")) && !hidden.contains(f.id.as_str()))
        .collect();
    let ids: HashSet<&str> = mail.iter().map(|f| f.id.as_str()).collect();
    let mut children: HashMap<&str, Vec<&Folder>> = HashMap::new();
    for f in &mail {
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

fn walk(children: &HashMap<&str, Vec<&Folder>>, parent: &str, depth: u32, entries: &mut Vec<Entry>) {
    for f in children.get(parent).map_or(&[][..], Vec::as_slice) {
        entries.push(Entry {
            id: f.id.clone(),
            name: f.name.clone(),
            depth,
            unread: f.unread,
        });
        walk(children, &f.id, depth + 1, entries);
    }
}
