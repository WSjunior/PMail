//! Whether whoever asks for an alert may write in the profile. An alert runs a program outside whatever sandbox the
//! command was asked from, and any process of the person's reaches the service's socket: an agent kept from writing
//! outside its folder, as the assistant's Codex is, is kept from making alerts too, whatever its shell does.
//!
//! The command leaves what it asks in a file of the profile, and the service takes it from there.

use std::io;
use std::path::Path;

const FILE: &str = "alert.ask";

fn words(args: &[String]) -> io::Result<String> {
    Ok(serde_json::to_string(args)?)
}

/// Leaves the command `args` in the profile in `folder`, before it is asked of the service.
///
/// # Errors
/// When the profile cannot be written.
pub fn leave(folder: &Path, args: &[String]) -> io::Result<()> {
    std::fs::write(folder.join(FILE), words(args)?)
}

/// Whether the command `args` was left in the profile; it counts once.
#[must_use]
pub fn taken(folder: &Path, args: &[String]) -> bool {
    let file = folder.join(FILE);
    let left = std::fs::read_to_string(&file);
    std::fs::remove_file(&file).is_ok() && matches!((left, words(args)), (Ok(left), Ok(asked)) if left == asked)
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
        assert!(!taken(folder.path(), &args[..1]));

        leave(folder.path(), &args).unwrap();
        assert!(taken(folder.path(), &args));
        assert!(!taken(folder.path(), &args));
    }
}
