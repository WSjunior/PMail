//! The profile's [`Organizations`]: an Exchange account's administration settings are kept as the pref
//! `admin.<account id>` (JSON; empty when turned off), and its organization is reached with the account's own login.

use std::sync::{Arc, Mutex, PoisonError};

use pmail_admin::{Admin, Login};
use pmail_store::Server;

use super::{Profile, password};
use crate::organization::{AdminConfig, Certificate, Organization, Organizations};
use crate::source::{Failure, say};

/// The organizations reached: the account, the settings it was reached with, and the session.
#[derive(Default)]
pub(super) struct Reached(Mutex<Vec<(i64, AdminConfig, Arc<Admin>)>>);

fn key(account: i64) -> String {
    format!("admin.{account}")
}

impl Profile {
    /// The login of an Exchange account: its user name and kept password.
    fn exchange_login(&self, account: i64) -> Result<Login, Failure> {
        let accounts = self.store().accounts().map_err(say)?;
        let account = accounts
            .iter()
            .find(|a| a.id == account)
            .ok_or("A conta não existe mais.")?;
        let Server::Exchange { username, .. } = &account.server else {
            return Err("Só contas do Exchange são administradas.".into());
        };
        let (origin, user) = account
            .server
            .logins(&account.email)
            .into_iter()
            .next()
            .ok_or("A conta não tem login.")?;
        let password = password(self.store(), &origin, &user)?;
        Ok(Login::of(username, &password))
    }
}

impl Organizations for Profile {
    fn administered(&self) -> Vec<(i64, String)> {
        self.store()
            .accounts()
            .unwrap_or_default()
            .into_iter()
            .filter(|a| matches!(a.server, Server::Exchange { .. }))
            .filter(|a| self.config(a.id).is_some_and(|c| c.ready()))
            .map(|a| (a.id, a.name))
            .collect()
    }

    fn organization(&self, account: i64) -> Result<Arc<dyn Organization>, Failure> {
        let config = self
            .config(account)
            .filter(AdminConfig::ready)
            .ok_or("A administração desta conta não está configurada.")?;
        // The login is read each time: a password changed in the account's settings reaches the organization anew.
        let login = self.exchange_login(account)?;
        let mut reached = self.admins.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, _, admin)) = reached
            .iter()
            .find(|(id, kept, admin)| *id == account && *kept == config && *admin.login() == login)
        {
            return Ok(admin.clone());
        }
        let admin = Arc::new(Admin::new(config.clone(), login).map_err(say)?);
        reached.retain(|(id, _, _)| *id != account);
        reached.push((account, config, admin.clone()));
        Ok(admin)
    }

    fn config(&self, account: i64) -> Option<AdminConfig> {
        let kept = self.store().pref(&key(account)).ok().flatten()?;
        serde_json::from_str(&kept).ok()
    }

    fn save_config(&self, account: i64, config: Option<&AdminConfig>) -> Result<(), Failure> {
        let value = match config {
            Some(config) => serde_json::to_string(config).map_err(say)?,
            None => String::new(),
        };
        self.store().set_pref(&key(account), &value).map_err(say)?;
        self.admins
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|(id, _, _)| *id != account);
        Ok(())
    }

    fn certificate(&self, controller: &str) -> Result<Certificate, Failure> {
        if controller.trim().is_empty() {
            return Err("Digite o endereço do controlador de domínio.".into());
        }
        pmail_admin::detect::certificate(controller).map_err(say)
    }

    fn detect(&self, account: i64, controller: &str, pin: &str) -> Result<AdminConfig, Failure> {
        let login = self.exchange_login(account)?;
        pmail_admin::detect::detect(controller, pin, &login).map_err(say)
    }

    fn test(&self, account: i64, config: &AdminConfig) -> Result<(), Failure> {
        let admin = Admin::new(config.clone(), self.exchange_login(account)?).map_err(say)?;
        let reach = admin.reach();
        match (reach.directory, reach.exchange) {
            (Ok(()), Ok(())) => Ok(()),
            (Err(directory), Ok(())) => Err(format!("O AD não respondeu: {directory}")),
            (Ok(()), Err(exchange)) => Err(format!("O Exchange não respondeu: {exchange}")),
            (Err(directory), Err(exchange)) => Err(format!(
                "O AD não respondeu: {directory}. O Exchange não respondeu: {exchange}"
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile_with_exchange() -> (Profile, i64) {
        let store = Arc::new(pmail_store::Store::in_memory().expect("store"));
        let id = store
            .add_account(&pmail_store::NewAccount {
                name: "Trabalho".into(),
                full_name: "Ana".into(),
                email: "ana@corp.example".into(),
                server: Server::Exchange {
                    url: "https://mail.corp.example/EWS/Exchange.asmx".into(),
                    username: "CORP\\ana".into(),
                },
            })
            .expect("account");
        (Profile::over(store), id)
    }

    fn ready() -> AdminConfig {
        crate::organization::sample_config()
    }

    #[test]
    fn an_account_is_administered_once_its_settings_are_kept() {
        let (profile, id) = profile_with_exchange();
        assert_eq!(profile.administered(), []);
        profile.save_config(id, Some(&ready())).expect("kept");
        assert_eq!(profile.administered(), [(id, "Trabalho".to_owned())]);
        assert_eq!(profile.config(id), Some(ready()));
    }

    #[test]
    fn a_changed_password_should_reach_the_organization_anew() {
        let (profile, id) = profile_with_exchange();
        profile.save_config(id, Some(&ready())).expect("kept");
        let accounts = profile.store().accounts().expect("accounts");
        let account = accounts.iter().find(|a| a.id == id).expect("account");
        let (origin, user) = account.server.logins(&account.email).into_iter().next().expect("login");
        profile
            .store()
            .set_password(&origin, &user, "antiga")
            .expect("password");
        let first = profile.organization(id).expect("reached");
        let again = profile.organization(id).expect("reached");
        profile.store().set_password(&origin, &user, "nova").expect("password");
        let changed = profile.organization(id).expect("reached");
        assert!(Arc::ptr_eq(&first, &again));
        assert!(!Arc::ptr_eq(&first, &changed));
    }

    #[test]
    fn turning_administration_off_forgets_the_settings() {
        let (profile, id) = profile_with_exchange();
        profile.save_config(id, Some(&ready())).expect("kept");
        profile.save_config(id, None).expect("off");
        assert_eq!((profile.config(id), profile.administered()), (None, Vec::new()));
    }
}
