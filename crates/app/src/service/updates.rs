//! The service's own update: a look at the release every minute, the new binary put in place, and the profile handed
//! to it. An open window does not hold it back: it stays on screen, finds the new service, and offers to restart.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError};

use super::{Kind, Service, lock};
use crate::desktop::{Event, autostart};
use crate::instance::{self, Claim};
use crate::prefs::Updates;
use crate::source::Accounts as _;
use crate::update::{self, Error, Offer, Stage};

/// What the updates are asked.
pub enum Job {
    /// The window's "Instalar": put the version found in place now.
    Install,
    /// The binary on disk is already a later version: restart into it.
    Renew,
}

/// Looks for a new version every minute and does what is asked in between. With the setting on, a new version installs
/// on its own; otherwise, or when PMail cannot replace its binary, the windows offer it.
pub fn run(service: &Arc<Service>, asked: &Receiver<Job>) {
    let Some(exe) = service.exe.clone() else {
        return;
    };
    let mut found: Option<Offer> = None;
    // A version that did not run here: not tried again on its own.
    let mut refused = String::new();
    let mut unreachable = false;
    loop {
        // First a pause: a release whose binary says another version than its manifest is not a tight loop.
        let installs = match asked.recv_timeout(update::EVERY) {
            Ok(Job::Renew) => {
                if let Err(error) = hand_over(service, &exe, None) {
                    eprintln!("pmail: a versão instalada não abriu: {error}");
                }
                continue;
            }
            Ok(Job::Install) => true,
            Err(RecvTimeoutError::Timeout) => {
                let look = update::check();
                match &look {
                    // Once per outage, not once a minute.
                    Err(error) if !unreachable => eprintln!("pmail: no update check: {error}"),
                    _ => {}
                }
                unreachable = look.is_err();
                let Ok(Some(offer)) = look else {
                    continue;
                };
                if offer.version == refused {
                    continue;
                }
                let installable = update::writable(&exe);
                let installs = installable && service.profile.prefs().updates == Updates::Install;
                if !installs {
                    service.set_stage(Some(Stage::Available {
                        version: offer.version.clone(),
                        installable,
                    }));
                }
                found = Some(offer);
                installs
            }
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let Some(offer) = found.as_ref().filter(|_| installs) else {
            continue;
        };
        service.set_stage(Some(Stage::Installing(offer.version.clone())));
        let done = place(&exe, offer).and_then(|old| {
            eprintln!("pmail: atualizando para {}", offer.version);
            hand_over(service, &exe, Some(&old))
        });
        if let Err(error) = done {
            eprintln!("pmail: a versão {} não entrou: {error}", offer.version);
            // A download cut short is tried again; a binary that does not match or run is not.
            if !matches!(error, Error::Network(_)) {
                refused.clone_from(&offer.version);
            }
            service.set_stage(Some(Stage::Failed(error.to_string())));
        }
    }
}

/// Downloads `offer` over `exe`, leaving the previous binary there when the new one does not run; where the previous
/// one is kept.
fn place(exe: &Path, offer: &Offer) -> Result<PathBuf, Error> {
    let old = update::swap(exe, &update::download(offer)?, &offer.sha256)?;
    update::try_out(exe).inspect_err(|_| back(exe, &old))?;
    Ok(old)
}

fn back(exe: &Path, old: &Path) {
    if let Err(error) = update::rollback(exe, old) {
        eprintln!("pmail: o PMail anterior não voltou ao lugar: {error}");
    }
}

/// Hands the profile to the binary now in `exe`, once no request nor alert is under way: this service stops syncing,
/// lets the profile and the tray go, starts the new one and waits for its sign of life, then ends. One that does not
/// come up is replaced by `old`, the binary kept, and this service carries on.
fn hand_over(service: &Arc<Service>, exe: &Path, old: Option<&Path>) -> Result<(), Error> {
    let _delivering = lock(&service.alerting);
    let Some(mut serving) = lock(&service.serving).take() else {
        return Ok(());
    };
    serving.finish();
    service.profile.pause();
    if service.kind == Kind::Headless {
        become_new(serving, exe);
    }
    drop(lock(&service.tray).take());
    serving.hand_over();
    serving.stop();
    // Each window hears its line end, and waits for the next service.
    service.windows.close();
    let session = lock(&service.session).clone();
    let started = update::start_and_wait(exe, |start| {
        start.arg(autostart::BACKGROUND);
        session.place(start);
    });
    let Err(error) = started else {
        let _ = service.events.send_blocking(Event::Quit);
        return Ok(());
    };
    if let Some(old) = old {
        back(exe, old);
    }
    match instance::claim(&service.folder) {
        Ok(Claim::First(primary)) => {
            *lock(&service.serving) = Some(primary.serve(service.clone()));
            service.profile.resume();
            service.start_tray();
            Err(error)
        }
        // Another service took the profile meanwhile: this one has nothing left to do.
        Ok(Claim::Handed) | Err(_) => {
            let _ = service.events.send_blocking(Event::Quit);
            Err(error)
        }
    }
}

/// Becomes the binary now in `exe`, in this same process: a service manager started this one and keeps following it.
/// When that fails the process ends, for the manager to start it again.
#[cfg(unix)]
fn become_new(mut serving: instance::Serving, exe: &Path) -> ! {
    serving.hand_over();
    let error = std::os::unix::process::CommandExt::exec(std::process::Command::new(exe).arg("--headless"));
    eprintln!("pmail: a versão nova não abriu ({error})");
    std::process::exit(1)
}

/// Ends for whatever started this service to start it again: Windows has no way to become another program.
#[cfg(not(unix))]
fn become_new(serving: instance::Serving, _exe: &Path) -> ! {
    serving.stop();
    eprintln!("pmail: reinicie o PMail para usar a versão nova");
    std::process::exit(1)
}
