//! The mailbox's own folders, as a sync keeps them: mail folders only, each under its parent, by name. And what each
//! folder holds and what relies on it, for removing the empty ones.

use std::collections::{HashMap, HashSet};

use pmail_core::FolderUse;
use pmail_core::sync::{RemoteFolder, Role};
use roxmltree::Node;

use crate::Error;
use crate::soap::{self, Folder, TYPES, child, is, text};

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

/// The top folders mail programs make for themselves without Exchange marking them as its own, in lower case.
const PROGRAMS: [&str; 22] = [
    "archive",
    "archives",
    "arquivo",
    "arquivo morto",
    "conversation history",
    "deleted items",
    "deleted messages",
    "drafts",
    "histórico de conversa",
    "itens enviados",
    "itens excluídos",
    "junk",
    "junk e-mail",
    "lixeira",
    "lixo eletrônico",
    "mensagens enviadas",
    "outbox",
    "rascunhos",
    "sent",
    "sent items",
    "sent messages",
    "trash",
];

/// `PidTagAttributeHidden`: a folder the mail programs do not show.
const HIDDEN: &str = r#"<t:ExtendedFieldURI PropertyTag="0x10F4" PropertyType="Boolean"/>"#;

/// Every folder with what [`parse_uses`] reads.
#[must_use]
pub fn uses() -> String {
    let fields = [
        "DisplayName",
        "ParentFolderId",
        "FolderClass",
        "TotalCount",
        "ChildFolderCount",
        "DistinguishedFolderId",
    ]
    .map(|name| format!(r#"<t:FieldURI FieldURI="folder:{name}"/>"#))
    .concat();
    soap::envelope(&format!(
        r#"<m:FindFolder Traversal="Deep"><m:FolderShape><t:BaseShape>IdOnly</t:BaseShape><t:AdditionalProperties>{fields}{HIDDEN}</t:AdditionalProperties></m:FolderShape><m:ParentFolderIds><t:DistinguishedFolderId Id="msgfolderroot"/></m:ParentFolderIds></m:FindFolder>"#
    ))
}

/// A folder in the reply to [`uses`].
struct Listed {
    folder: FolderUse,
    parent: String,
    /// The name Exchange gives one of its own (`inbox`).
    known: String,
}

/// The mailbox's folders and what each holds, with the rules in `rules` (a folder's id and the rule's name), and the
/// ids of the ones in Deleted Items, which are not among them.
///
/// # Errors
/// [`Error::Server`] for a refused request, [`Error::Xml`] for a reply that leaves out what tells an empty folder of
/// the person's from any other.
pub fn parse_uses(xml: &str, rules: &[(String, String)]) -> Result<(Vec<FolderUse>, Vec<String>), Error> {
    let doc = soap::parse(xml)?;
    let reply = soap::single(&doc, "FindFolderResponseMessage")?;
    let mut all = reply
        .descendants()
        .filter(|n| is(n, TYPES, "Folders"))
        .flat_map(|folders| folders.children().filter(Node::is_element))
        .map(|n| listed(&n, rules))
        .collect::<Result<Vec<_>, _>>()?;
    let Some(trash) = all
        .iter()
        .find(|f| f.known == "deleteditems")
        .map(|f| f.folder.id.clone())
    else {
        return Err(Error::Xml("o servidor não diz quais pastas são dele".into()));
    };
    let up: HashMap<String, (String, String)> = all
        .iter()
        .map(|f| (f.folder.id.clone(), (f.parent.clone(), f.folder.path.clone())))
        .collect();
    let mut gone = Vec::new();
    for listed in &mut all {
        let mut names = vec![listed.folder.path.clone()];
        let mut at = &listed.parent;
        // The bound only guards a broken reply, as in `mail`.
        for _ in 0..up.len() {
            if *at == trash {
                gone.push(listed.folder.id.clone());
                break;
            }
            let Some((parent, name)) = up.get(at) else {
                break;
            };
            names.push(name.clone());
            at = parent;
        }
        let top = names.len() == 1;
        listed.folder.system |= top && PROGRAMS.contains(&names[0].to_lowercase().as_str());
        names.reverse();
        listed.folder.path = names.join(" / ");
    }
    let kept = all
        .into_iter()
        .map(|f| f.folder)
        .filter(|f| !gone.contains(&f.id))
        .collect();
    Ok((kept, gone))
}

fn listed(node: &Node, rules: &[(String, String)]) -> Result<Listed, Error> {
    let field = |name| child(node, name).map_or_default(|n| text(&n));
    let id = |name| {
        child(node, name)
            .and_then(|n| n.attribute("Id"))
            .map(str::to_owned)
            .ok_or_else(|| Error::Xml(format!("pasta sem {name}")))
    };
    // A count left out is not a zero.
    let count = |name| {
        field(name)
            .trim()
            .parse()
            .map_err(|_| Error::Xml(format!("pasta sem {name}")))
    };
    let own = id("FolderId")?;
    let (known, class) = (field("DistinguishedFolderId"), field("FolderClass"));
    let hidden = child(node, "ExtendedProperty")
        .and_then(|p| child(&p, "Value"))
        .is_some_and(|v| text(&v).trim() == "true");
    Ok(Listed {
        folder: FolderUse {
            path: field("DisplayName"),
            system: !known.is_empty() || hidden || !(class.is_empty() || class == "IPF.Note"),
            messages: count("TotalCount")?,
            subfolders: count("ChildFolderCount")?,
            rules: rules
                .iter()
                .filter(|(folder, _)| *folder == own)
                .map(|(_, rule)| rule.clone())
                .collect(),
            id: own,
        },
        parent: id("ParentFolderId")?,
        known,
    })
}
