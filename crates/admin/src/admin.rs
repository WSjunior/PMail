//! [`Admin`]: an organization reached with its settings and the account's login. Exchange's session stays open
//! between calls; the directory is opened for each.

use std::sync::atomic::{AtomicBool, Ordering};

use crate::directory::{Directory, rdn_name};
use crate::exchange;
use crate::model::{
    Access, ContactFields, DirectoryGroup, Domain, Group, GroupChange, MailContact, Mailbox, MailboxChange,
    MailboxKind, Member, NewGroup, NewMailbox, Reach, Recipient, Reset, Right, Unit, Usage, User, UserChange,
};
use crate::powershell::Session;
use crate::winrm::Connection;
use crate::{Config, Error, Login, Result};

/// An organization, administered as `login`.
pub struct Admin {
    config: Config,
    login: Login,
    session: Session,
    /// The directory refused the login: no more binds with it, which would lock the account out.
    refused: AtomicBool,
}

impl Admin {
    /// The organization `config` describes; nothing is reached until a call.
    ///
    /// # Errors
    /// When the settings are incomplete.
    pub fn new(config: Config, login: Login) -> Result<Self> {
        if !config.ready() {
            return Err(Error::Invalid(
                "A administração desta conta não está configurada: use Detectar nas configurações da conta.".into(),
            ));
        }
        let connection = Connection::new(
            &config.endpoint,
            &config.exchange,
            login.clone(),
            &config.realm(),
            &config.controller,
        );
        Ok(Self {
            session: Session::new(connection)?,
            config,
            login,
            refused: AtomicBool::new(false),
        })
    }

    #[must_use]
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// The directory, bound as the account, unless it has refused the login before.
    fn directory(&self) -> Result<Directory> {
        if self.refused.load(Ordering::Acquire) {
            return Err(Error::Refused);
        }
        let opened = Directory::open(&self.config, &self.login);
        if matches!(opened, Err(Error::Refused)) {
            self.refused.store(true, Ordering::Release);
        }
        opened
    }

    /// The account signed in, by its `sAMAccountName`, as the directory says: the login may name it otherwise.
    ///
    /// # Errors
    /// When the directory does not answer.
    pub fn signed_in(&self) -> Result<String> {
        self.directory()?.whoami()
    }

    /// The login this organization is administered as.
    #[must_use]
    pub fn login(&self) -> &Login {
        &self.login
    }

    /// Whether the directory and Exchange answer, and why not.
    #[must_use]
    pub fn reach(&self) -> Reach {
        Reach {
            directory: self.directory().map(|_| ()).map_err(|e| e.to_string()),
            exchange: exchange::domains(&self.session).map(|_| ()).map_err(|e| e.to_string()),
        }
    }

    /// The account signed in, by its logon name.
    #[must_use]
    pub fn me(&self) -> &str {
        &self.login.user
    }

    // Distribution groups.

    /// # Errors
    /// When Exchange refuses.
    pub fn groups(&self) -> Result<Vec<Group>> {
        exchange::groups(&self.session)
    }

    /// # Errors
    /// When Exchange refuses.
    pub fn group(&self, id: &str) -> Result<Group> {
        exchange::group(&self.session, id)
    }

    /// # Errors
    /// When Exchange refuses.
    pub fn members(&self, group: &str) -> Result<Vec<Member>> {
        exchange::members(&self.session, group)
    }

    /// # Errors
    /// When the group lacks a name, or Exchange refuses it.
    pub fn create_group(&self, new: &NewGroup) -> Result<Group> {
        if new.name.trim().is_empty() {
            return Err(Error::Invalid("Dê um nome ao grupo.".into()));
        }
        exchange::create_group(&self.session, new)
    }

    /// # Errors
    /// When Exchange refuses.
    pub fn update_group(&self, current: &Group, change: &GroupChange) -> Result<Group> {
        exchange::update_group(&self.session, current, change)
    }

    /// # Errors
    /// When Exchange refuses.
    pub fn add_member(&self, group: &str, member: &str) -> Result<()> {
        exchange::add_member(&self.session, group, member)
    }

    /// # Errors
    /// When Exchange refuses.
    pub fn remove_member(&self, group: &str, member: &str) -> Result<()> {
        exchange::remove_member(&self.session, group, member)
    }

    /// # Errors
    /// When Exchange refuses.
    pub fn delete_group(&self, group: &str) -> Result<()> {
        exchange::delete_group(&self.session, group)
    }

    // Mailboxes.

    /// # Errors
    /// When Exchange refuses.
    pub fn mailboxes(&self) -> Result<Vec<Mailbox>> {
        exchange::mailboxes(&self.session)
    }

    /// # Errors
    /// When Exchange refuses.
    pub fn mailbox(&self, id: &str) -> Result<Mailbox> {
        exchange::mailbox(&self.session, id)
    }

    /// # Errors
    /// When Exchange refuses.
    pub fn usage(&self, id: &str) -> Result<Usage> {
        exchange::usage(&self.session, id)
    }

    /// # Errors
    /// When Exchange refuses.
    pub fn access(&self, mailbox: &Mailbox) -> Result<Access> {
        exchange::access(&self.session, mailbox)
    }

    /// # Errors
    /// When Exchange refuses.
    pub fn set_access(&self, mailbox: &str, user: &str, right: Right, grant: bool) -> Result<()> {
        if user.trim().is_empty() {
            return Err(Error::Invalid("Escolha quem recebe a permissão.".into()));
        }
        exchange::set_access(&self.session, mailbox, user, right, grant)
    }

    /// # Errors
    /// When Exchange refuses.
    pub fn update_mailbox(&self, current: &Mailbox, change: &MailboxChange) -> Result<Mailbox> {
        exchange::update_mailbox(&self.session, current, change)
    }

    /// Makes a mailbox, and for a person their account with `new.password` (or one made here); the mailbox and the
    /// password set, for a person's.
    ///
    /// # Errors
    /// When a field is missing, or Exchange refuses.
    pub fn create_mailbox(&self, new: &NewMailbox) -> Result<(Mailbox, Option<String>)> {
        if new.display_name.trim().is_empty() {
            return Err(Error::Invalid("Preencha o nome de exibição.".into()));
        }
        let person = matches!(new.kind, MailboxKind::User);
        if person && new.account.trim().is_empty() {
            return Err(Error::Invalid("Preencha o nome de logon da conta.".into()));
        }
        let password = person.then(|| {
            if new.password.is_empty() {
                crate::password::generate(&[&new.account, &new.display_name, &new.first, &new.last])
            } else {
                new.password.clone()
            }
        });
        let made = exchange::create_mailbox(&self.session, new, &self.config.domain, password.as_deref())?;
        Ok((made, password))
    }

    /// # Errors
    /// When Exchange refuses.
    pub fn remove_mailbox(&self, id: &str, delete_account: bool) -> Result<()> {
        let mailbox = exchange::mailbox(&self.session, id)?;
        if self.signed_in()?.eq_ignore_ascii_case(mailbox.account.trim()) {
            return Err(Error::Invalid(
                "O PMail não remove a caixa da conta com que ele mesmo entra.".into(),
            ));
        }
        exchange::remove_mailbox(&self.session, id, delete_account)
    }

    // Mail contacts.

    /// # Errors
    /// When Exchange refuses.
    pub fn contacts(&self) -> Result<Vec<MailContact>> {
        exchange::contacts(&self.session)
    }

    /// # Errors
    /// When a field is missing, or Exchange refuses.
    pub fn create_contact(&self, fields: &ContactFields) -> Result<MailContact> {
        if fields.display_name.trim().is_empty() || fields.external.trim().is_empty() {
            return Err(Error::Invalid(
                "Preencha o nome de exibição e o endereço externo.".into(),
            ));
        }
        exchange::create_contact(&self.session, fields)
    }

    /// # Errors
    /// When Exchange refuses.
    pub fn update_contact(&self, current: &MailContact, fields: &ContactFields) -> Result<MailContact> {
        exchange::update_contact(&self.session, current, fields)
    }

    /// # Errors
    /// When Exchange refuses.
    pub fn delete_contact(&self, id: &str) -> Result<()> {
        exchange::delete_contact(&self.session, id)
    }

    // Lookups.

    /// # Errors
    /// When Exchange refuses.
    pub fn recipients(&self, query: &str) -> Result<Vec<Recipient>> {
        exchange::recipients(&self.session, query)
    }

    /// # Errors
    /// When Exchange refuses.
    pub fn domains(&self) -> Result<Vec<Domain>> {
        exchange::domains(&self.session)
    }

    /// # Errors
    /// When Exchange refuses.
    pub fn databases(&self) -> Result<Vec<String>> {
        exchange::databases(&self.session)
    }

    /// # Errors
    /// When the directory refuses.
    pub fn units(&self) -> Result<Vec<Unit>> {
        self.directory()?.units()
    }

    // Directory users.

    /// # Errors
    /// When the directory refuses.
    pub fn users(&self, query: &str) -> Result<Vec<User>> {
        self.directory()?.users(query)
    }

    /// # Errors
    /// When the directory refuses.
    pub fn user(&self, dn: &str) -> Result<User> {
        self.directory()?.user(dn)
    }

    /// # Errors
    /// When the directory refuses.
    pub fn update_user(&self, current: &User, change: &UserChange) -> Result<User> {
        self.directory()?.update_user(current, change)
    }

    /// The password set.
    ///
    /// # Errors
    /// As [`Directory::reset_password`].
    pub fn reset_password(&self, dn: &str, reset: &Reset) -> Result<String> {
        self.directory()?.reset_password(dn, reset)
    }

    /// # Errors
    /// When the directory refuses.
    pub fn unlock(&self, dn: &str) -> Result<()> {
        self.directory()?.unlock(dn)
    }

    /// # Errors
    /// When the directory refuses.
    pub fn set_enabled(&self, dn: &str, enabled: bool) -> Result<()> {
        self.directory()?.set_enabled(dn, enabled)
    }

    /// # Errors
    /// When the directory refuses.
    pub fn directory_groups(&self, query: &str) -> Result<Vec<DirectoryGroup>> {
        self.directory()?.groups(query)
    }

    /// # Errors
    /// When the directory refuses.
    pub fn membership(&self, user: &str, group: &str, join: bool) -> Result<()> {
        self.directory()?.membership(user, group, join)
    }

    /// A group's name from its distinguished name.
    #[must_use]
    pub fn group_name(dn: &str) -> String {
        rdn_name(dn)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_admin_is_shared_between_threads() {
        fn shared<T: Send + Sync>() {}
        shared::<Admin>();
    }

    #[test]
    fn an_unconfigured_organization_says_to_detect_it() {
        let refused = Admin::new(Config::default(), Login::of("ana", "x")).err();
        assert!(matches!(refused, Some(Error::Invalid(words)) if words.contains("Detectar")));
    }
}
