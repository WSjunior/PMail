//! Whether whoever asks for an alert may write in the profile. An alert runs a program outside whatever sandbox the
//! command was asked from, and any process of the person's reaches the service's socket: an agent kept from writing
//! outside its folder, as the assistant's Codex is, is kept from making alerts too, whatever its shell does.
//!
//! The command leaves what it asks in a file of the profile, and the service takes it from there.

use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::io;
use std::path::{Path, PathBuf};

fn words(args: &[String]) -> io::Result<String> {
    Ok(serde_json::to_string(args)?)
}

/// The file of one command, so two asked at once do not take each other's.
fn file(folder: &Path, words: &str) -> PathBuf {
    let mut hasher = DefaultHasher::new();
    words.hash(&mut hasher);
    folder.join(format!("alert-{:016x}.ask", hasher.finish()))
}

/// Leaves the command `args` in the profile in `folder`, before it is asked of the service.
///
/// # Errors
/// When the profile cannot be written.
pub fn leave(folder: &Path, args: &[String]) -> io::Result<()> {
    let words = words(args)?;
    std::fs::write(file(folder, &words), words)
}

/// Whether the command `args` was left in the profile; it counts once.
#[must_use]
pub fn taken(folder: &Path, args: &[String]) -> bool {
    let Ok(asked) = words(args) else {
        return false;
    };
    let file = file(folder, &asked);
    let left = std::fs::read_to_string(&file);
    std::fs::remove_file(&file).is_ok() && left.is_ok_and(|left| left == asked)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_counts_once_and_only_as_it_was_left() {
        let folder = tempfile::tempdir().unwrap();
        let args = ["aviso".to_owned(), "criar".to_owned()];
        assert!(!taken(folder.path(), &args));

        leave(folder.path(), &args).unwrap();
        leave(folder.path(), &args[..1]).unwrap();
        assert!(!taken(folder.path(), &args[1..]));
        assert!(taken(folder.path(), &args));
        assert!(!taken(folder.path(), &args));
    }
}
