//! A server's `LIST` as the store's folders: roles from SPECIAL-USE (RFC 6154), or from common names when the
//! server marks none; `\Noselect` containers (Gmail's `[Gmail]`) left out with their children kept.

use imap_proto::NameAttribute;
use pmail_core::sync::{RemoteFolder, Role};

/// What `LIST` says of a mailbox that matters here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mark {
    Use(Role),
    /// A special use that is no role: Gmail's `\Flagged` and `\Important`.
    OtherUse,
    NoSelect,
}

/// A mailbox as `LIST` names it, with its counts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Listed {
    /// As the server writes it, in modified UTF-7.
    pub raw: String,
    pub delimiter: Option<String>,
    pub marks: Vec<Mark>,
    pub unread: u32,
    pub total: u32,
}

/// The marks a `LIST` attribute gives.
pub(crate) fn mark(attribute: &NameAttribute<'_>) -> Option<Mark> {
    Some(match attribute {
        NameAttribute::All => Mark::Use(Role::All),
        NameAttribute::Archive => Mark::Use(Role::Archive),
        NameAttribute::Drafts => Mark::Use(Role::Drafts),
        NameAttribute::Junk => Mark::Use(Role::Junk),
        NameAttribute::Sent => Mark::Use(Role::Sent),
        NameAttribute::Trash => Mark::Use(Role::Trash),
        NameAttribute::Flagged => Mark::OtherUse,
        NameAttribute::NoSelect => Mark::NoSelect,
        NameAttribute::Extension(name) => {
            let name = name.to_ascii_lowercase();
            match name.as_str() {
                "\\important" => Mark::OtherUse,
                "\\nonexistent" => Mark::NoSelect,
                _ => return None,
            }
        }
        _ => return None,
    })
}

/// Whether a mailbox can be selected at all.
pub(crate) fn selectable(listed: &Listed) -> bool {
    !listed.marks.contains(&Mark::NoSelect)
}

/// The names a role goes by on servers without SPECIAL-USE, as Thunderbird and the common servers spell them.
const NAMES: &[(Role, &[&str])] = &[
    (
        Role::Sent,
        &[
            "sent",
            "sent items",
            "sent messages",
            "sent mail",
            "enviados",
            "itens enviados",
        ],
    ),
    (Role::Drafts, &["drafts", "draft", "rascunhos"]),
    (
        Role::Trash,
        &["trash", "deleted items", "deleted messages", "lixeira", "lixo"],
    ),
    (Role::Archive, &["archive", "archives", "arquivo", "arquivos"]),
    (
        Role::Junk,
        &["junk", "spam", "junk e-mail", "junk email", "lixo eletrônico"],
    ),
];

/// The folders to keep, in `LIST` order.
pub(crate) fn folders(listed: &[Listed]) -> Vec<RemoteFolder> {
    let special = listed
        .iter()
        .any(|l| l.marks.iter().any(|m| matches!(m, Mark::Use(_) | Mark::OtherUse)));
    let mut out: Vec<RemoteFolder> = listed
        .iter()
        .filter(|l| selectable(l))
        .map(|l| {
            let role = if l.raw.eq_ignore_ascii_case("INBOX") {
                Some(Role::Inbox)
            } else {
                l.marks.iter().find_map(|m| match m {
                    Mark::Use(role) => Some(*role),
                    _ => None,
                })
            };
            RemoteFolder {
                id: l.raw.clone(),
                parent: parent(l, listed),
                name: name(l),
                role,
                unread: l.unread,
                total: l.total,
            }
        })
        .collect();
    if !special {
        for (role, names) in NAMES {
            if out.iter().any(|f| f.role == Some(*role)) {
                continue;
            }
            let found = out
                .iter_mut()
                .find(|f| f.role.is_none() && names.iter().any(|n| bare(&f.id, listed).eq_ignore_ascii_case(n)));
            if let Some(folder) = found {
                folder.role = Some(*role);
            }
        }
    }
    out
}

/// The last segment of the path, decoded from modified UTF-7.
fn name(listed: &Listed) -> String {
    let last = match listed.delimiter.as_deref() {
        Some(d) if !d.is_empty() => listed.raw.rsplit(d).next().unwrap_or(&listed.raw),
        _ => &listed.raw,
    };
    utf7_imap::decode_utf7_imap(last.to_owned())
}

/// The nearest ancestor that is a folder itself; none for a top folder or one under containers only.
fn parent(listed: &Listed, all: &[Listed]) -> Option<String> {
    let delimiter = listed.delimiter.as_deref().filter(|d| !d.is_empty())?;
    let mut path = listed.raw.as_str();
    while let Some((up, _)) = path.rsplit_once(delimiter) {
        if all.iter().any(|l| l.raw == up && selectable(l)) {
            return Some(up.to_owned());
        }
        path = up;
    }
    None
}

/// A folder's name without the `INBOX.` (or `INBOX/`) prefix servers like Courier and Dovecot put on every
/// folder, decoded: what the fallback names are compared with.
fn bare(raw: &str, all: &[Listed]) -> String {
    let delimiter = all
        .iter()
        .find(|l| l.raw == raw)
        .and_then(|l| l.delimiter.clone())
        .unwrap_or_default();
    let stripped = raw
        .get(..5)
        .filter(|p| !delimiter.is_empty() && p.eq_ignore_ascii_case("INBOX"))
        .and_then(|_| raw[5..].strip_prefix(delimiter.as_str()))
        .unwrap_or(raw);
    utf7_imap::decode_utf7_imap(stripped.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(raw: &str, marks: &[Mark]) -> Listed {
        Listed {
            raw: raw.to_owned(),
            delimiter: Some("/".to_owned()),
            marks: marks.to_vec(),
            unread: 0,
            total: 0,
        }
    }

    #[test]
    fn gmail_roles_come_from_special_use_and_its_container_is_no_folder() {
        let folders = folders(&[
            listed("INBOX", &[]),
            listed("[Gmail]", &[Mark::NoSelect]),
            listed("[Gmail]/Todos os e-mails", &[Mark::Use(Role::All)]),
            listed("[Gmail]/E-mails enviados", &[Mark::Use(Role::Sent)]),
            listed("[Gmail]/Lixeira", &[Mark::Use(Role::Trash)]),
            listed("[Gmail]/Importante", &[Mark::OtherUse]),
            listed("[Gmail]/Com estrela", &[Mark::OtherUse]),
            listed("Arquivo", &[]),
        ]);

        let roles: Vec<(&str, Option<Role>, Option<&str>)> = folders
            .iter()
            .map(|f| (f.id.as_str(), f.role, f.parent.as_deref()))
            .collect();
        assert_eq!(
            roles,
            [
                ("INBOX", Some(Role::Inbox), None),
                ("[Gmail]/Todos os e-mails", Some(Role::All), None),
                ("[Gmail]/E-mails enviados", Some(Role::Sent), None),
                ("[Gmail]/Lixeira", Some(Role::Trash), None),
                ("[Gmail]/Importante", None, None),
                ("[Gmail]/Com estrela", None, None),
                // A server with special use names its archive itself: a label called so is just a label.
                ("Arquivo", None, None),
            ]
        );
        assert_eq!(folders[1].name, "Todos os e-mails");
    }

    #[test]
    fn without_special_use_roles_come_from_common_names_under_the_inbox_prefix_too() {
        let dotted = |raw: &str| Listed {
            delimiter: Some(".".to_owned()),
            ..listed(raw, &[])
        };
        let folders = folders(&[
            dotted("INBOX"),
            dotted("INBOX.Itens Enviados"),
            dotted("INBOX.Rascunhos"),
            dotted("INBOX.Lixeira"),
            dotted("INBOX.Spam"),
            dotted("INBOX.Arquivo"),
            dotted("INBOX.Projetos"),
        ]);

        let roles: Vec<Option<Role>> = folders.iter().map(|f| f.role).collect();
        assert_eq!(
            roles,
            [
                Some(Role::Inbox),
                Some(Role::Sent),
                Some(Role::Drafts),
                Some(Role::Trash),
                Some(Role::Junk),
                Some(Role::Archive),
                None
            ]
        );
        assert_eq!(folders[1].parent.as_deref(), Some("INBOX"));
        assert_eq!(folders[1].name, "Itens Enviados");
    }

    #[test]
    fn a_child_of_a_container_hangs_from_the_nearest_real_folder() {
        let folders = folders(&[
            listed("Work", &[]),
            listed("Work/2024", &[Mark::NoSelect]),
            listed("Work/2024/Q1", &[]),
            listed("Box", &[Mark::NoSelect]),
            listed("Box/Inner", &[]),
        ]);

        let tree: Vec<(&str, Option<&str>)> = folders.iter().map(|f| (f.id.as_str(), f.parent.as_deref())).collect();
        assert_eq!(
            tree,
            [("Work", None), ("Work/2024/Q1", Some("Work")), ("Box/Inner", None)]
        );
    }

    #[test]
    fn names_are_decoded_from_modified_utf7() {
        let folders = folders(&[listed("Pessoal/Reuni&APU-es", &[]), listed("Pessoal", &[])]);

        assert_eq!(folders[0].name, "Reuniões");
        assert_eq!(folders[0].parent.as_deref(), Some("Pessoal"));
    }
}
