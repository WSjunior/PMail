//! The release this build is, comparable with the published one: the crate's version and the number of commits
//! (`0.1.0.412`). Without git (a source archive) it is the version alone, older than any release, so the updater
//! offers the published one.

use std::process::Command;

/// Read only: without `--no-optional-locks`, git may rewrite the repository's index from the build.
fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .arg("--no-optional-locks")
        .args(args)
        .output()
        .ok()
        .filter(|out| out.status.success())?;
    Some(String::from_utf8(out.stdout).ok()?.trim().to_owned()).filter(|text| !text.is_empty())
}

fn main() {
    let version = env!("CARGO_PKG_VERSION");
    // Set in the environment, it names the release outright: a build to try an update against.
    let release = std::env::var("PMAIL_RELEASE")
        .ok()
        .filter(|r| !r.is_empty())
        .unwrap_or_else(|| {
            git(&["rev-list", "--count", "HEAD"]).map_or_else(|| version.to_owned(), |n| format!("{version}.{n}"))
        });
    println!("cargo:rustc-env=PMAIL_RELEASE={release}");
    println!("cargo:rerun-if-env-changed=PMAIL_RELEASE");
    println!("cargo:rerun-if-changed=build.rs");
    // A new commit changes the count: follow HEAD and the branch it points at.
    if let Some(head) = git(&["rev-parse", "--git-path", "HEAD"]) {
        println!("cargo:rerun-if-changed={head}");
    }
    if let Some(branch) = git(&["symbolic-ref", "-q", "HEAD"]).and_then(|r| git(&["rev-parse", "--git-path", &r])) {
        println!("cargo:rerun-if-changed={branch}");
    }
}
