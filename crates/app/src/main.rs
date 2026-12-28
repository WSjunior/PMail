//! PMail's one binary, which runs as either of its two processes (see `docs/architecture.md`):
//!
//! - `pmail`: the window, over the profile's service, which it starts when none runs; `--sample` opens it over the
//!   sample mailbox and an empty profile, to try the app without touching the accounts;
//! - `pmail --background`: the service, with the tray icon and the notifications (how the login entry starts it);
//! - `pmail --headless`: the service alone, for a machine with no screen.
//!
//! A first argument that names a command (`pmail buscar fatura`, see [`cli`]) runs it in the service, started when
//! none runs, prints its answer and ends: how agents work the mailbox.

// A release build on Windows is a windowed program: no console opens beside it, at login or from a shortcut.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::process::ExitCode;

use pmail_app::desktop::autostart;
use pmail_app::service::{self, Kind};
use pmail_app::{cli, link, shell};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |option: &str| args.iter().any(|arg| arg == option);
    if args.first().is_some_and(|first| cli::is_command(first)) {
        command(&args)
    } else if has("--headless") {
        service::run(Kind::Headless)
    } else if has("--sample") {
        shell::run(true)
    } else if has(autostart::BACKGROUND) {
        service::run(Kind::Desktop)
    } else {
        shell::run(false)
    }
}

/// Runs the command `args` in the profile's service and prints its answer: on stdout when it worked, else on stderr
/// with a failing exit.
fn command(args: &[String]) -> ExitCode {
    // The usage needs no mailbox: no service starts for it.
    if args[0] == "ajuda" {
        print!("{}", cli::HELP);
        return ExitCode::SUCCESS;
    }
    let Some(folder) = pmail_store::profile() else {
        eprintln!("erro: não há pasta de perfil (HOME ou APPDATA)");
        return ExitCode::FAILURE;
    };
    match link::command(&folder, args) {
        Ok(answer) if answer.ok => {
            println!("{}", answer.text);
            ExitCode::SUCCESS
        }
        Ok(answer) => {
            eprintln!("{}", answer.text);
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("erro: {error}");
            ExitCode::FAILURE
        }
    }
}
