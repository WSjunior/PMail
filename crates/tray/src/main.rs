//! `pmail-tray`: PMail's icon in the system tray, the inbox watch behind it and its notifications. Linux only.
//!
//! `pmail-tray` runs the tray (one per session; a second start exits quietly). `--autostart` makes it start at login
//! and `--no-autostart` stops that.

mod autostart;
mod badge;
mod click;
mod cycle;
mod error;
mod inbox;
#[cfg(target_os = "linux")]
mod indicator;
mod instance;
#[cfg(target_os = "linux")]
mod notify;
mod open;
#[cfg(target_os = "linux")]
mod poll;
mod status;
#[cfg(target_os = "linux")]
mod tray;

use std::process::ExitCode;

const USAGE: &str = "uso: pmail-tray [--autostart | --no-autostart]\n\
\n\
  (sem opções)     mostra o PMail na bandeja e avisa quando chegam e-mails\n\
  --autostart      inicia a bandeja ao entrar na sessão\n\
  --no-autostart   deixa de iniciar a bandeja ao entrar na sessão\n";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        [] => run(),
        ["--autostart"] => match autostart::enable() {
            Ok(path) => {
                println!(
                    "A bandeja do PMail vai iniciar ao entrar na sessão ({}).",
                    path.display()
                );
                ExitCode::SUCCESS
            }
            Err(e) => fail(&format!("não ativei o início automático: {e}")),
        },
        ["--no-autostart"] => match autostart::disable() {
            Ok(true) => {
                println!("A bandeja do PMail não vai mais iniciar ao entrar na sessão.");
                ExitCode::SUCCESS
            }
            Ok(false) => {
                println!("O início automático da bandeja do PMail já estava desativado.");
                ExitCode::SUCCESS
            }
            Err(e) => fail(&format!("não desativei o início automático: {e}")),
        },
        ["--help" | "-h"] => {
            print!("{USAGE}");
            ExitCode::SUCCESS
        }
        _ => {
            eprint!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

fn fail(message: &str) -> ExitCode {
    eprintln!("pmail-tray: {message}");
    ExitCode::FAILURE
}

#[cfg(not(target_os = "linux"))]
fn run() -> ExitCode {
    fail("a bandeja do PMail só funciona no Linux")
}

#[cfg(target_os = "linux")]
fn run() -> ExitCode {
    // Held until the process ends.
    let _lock = match instance::claim(&instance::lock_path(|name| std::env::var_os(name))) {
        Ok(Some(lock)) => lock,
        Ok(None) => return ExitCode::SUCCESS,
        Err(e) => return fail(&format!("lock file: {e}")),
    };
    let notifier = match notify::Notifier::connect(open::open_in_background) {
        Ok(notifier) => Some(notifier),
        Err(e) => {
            eprintln!("pmail-tray: no notifications: {e}");
            None
        }
    };
    if let Err(e) = indicator::load() {
        // As PDesk does: without the library there is no icon, but the inbox is still watched.
        eprintln!("pmail-tray: no tray icon, the appindicator library did not load ({e})");
        let (_check, checks) = std::sync::mpsc::channel();
        poll::run(&checks, |_| {}, notifier.as_ref());
        return ExitCode::SUCCESS;
    }
    match tray::run(notifier) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail(&e.to_string()),
    }
}
