//! PMail's one binary, which runs as either of its two processes (see `docs/architecture.md`):
//!
//! - `pmail`: the window, over the profile's service, which it starts when none runs; `--sample` opens it over the
//!   sample mailbox and an empty profile, to try the app without touching the accounts;
//! - `pmail --background`: the service, with the tray icon and the notifications (how the login entry starts it);
//! - `pmail --headless`: the service alone, for a machine with no screen.
//!
//! A first argument that names a command (`pmail buscar fatura`, see [`cli`]) runs it in the service, started when
//! none runs, prints its answer and ends: how agents work the mailbox. A word that is neither is refused, never taken
//! for a request to open the window.

// A release build on Windows is a windowed program: no console opens beside it, at login or from a shortcut.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::process::ExitCode;

use pmail_app::cli::{self, Launch};
use pmail_app::service::{self, Kind};
use pmail_app::{link, shell, update};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match cli::launch(&args) {
        Launch::Window => shell::run(false),
        Launch::Sample => shell::run(true),
        Launch::Background => service::run(Kind::Desktop),
        Launch::Headless => service::run(Kind::Headless),
        Launch::Command => command(&args),
        Launch::Help => {
            println!("{}", cli::HELP);
            ExitCode::SUCCESS
        }
        Launch::Version => {
            println!("pmail {}", update::CURRENT);
            ExitCode::SUCCESS
        }
        Launch::Unknown(word) => {
            eprintln!("erro: comando desconhecido: {word}. Veja pmail ajuda.");
            ExitCode::FAILURE
        }
    }
}

/// Runs the command `args` in the profile's service and prints its answer: on stdout when it worked, else on stderr
/// with a failing exit.
fn command(args: &[String]) -> ExitCode {
    let Some(folder) = pmail_store::profile() else {
        eprintln!("erro: não há pasta de perfil (HOME ou APPDATA)");
        return ExitCode::FAILURE;
    };
    if cli::alerts::changes(args) {
        if std::env::var_os(pmail_app::assistant::ENV).is_some() {
            eprintln!("erro: o assistente do PMail não cria nem apaga avisos; use pmail aviso num terminal");
            return ExitCode::FAILURE;
        }
        // The service is what refuses, when it finds nothing.
        let _ = std::fs::create_dir_all(&folder).and_then(|()| pmail_app::alerts::consent::leave(&folder, args));
    }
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
