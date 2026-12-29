//! What a folder holds and what relies on it, as its server says at the moment of asking: what decides whether an
//! empty one may go.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FolderUse {
    pub id: String,
    /// The names from the top folder down, joined by ` / `.
    pub path: String,
    /// Made by the server or by a mail program for its own use, not by the person.
    pub system: bool,
    pub messages: u32,
    /// Folders of any kind right under it.
    pub subfolders: u32,
    /// The names of the server's rules that name it.
    pub rules: Vec<String>,
}

impl FolderUse {
    /// Why the folder stays, in the person's words; none for one of theirs that is empty and that no rule names.
    #[must_use]
    pub fn kept(&self) -> Option<String> {
        let mut why = Vec::new();
        if self.system {
            why.push("pasta do sistema".to_owned());
        }
        if self.messages > 0 {
            why.push(format!("tem {} mensagem(ns)", self.messages));
        }
        if self.subfolders > 0 {
            why.push(format!("tem {} subpasta(s)", self.subfolders));
        }
        if !self.rules.is_empty() {
            why.push(format!("usada pelo filtro {}", self.rules.join(", ")));
        }
        (!why.is_empty()).then(|| why.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_empty_folder_of_the_persons_that_no_rule_names_may_go() {
        let empty = FolderUse::default();
        assert_eq!(empty.kept(), None);
        for used in [
            FolderUse {
                system: true,
                ..empty.clone()
            },
            FolderUse {
                messages: 1,
                ..empty.clone()
            },
            FolderUse {
                subfolders: 1,
                ..empty.clone()
            },
            FolderUse {
                rules: vec!["Builds".into()],
                ..empty
            },
        ] {
            assert!(used.kept().is_some(), "{used:?}");
        }
    }
}
