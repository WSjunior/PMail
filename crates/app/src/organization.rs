//! Where the Administração screen's organizations come from: [`Organizations`], the Exchange accounts whose
//! organization is set up for administration and their settings, and [`Organization`], one organization's groups,
//! mailboxes, mail contacts and directory users. The profile answers them over [`pmail_admin::Admin`]; the
//! [`SampleOrganizations`] answer them in memory, for `--sample` and the UI tests. Every call blocks: the window runs
//! it off the UI thread.

use std::sync::{Arc, Mutex, PoisonError};

pub use pmail_admin::directory::Certificate;
pub use pmail_admin::{
    Access, Config as AdminConfig, ContactFields, DirectoryGroup, Domain, Group, GroupChange, MailContact, Mailbox,
    MailboxChange, MailboxKind, Member, NewGroup, NewMailbox, Recipient, Reset, Restriction, Right, Unit, Usage, User,
    UserChange,
};

use crate::source::{Failure, say};

/// The organizations the profile administers, and their settings.
#[expect(
    clippy::missing_errors_doc,
    reason = "every call answers the refusal in the window's words"
)]
pub trait Organizations: Send + Sync + 'static {
    /// The Exchange accounts whose administration is set up, in the sidebar's order: their ids and names.
    fn administered(&self) -> Vec<(i64, String)>;
    /// The organization of an administered account, reached on first use.
    fn organization(&self, account: i64) -> Result<Arc<dyn Organization>, Failure>;
    /// An account's kept administration settings.
    fn config(&self, account: i64) -> Option<AdminConfig>;
    /// Keeps an account's administration settings, or (none) turns its administration off.
    fn save_config(&self, account: i64, config: Option<&AdminConfig>) -> Result<(), Failure>;
    /// The domain controller's certificate, to be trusted before the password goes to it.
    fn certificate(&self, controller: &str) -> Result<Certificate, Failure>;
    /// Finds the organization behind `controller` with the account's login.
    fn detect(&self, account: i64, controller: &str, pin: &str) -> Result<AdminConfig, Failure>;
    /// Whether the directory and Exchange answer with `config` and the account's login.
    fn test(&self, account: i64, config: &AdminConfig) -> Result<(), Failure>;
}

/// One organization: what the Administração screen reads and changes.
#[expect(
    clippy::missing_errors_doc,
    reason = "every call answers the refusal in the window's words"
)]
pub trait Organization: Send + Sync {
    /// The domain's DNS name: the suffix of new logon names.
    fn domain(&self) -> String;
    /// The account signed in, by its logon name.
    fn me(&self) -> String;
    fn groups(&self) -> Result<Vec<Group>, Failure>;
    fn members(&self, group: &str) -> Result<Vec<Member>, Failure>;
    fn create_group(&self, new: &NewGroup) -> Result<Group, Failure>;
    fn update_group(&self, current: &Group, change: &GroupChange) -> Result<Group, Failure>;
    fn add_member(&self, group: &str, member: &str) -> Result<(), Failure>;
    fn remove_member(&self, group: &str, member: &str) -> Result<(), Failure>;
    fn delete_group(&self, group: &str) -> Result<(), Failure>;
    fn mailboxes(&self) -> Result<Vec<Mailbox>, Failure>;
    fn usage(&self, id: &str) -> Result<Usage, Failure>;
    fn access(&self, mailbox: &Mailbox) -> Result<Access, Failure>;
    fn set_access(&self, mailbox: &str, user: &str, right: Right, grant: bool) -> Result<(), Failure>;
    fn update_mailbox(&self, current: &Mailbox, change: &MailboxChange) -> Result<Mailbox, Failure>;
    /// The mailbox made, and the first password of a person's.
    fn create_mailbox(&self, new: &NewMailbox) -> Result<(Mailbox, Option<String>), Failure>;
    fn remove_mailbox(&self, id: &str, delete_account: bool) -> Result<(), Failure>;
    fn contacts(&self) -> Result<Vec<MailContact>, Failure>;
    fn create_contact(&self, fields: &ContactFields) -> Result<MailContact, Failure>;
    fn update_contact(&self, current: &MailContact, fields: &ContactFields) -> Result<MailContact, Failure>;
    fn delete_contact(&self, id: &str) -> Result<(), Failure>;
    fn recipients(&self, query: &str) -> Result<Vec<Recipient>, Failure>;
    fn domains(&self) -> Result<Vec<Domain>, Failure>;
    fn databases(&self) -> Result<Vec<String>, Failure>;
    fn units(&self) -> Result<Vec<Unit>, Failure>;
    fn users(&self, query: &str) -> Result<Vec<User>, Failure>;
    fn user(&self, dn: &str) -> Result<User, Failure>;
    fn update_user(&self, current: &User, change: &UserChange) -> Result<User, Failure>;
    /// The password set.
    fn reset_password(&self, dn: &str, reset: &Reset) -> Result<String, Failure>;
    fn unlock(&self, dn: &str) -> Result<(), Failure>;
    fn set_enabled(&self, dn: &str, enabled: bool) -> Result<(), Failure>;
    fn directory_groups(&self, query: &str) -> Result<Vec<DirectoryGroup>, Failure>;
    fn membership(&self, user: &str, group: &str, join: bool) -> Result<(), Failure>;
}

impl Organization for pmail_admin::Admin {
    fn domain(&self) -> String {
        self.config().domain.clone()
    }

    fn me(&self) -> String {
        pmail_admin::Admin::me(self).to_owned()
    }

    fn groups(&self) -> Result<Vec<Group>, Failure> {
        pmail_admin::Admin::groups(self).map_err(say)
    }

    fn members(&self, group: &str) -> Result<Vec<Member>, Failure> {
        pmail_admin::Admin::members(self, group).map_err(say)
    }

    fn create_group(&self, new: &NewGroup) -> Result<Group, Failure> {
        pmail_admin::Admin::create_group(self, new).map_err(say)
    }

    fn update_group(&self, current: &Group, change: &GroupChange) -> Result<Group, Failure> {
        pmail_admin::Admin::update_group(self, current, change).map_err(say)
    }

    fn add_member(&self, group: &str, member: &str) -> Result<(), Failure> {
        pmail_admin::Admin::add_member(self, group, member).map_err(say)
    }

    fn remove_member(&self, group: &str, member: &str) -> Result<(), Failure> {
        pmail_admin::Admin::remove_member(self, group, member).map_err(say)
    }

    fn delete_group(&self, group: &str) -> Result<(), Failure> {
        pmail_admin::Admin::delete_group(self, group).map_err(say)
    }

    fn mailboxes(&self) -> Result<Vec<Mailbox>, Failure> {
        pmail_admin::Admin::mailboxes(self).map_err(say)
    }

    fn usage(&self, id: &str) -> Result<Usage, Failure> {
        pmail_admin::Admin::usage(self, id).map_err(say)
    }

    fn access(&self, mailbox: &Mailbox) -> Result<Access, Failure> {
        pmail_admin::Admin::access(self, mailbox).map_err(say)
    }

    fn set_access(&self, mailbox: &str, user: &str, right: Right, grant: bool) -> Result<(), Failure> {
        pmail_admin::Admin::set_access(self, mailbox, user, right, grant).map_err(say)
    }

    fn update_mailbox(&self, current: &Mailbox, change: &MailboxChange) -> Result<Mailbox, Failure> {
        pmail_admin::Admin::update_mailbox(self, current, change).map_err(say)
    }

    fn create_mailbox(&self, new: &NewMailbox) -> Result<(Mailbox, Option<String>), Failure> {
        pmail_admin::Admin::create_mailbox(self, new).map_err(say)
    }

    fn remove_mailbox(&self, id: &str, delete_account: bool) -> Result<(), Failure> {
        pmail_admin::Admin::remove_mailbox(self, id, delete_account).map_err(say)
    }

    fn contacts(&self) -> Result<Vec<MailContact>, Failure> {
        pmail_admin::Admin::contacts(self).map_err(say)
    }

    fn create_contact(&self, fields: &ContactFields) -> Result<MailContact, Failure> {
        pmail_admin::Admin::create_contact(self, fields).map_err(say)
    }

    fn update_contact(&self, current: &MailContact, fields: &ContactFields) -> Result<MailContact, Failure> {
        pmail_admin::Admin::update_contact(self, current, fields).map_err(say)
    }

    fn delete_contact(&self, id: &str) -> Result<(), Failure> {
        pmail_admin::Admin::delete_contact(self, id).map_err(say)
    }

    fn recipients(&self, query: &str) -> Result<Vec<Recipient>, Failure> {
        pmail_admin::Admin::recipients(self, query).map_err(say)
    }

    fn domains(&self) -> Result<Vec<Domain>, Failure> {
        pmail_admin::Admin::domains(self).map_err(say)
    }

    fn databases(&self) -> Result<Vec<String>, Failure> {
        pmail_admin::Admin::databases(self).map_err(say)
    }

    fn units(&self) -> Result<Vec<Unit>, Failure> {
        pmail_admin::Admin::units(self).map_err(say)
    }

    fn users(&self, query: &str) -> Result<Vec<User>, Failure> {
        pmail_admin::Admin::users(self, query).map_err(say)
    }

    fn user(&self, dn: &str) -> Result<User, Failure> {
        pmail_admin::Admin::user(self, dn).map_err(say)
    }

    fn update_user(&self, current: &User, change: &UserChange) -> Result<User, Failure> {
        pmail_admin::Admin::update_user(self, current, change).map_err(say)
    }

    fn reset_password(&self, dn: &str, reset: &Reset) -> Result<String, Failure> {
        pmail_admin::Admin::reset_password(self, dn, reset).map_err(say)
    }

    fn unlock(&self, dn: &str) -> Result<(), Failure> {
        pmail_admin::Admin::unlock(self, dn).map_err(say)
    }

    fn set_enabled(&self, dn: &str, enabled: bool) -> Result<(), Failure> {
        pmail_admin::Admin::set_enabled(self, dn, enabled).map_err(say)
    }

    fn directory_groups(&self, query: &str) -> Result<Vec<DirectoryGroup>, Failure> {
        pmail_admin::Admin::directory_groups(self, query).map_err(say)
    }

    fn membership(&self, user: &str, group: &str, join: bool) -> Result<(), Failure> {
        pmail_admin::Admin::membership(self, user, group, join).map_err(say)
    }
}

/// The password the sample's resets and new accounts get when none is typed.
pub const SAMPLE_PASSWORD: &str = "Amostra#2026-Kq";

/// The sample's organizations: one account (id 1, "Trabalho") administered over a [`SampleOrganization`], and the
/// settings the Ajustes keep for any account.
pub struct SampleOrganizations {
    configs: Mutex<Vec<(i64, String, AdminConfig)>>,
    organization: Arc<SampleOrganization>,
}

impl Default for SampleOrganizations {
    fn default() -> Self {
        Self::new()
    }
}

impl SampleOrganizations {
    /// The sample with the "Trabalho" account administered.
    #[must_use]
    pub fn new() -> Self {
        let this = Self::none();
        this.configs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((1, "Trabalho".to_owned(), sample_config()));
        this
    }

    /// The sample with no account administered.
    #[must_use]
    pub fn none() -> Self {
        Self {
            configs: Mutex::new(Vec::new()),
            organization: Arc::new(SampleOrganization::new()),
        }
    }

    /// The organization every administered account reaches.
    #[must_use]
    pub fn sample(&self) -> Arc<SampleOrganization> {
        self.organization.clone()
    }
}

/// What the sample's Detectar finds.
#[must_use]
pub fn sample_config() -> AdminConfig {
    AdminConfig {
        controller: "10.0.0.10".into(),
        controller_name: "dc01.exemplo.local".into(),
        domain: "exemplo.local".into(),
        base: "DC=exemplo,DC=local".into(),
        exchange: "mail01.exemplo.local".into(),
        endpoint: "http://10.0.0.11/PowerShell/".into(),
        pin: SAMPLE_PIN.into(),
    }
}

/// The sample controller's certificate.
pub const SAMPLE_PIN: &str =
    "3F:A9:12:7C:55:0B:E4:91:2D:6A:88:C1:0F:73:B2:5E:94:1A:D0:6C:3B:87:E2:49:5F:10:AC:7D:68:23:B9:E5";

impl Organizations for SampleOrganizations {
    fn administered(&self) -> Vec<(i64, String)> {
        self.configs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|(id, name, _)| (*id, name.clone()))
            .collect()
    }

    fn organization(&self, account: i64) -> Result<Arc<dyn Organization>, Failure> {
        if self.config(account).is_some() {
            Ok(self.organization.clone())
        } else {
            Err("A administração desta conta não está configurada.".into())
        }
    }

    fn config(&self, account: i64) -> Option<AdminConfig> {
        self.configs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .find(|(id, _, _)| *id == account)
            .map(|(_, _, config)| config.clone())
    }

    fn save_config(&self, account: i64, config: Option<&AdminConfig>) -> Result<(), Failure> {
        let mut configs = self.configs.lock().unwrap_or_else(PoisonError::into_inner);
        let name = configs
            .iter()
            .find(|(id, _, _)| *id == account)
            .map_or_else(|| format!("Conta {account}"), |(_, name, _)| name.clone());
        configs.retain(|(id, _, _)| *id != account);
        if let Some(config) = config {
            configs.push((account, name, config.clone()));
        }
        Ok(())
    }

    fn certificate(&self, controller: &str) -> Result<Certificate, Failure> {
        if controller.trim().is_empty() {
            return Err("Digite o endereço do controlador de domínio.".into());
        }
        Ok(Certificate {
            sha256: SAMPLE_PIN.into(),
            trusted: false,
        })
    }

    fn detect(&self, _account: i64, controller: &str, pin: &str) -> Result<AdminConfig, Failure> {
        Ok(AdminConfig {
            controller: controller.trim().to_owned(),
            pin: pin.to_owned(),
            ..sample_config()
        })
    }

    fn test(&self, _account: i64, config: &AdminConfig) -> Result<(), Failure> {
        if config.ready() {
            Ok(())
        } else {
            Err("Preencha o domínio, o servidor e o endereço do PowerShell.".into())
        }
    }
}

/// An organization in memory: a few people with their mailboxes and accounts, groups, a shared mailbox, a room and
/// a mail contact, changed as Exchange and the directory would.
pub struct SampleOrganization {
    state: Mutex<SampleState>,
}

#[derive(Default)]
struct SampleState {
    groups: Vec<(Group, Vec<String>)>,
    mailboxes: Vec<Mailbox>,
    access: Vec<(String, Access)>,
    contacts: Vec<MailContact>,
    users: Vec<User>,
    next: u32,
}

const SAMPLE_DOMAIN: &str = "exemplo.local";
const SAMPLE_MAIL: &str = "exemplo.com.br";

fn person(dn_name: &str, first: &str, last: &str, account: &str, title: &str, department: &str) -> User {
    User {
        dn: format!("CN={dn_name},OU=Pessoas,DC=exemplo,DC=local"),
        name: dn_name.to_owned(),
        display_name: dn_name.to_owned(),
        first: first.to_owned(),
        last: last.to_owned(),
        account: account.to_owned(),
        user_principal: format!("{account}@{SAMPLE_DOMAIN}"),
        mail: format!("{account}@{SAMPLE_MAIL}"),
        title: title.to_owned(),
        department: department.to_owned(),
        enabled: true,
        ..User::default()
    }
}

fn mailbox_for(id: &str, name: &str, alias: &str, kind: MailboxKind) -> Mailbox {
    let address = format!("{alias}@{SAMPLE_MAIL}");
    Mailbox {
        id: id.to_owned(),
        name: name.to_owned(),
        display_name: name.to_owned(),
        alias: alias.to_owned(),
        addresses: vec![format!("SMTP:{address}")],
        address,
        kind,
        database: "DB01".into(),
        unit: format!("{SAMPLE_DOMAIN}/Pessoas"),
        account: alias.to_owned(),
        user_principal: format!("{alias}@{SAMPLE_DOMAIN}"),
        warning_quota: "Unlimited".into(),
        send_quota: "Unlimited".into(),
        receive_quota: "Unlimited".into(),
        database_quotas: true,
        ..Mailbox::default()
    }
}

fn group_for(id: &str, name: &str, alias: &str) -> Group {
    let address = format!("{alias}@{SAMPLE_MAIL}");
    Group {
        id: id.to_owned(),
        name: name.to_owned(),
        display_name: name.to_owned(),
        alias: alias.to_owned(),
        addresses: vec![format!("SMTP:{address}")],
        address,
        owners: vec![format!("{SAMPLE_DOMAIN}/Pessoas/Você Admin")],
        unit: format!("{SAMPLE_DOMAIN}/Grupos"),
        ..Group::default()
    }
}

impl Default for SampleOrganization {
    fn default() -> Self {
        Self::new()
    }
}

impl SampleOrganization {
    #[must_use]
    pub fn new() -> Self {
        let mut users = vec![
            person("Ana Souza", "Ana", "Souza", "ana.souza", "Gerente", "Vendas"),
            person("Bruno Lima", "Bruno", "Lima", "bruno.lima", "Analista", "Financeiro"),
            person("Carla Dias", "Carla", "Dias", "carla.dias", "Assistente", "Vendas"),
            person("Você Admin", "Você", "Admin", "voce", "Administrador", "TI"),
        ];
        users[2].locked = true;
        let mailboxes = vec![
            mailbox_for("m-ana", "Ana Souza", "ana.souza", MailboxKind::User),
            mailbox_for("m-bruno", "Bruno Lima", "bruno.lima", MailboxKind::User),
            mailbox_for("m-carla", "Carla Dias", "carla.dias", MailboxKind::User),
            mailbox_for("m-voce", "Você Admin", "voce", MailboxKind::User),
            mailbox_for("m-fin", "Financeiro", "financeiro", MailboxKind::Shared),
            mailbox_for("m-sala", "Sala de Reunião", "sala", MailboxKind::Room),
        ];
        let groups = vec![
            (
                group_for("g-vendas", "Vendas", "vendas"),
                vec!["m-ana".to_owned(), "m-carla".to_owned()],
            ),
            (
                group_for("g-todos", "Todos", "todos"),
                vec!["m-ana".to_owned(), "m-bruno".to_owned(), "m-carla".to_owned()],
            ),
        ];
        let contacts = vec![MailContact {
            id: "c-fornecedor".into(),
            name: "Fornecedor Externo".into(),
            display_name: "Fornecedor Externo".into(),
            alias: "fornecedor".into(),
            external: "contato@fornecedor.example".into(),
            unit: format!("{SAMPLE_DOMAIN}/Contatos"),
            hidden: false,
        }];
        Self {
            state: Mutex::new(SampleState {
                groups,
                mailboxes,
                access: vec![(
                    "m-fin".to_owned(),
                    Access {
                        full: vec!["EXEMPLO\\bruno.lima".into()],
                        ..Access::default()
                    },
                )],
                contacts,
                users,
                next: 1,
            }),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, SampleState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The ids of a group's members, as kept.
    #[must_use]
    pub fn member_ids(&self, group: &str) -> Vec<String> {
        self.state()
            .groups
            .iter()
            .find(|(g, _)| g.id == group)
            .map_or_default(|(_, members)| members.clone())
    }

    /// Every group, as kept.
    #[must_use]
    pub fn kept_groups(&self) -> Vec<Group> {
        self.state().groups.iter().map(|(g, _)| g.clone()).collect()
    }

    /// Every user, as kept.
    #[must_use]
    pub fn kept_users(&self) -> Vec<User> {
        self.state().users.clone()
    }

    /// Every mailbox, as kept.
    #[must_use]
    pub fn kept_mailboxes(&self) -> Vec<Mailbox> {
        self.state().mailboxes.clone()
    }

    /// Every mail contact, as kept.
    #[must_use]
    pub fn kept_contacts(&self) -> Vec<MailContact> {
        self.state().contacts.clone()
    }

    /// Who may use a mailbox, as kept.
    #[must_use]
    pub fn kept_access(&self, mailbox: &str) -> Access {
        let state = self.state();
        let mut access = state
            .access
            .iter()
            .find(|(id, _)| id == mailbox)
            .map_or_default(|(_, a)| a.clone());
        access.on_behalf = state
            .mailboxes
            .iter()
            .find(|m| m.id == mailbox)
            .map_or_default(|m| m.send_on_behalf.clone());
        access
    }

    fn next_id(state: &mut SampleState, prefix: &str) -> String {
        state.next += 1;
        format!("{prefix}-{}", state.next)
    }
}

/// Finds a recipient by id, name, alias or address.
fn finds(mailbox: &Mailbox, who: &str) -> bool {
    let who = who.trim();
    mailbox.id == who
        || mailbox.name.eq_ignore_ascii_case(who)
        || mailbox.alias.eq_ignore_ascii_case(who)
        || mailbox.address.eq_ignore_ascii_case(who)
}

fn not_found(who: &str) -> Failure {
    format!("The operation couldn't be performed because object '{who}' couldn't be found.")
}

impl Organization for SampleOrganization {
    fn domain(&self) -> String {
        SAMPLE_DOMAIN.to_owned()
    }

    fn me(&self) -> String {
        "voce".to_owned()
    }

    fn groups(&self) -> Result<Vec<Group>, Failure> {
        let mut groups = self.kept_groups();
        groups.sort_by_key(|g| g.display_name.to_lowercase());
        Ok(groups)
    }

    fn members(&self, group: &str) -> Result<Vec<Member>, Failure> {
        let state = self.state();
        let (_, ids) = state
            .groups
            .iter()
            .find(|(g, _)| g.id == group)
            .ok_or_else(|| not_found(group))?;
        let mut members: Vec<Member> = ids
            .iter()
            .filter_map(|id| state.mailboxes.iter().find(|m| &m.id == id))
            .map(|m| Member {
                id: m.id.clone(),
                name: m.name.clone(),
                display_name: m.display_name.clone(),
                address: m.address.clone(),
                kind: "UserMailbox".into(),
            })
            .collect();
        members.sort_by_key(|m| m.display_name.to_lowercase());
        Ok(members)
    }

    fn create_group(&self, new: &NewGroup) -> Result<Group, Failure> {
        let mut state = self.state();
        if state
            .groups
            .iter()
            .any(|(g, _)| g.name.eq_ignore_ascii_case(new.name.trim()))
        {
            return Err(format!("O nome {} já está em uso.", new.name.trim()));
        }
        let id = Self::next_id(&mut state, "g");
        let alias = if new.alias.trim().is_empty() {
            new.name.trim().to_lowercase().replace(' ', ".")
        } else {
            new.alias.trim().to_owned()
        };
        let address = if new.address.trim().is_empty() {
            format!("{alias}@{SAMPLE_MAIL}")
        } else {
            new.address.trim().to_owned()
        };
        let mut members = Vec::new();
        for who in &new.members {
            let found = state
                .mailboxes
                .iter()
                .find(|m| finds(m, who))
                .ok_or_else(|| not_found(who))?;
            members.push(found.id.clone());
        }
        let group = Group {
            id,
            name: new.name.trim().to_owned(),
            display_name: if new.display_name.trim().is_empty() {
                new.name.trim().to_owned()
            } else {
                new.display_name.trim().to_owned()
            },
            alias,
            addresses: vec![format!("SMTP:{address}")],
            address,
            security: new.security,
            owners: new.owners.clone(),
            join: new.join,
            depart: new.depart,
            internal_only: new.internal_only,
            hidden: new.hidden,
            unit: if new.unit.trim().is_empty() {
                format!("{SAMPLE_DOMAIN}/Users")
            } else {
                new.unit.trim().to_owned()
            },
        };
        state.groups.push((group.clone(), members));
        Ok(group)
    }

    fn update_group(&self, current: &Group, change: &GroupChange) -> Result<Group, Failure> {
        let mut state = self.state();
        let (group, _) = state
            .groups
            .iter_mut()
            .find(|(g, _)| g.id == current.id)
            .ok_or_else(|| not_found(&current.id))?;
        change.display_name.trim().clone_into(&mut group.display_name);
        if !change.alias.trim().is_empty() {
            change.alias.trim().clone_into(&mut group.alias);
        }
        if !change.address.trim().is_empty() {
            change.address.trim().clone_into(&mut group.address);
            group.addresses = vec![format!("SMTP:{}", group.address)];
        }
        group.owners.clone_from(&change.owners);
        group.join = change.join;
        group.depart = change.depart;
        group.internal_only = change.internal_only;
        group.hidden = change.hidden;
        Ok(group.clone())
    }

    fn add_member(&self, group: &str, member: &str) -> Result<(), Failure> {
        let mut state = self.state();
        let id = state
            .mailboxes
            .iter()
            .find(|m| finds(m, member))
            .map(|m| m.id.clone())
            .ok_or_else(|| not_found(member))?;
        let (_, members) = state
            .groups
            .iter_mut()
            .find(|(g, _)| g.id == group)
            .ok_or_else(|| not_found(group))?;
        if members.contains(&id) {
            return Err(format!("O destinatário \"{member}\" já é membro do grupo."));
        }
        members.push(id);
        Ok(())
    }

    fn remove_member(&self, group: &str, member: &str) -> Result<(), Failure> {
        let mut state = self.state();
        let (_, members) = state
            .groups
            .iter_mut()
            .find(|(g, _)| g.id == group)
            .ok_or_else(|| not_found(group))?;
        let before = members.len();
        members.retain(|m| m != member);
        if members.len() == before {
            return Err(format!("O destinatário \"{member}\" não é membro do grupo."));
        }
        Ok(())
    }

    fn delete_group(&self, group: &str) -> Result<(), Failure> {
        let mut state = self.state();
        let before = state.groups.len();
        state.groups.retain(|(g, _)| g.id != group);
        if state.groups.len() == before {
            return Err(not_found(group));
        }
        Ok(())
    }

    fn mailboxes(&self) -> Result<Vec<Mailbox>, Failure> {
        let mut mailboxes = self.kept_mailboxes();
        mailboxes.sort_by_key(|m| m.display_name.to_lowercase());
        Ok(mailboxes)
    }

    fn usage(&self, id: &str) -> Result<Usage, Failure> {
        let state = self.state();
        let index = state
            .mailboxes
            .iter()
            .position(|m| m.id == id)
            .ok_or_else(|| not_found(id))?;
        let index = u64::try_from(index).unwrap_or(0);
        Ok(Usage {
            bytes: Some(734_003_200 + index * 52_428_800),
            items: Some(4_210 + index * 311),
            last_logon: chrono::NaiveDate::from_ymd_opt(2026, 12, 11).and_then(|d| d.and_hms_opt(9, 12, 0)),
        })
    }

    fn access(&self, mailbox: &Mailbox) -> Result<Access, Failure> {
        Ok(self.kept_access(&mailbox.id))
    }

    fn set_access(&self, mailbox: &str, user: &str, right: Right, grant: bool) -> Result<(), Failure> {
        let mut state = self.state();
        if !state.mailboxes.iter().any(|m| m.id == mailbox) {
            return Err(not_found(mailbox));
        }
        let user = user.trim().to_owned();
        if right == Right::OnBehalf {
            let found = state
                .mailboxes
                .iter_mut()
                .find(|m| m.id == mailbox)
                .ok_or_else(|| not_found(mailbox))?;
            found.send_on_behalf.retain(|u| *u != user);
            if grant {
                found.send_on_behalf.push(user);
            }
            return Ok(());
        }
        if !state.access.iter().any(|(id, _)| id == mailbox) {
            state.access.push((mailbox.to_owned(), Access::default()));
        }
        let access = state
            .access
            .iter_mut()
            .find(|(id, _)| id == mailbox)
            .map(|(_, a)| a)
            .ok_or_else(|| not_found(mailbox))?;
        let list = match right {
            Right::Full => &mut access.full,
            Right::SendAs | Right::OnBehalf => &mut access.send_as,
        };
        list.retain(|u| *u != user);
        if grant {
            list.push(user);
        }
        Ok(())
    }

    fn update_mailbox(&self, current: &Mailbox, change: &MailboxChange) -> Result<Mailbox, Failure> {
        let mut state = self.state();
        let mailbox = state
            .mailboxes
            .iter_mut()
            .find(|m| m.id == current.id)
            .ok_or_else(|| not_found(&current.id))?;
        change.display_name.trim().clone_into(&mut mailbox.display_name);
        if !change.alias.trim().is_empty() {
            change.alias.trim().clone_into(&mut mailbox.alias);
        }
        if !change.address.trim().is_empty() {
            change.address.trim().clone_into(&mut mailbox.address);
            mailbox.addresses =
                pmail_admin::exchange::addresses_for(&mailbox.addresses, &mailbox.address, &change.other_addresses);
        }
        mailbox.hidden = change.hidden;
        change.forward_to.trim().clone_into(&mut mailbox.forward_to);
        change.forward_smtp.trim().clone_into(&mut mailbox.forward_smtp);
        mailbox.keep_forwarded = change.keep_forwarded;
        if let Some(kind) = &change.kind {
            mailbox.kind = kind.clone();
        }
        mailbox.database_quotas = change.database_quotas;
        if !change.database_quotas {
            change.warning_quota.trim().clone_into(&mut mailbox.warning_quota);
            change.send_quota.trim().clone_into(&mut mailbox.send_quota);
            change.receive_quota.trim().clone_into(&mut mailbox.receive_quota);
        }
        Ok(mailbox.clone())
    }

    fn create_mailbox(&self, new: &NewMailbox) -> Result<(Mailbox, Option<String>), Failure> {
        let mut state = self.state();
        let display = new.display_name.trim();
        if display.is_empty() {
            return Err("Preencha o nome de exibição.".into());
        }
        let person = matches!(new.kind, MailboxKind::User);
        if person && new.account.trim().is_empty() {
            return Err("Preencha o nome de logon da conta.".into());
        }
        let alias = if new.alias.trim().is_empty() {
            if new.account.trim().is_empty() {
                display.to_lowercase().replace(' ', ".")
            } else {
                new.account.trim().to_owned()
            }
        } else {
            new.alias.trim().to_owned()
        };
        if state.mailboxes.iter().any(|m| m.alias.eq_ignore_ascii_case(&alias)) {
            return Err(format!("O alias {alias} já está em uso."));
        }
        let id = Self::next_id(&mut state, "m");
        let mut mailbox = mailbox_for(&id, display, &alias, new.kind.clone());
        if !new.address.trim().is_empty() {
            new.address.trim().clone_into(&mut mailbox.address);
            mailbox.addresses = vec![format!("SMTP:{}", mailbox.address)];
        }
        state.mailboxes.push(mailbox.clone());
        let password = person.then(|| {
            if new.password.is_empty() {
                SAMPLE_PASSWORD.to_owned()
            } else {
                new.password.clone()
            }
        });
        if person {
            let mut user = person_from(new, &alias);
            user.must_change = new.must_change;
            state.users.push(user);
        }
        Ok((mailbox, password))
    }

    fn remove_mailbox(&self, id: &str, delete_account: bool) -> Result<(), Failure> {
        let mut state = self.state();
        let mailbox = state
            .mailboxes
            .iter()
            .find(|m| m.id == id)
            .cloned()
            .ok_or_else(|| not_found(id))?;
        if mailbox.account == "voce" {
            return Err("O PMail não remove a caixa da conta com que ele mesmo entra.".into());
        }
        state.mailboxes.retain(|m| m.id != id);
        if delete_account {
            state
                .users
                .retain(|u| !u.account.eq_ignore_ascii_case(&mailbox.account));
        }
        Ok(())
    }

    fn contacts(&self) -> Result<Vec<MailContact>, Failure> {
        let mut contacts = self.kept_contacts();
        contacts.sort_by_key(|c| c.display_name.to_lowercase());
        Ok(contacts)
    }

    fn create_contact(&self, fields: &ContactFields) -> Result<MailContact, Failure> {
        let mut state = self.state();
        if fields.display_name.trim().is_empty() || fields.external.trim().is_empty() {
            return Err("Preencha o nome de exibição e o endereço externo.".into());
        }
        let id = Self::next_id(&mut state, "c");
        let contact = MailContact {
            id,
            name: if fields.name.trim().is_empty() {
                fields.display_name.trim().to_owned()
            } else {
                fields.name.trim().to_owned()
            },
            display_name: fields.display_name.trim().to_owned(),
            alias: fields.alias.trim().to_owned(),
            external: fields.external.trim().to_owned(),
            hidden: fields.hidden,
            unit: fields.unit.trim().to_owned(),
        };
        state.contacts.push(contact.clone());
        Ok(contact)
    }

    fn update_contact(&self, current: &MailContact, fields: &ContactFields) -> Result<MailContact, Failure> {
        let mut state = self.state();
        let contact = state
            .contacts
            .iter_mut()
            .find(|c| c.id == current.id)
            .ok_or_else(|| not_found(&current.id))?;
        fields.display_name.trim().clone_into(&mut contact.display_name);
        if !fields.alias.trim().is_empty() {
            fields.alias.trim().clone_into(&mut contact.alias);
        }
        if !fields.external.trim().is_empty() {
            fields.external.trim().clone_into(&mut contact.external);
        }
        contact.hidden = fields.hidden;
        Ok(contact.clone())
    }

    fn delete_contact(&self, id: &str) -> Result<(), Failure> {
        let mut state = self.state();
        let before = state.contacts.len();
        state.contacts.retain(|c| c.id != id);
        if state.contacts.len() == before {
            return Err(not_found(id));
        }
        Ok(())
    }

    fn recipients(&self, query: &str) -> Result<Vec<Recipient>, Failure> {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return Ok(Vec::new());
        }
        Ok(self
            .state()
            .mailboxes
            .iter()
            .filter(|m| {
                m.display_name.to_lowercase().split(' ').any(|w| w.starts_with(&query))
                    || m.alias.to_lowercase().starts_with(&query)
                    || m.address.to_lowercase().starts_with(&query)
            })
            .map(|m| Recipient {
                id: m.id.clone(),
                name: m.name.clone(),
                display_name: m.display_name.clone(),
                address: m.address.clone(),
                kind: "UserMailbox".into(),
            })
            .collect())
    }

    fn domains(&self) -> Result<Vec<Domain>, Failure> {
        Ok(vec![
            Domain {
                name: SAMPLE_MAIL.into(),
                default: true,
            },
            Domain {
                name: SAMPLE_DOMAIN.into(),
                default: false,
            },
        ])
    }

    fn databases(&self) -> Result<Vec<String>, Failure> {
        Ok(vec!["DB01".into()])
    }

    fn units(&self) -> Result<Vec<Unit>, Failure> {
        Ok(["Contatos", "Grupos", "Pessoas", "Users"]
            .iter()
            .map(|name| {
                let kind = if *name == "Users" { "CN" } else { "OU" };
                Unit {
                    dn: format!("{kind}={name},DC=exemplo,DC=local"),
                    path: format!("{SAMPLE_DOMAIN}/{name}"),
                }
            })
            .collect())
    }

    fn users(&self, query: &str) -> Result<Vec<User>, Failure> {
        let query = query.trim().to_lowercase();
        let mut users: Vec<User> = self
            .state()
            .users
            .iter()
            .filter(|u| {
                query.is_empty()
                    || u.display_name.to_lowercase().split(' ').any(|w| w.starts_with(&query))
                    || u.account.to_lowercase().starts_with(&query)
            })
            .cloned()
            .collect();
        users.sort_by_key(|u| u.display_name.to_lowercase());
        Ok(users)
    }

    fn user(&self, dn: &str) -> Result<User, Failure> {
        self.state()
            .users
            .iter()
            .find(|u| u.dn == dn)
            .cloned()
            .ok_or_else(|| not_found(dn))
    }

    fn update_user(&self, current: &User, change: &UserChange) -> Result<User, Failure> {
        let mut state = self.state();
        let user = state
            .users
            .iter_mut()
            .find(|u| u.dn == current.dn)
            .ok_or_else(|| not_found(&current.dn))?;
        change.display_name.trim().clone_into(&mut user.display_name);
        change.first.trim().clone_into(&mut user.first);
        change.last.trim().clone_into(&mut user.last);
        change.title.trim().clone_into(&mut user.title);
        change.department.trim().clone_into(&mut user.department);
        change.company.trim().clone_into(&mut user.company);
        change.office.trim().clone_into(&mut user.office);
        change.phone.trim().clone_into(&mut user.phone);
        change.mobile.trim().clone_into(&mut user.mobile);
        change.description.trim().clone_into(&mut user.description);
        Ok(user.clone())
    }

    fn reset_password(&self, dn: &str, reset: &Reset) -> Result<String, Failure> {
        let mut state = self.state();
        let user = state
            .users
            .iter_mut()
            .find(|u| u.dn == dn)
            .ok_or_else(|| not_found(dn))?;
        if user.account == "voce" {
            return Err(
                "Esta é a conta com que o PMail entra: troque a senha dela pelo Windows e depois nas \
                        configurações da conta."
                    .into(),
            );
        }
        if reset.must_change && user.never_expires {
            return Err(
                "A senha desta conta nunca expira, então ela não pode ser obrigada a trocar no próximo logon.".into(),
            );
        }
        user.must_change = reset.must_change;
        if reset.unlock {
            user.locked = false;
        }
        Ok(if reset.password.is_empty() {
            SAMPLE_PASSWORD.to_owned()
        } else {
            reset.password.clone()
        })
    }

    fn unlock(&self, dn: &str) -> Result<(), Failure> {
        let mut state = self.state();
        let user = state
            .users
            .iter_mut()
            .find(|u| u.dn == dn)
            .ok_or_else(|| not_found(dn))?;
        user.locked = false;
        Ok(())
    }

    fn set_enabled(&self, dn: &str, enabled: bool) -> Result<(), Failure> {
        let mut state = self.state();
        let user = state
            .users
            .iter_mut()
            .find(|u| u.dn == dn)
            .ok_or_else(|| not_found(dn))?;
        if !enabled && user.account == "voce" {
            return Err("O PMail não desativa a conta com que ele mesmo entra.".into());
        }
        user.enabled = enabled;
        Ok(())
    }

    fn directory_groups(&self, query: &str) -> Result<Vec<DirectoryGroup>, Failure> {
        let query = query.trim().to_lowercase();
        let mut groups: Vec<DirectoryGroup> = self
            .state()
            .groups
            .iter()
            .map(|(g, _)| DirectoryGroup {
                dn: format!("CN={},OU=Grupos,DC=exemplo,DC=local", g.name),
                name: g.name.clone(),
                description: String::new(),
                mail: g.address.clone(),
            })
            .chain(std::iter::once(DirectoryGroup {
                dn: "CN=Acesso VPN,OU=Grupos,DC=exemplo,DC=local".into(),
                name: "Acesso VPN".into(),
                description: "Quem entra pela VPN".into(),
                mail: String::new(),
            }))
            .filter(|g| query.is_empty() || g.name.to_lowercase().starts_with(&query))
            .collect();
        groups.sort_by_key(|g| g.name.to_lowercase());
        Ok(groups)
    }

    fn membership(&self, user: &str, group: &str, join: bool) -> Result<(), Failure> {
        let mut state = self.state();
        let found = state
            .users
            .iter_mut()
            .find(|u| u.dn == user)
            .ok_or_else(|| not_found(user))?;
        let had = found.groups.iter().any(|g| g == group);
        match (join, had) {
            (true, true) => Err("O usuário já é membro do grupo.".into()),
            (false, false) => Err("O usuário não é membro do grupo.".into()),
            (true, false) => {
                found.groups.push(group.to_owned());
                Ok(())
            }
            (false, true) => {
                found.groups.retain(|g| g != group);
                Ok(())
            }
        }
    }
}

fn person_from(new: &NewMailbox, alias: &str) -> User {
    let display = new.display_name.trim();
    let mut user = person(display, new.first.trim(), new.last.trim(), new.account.trim(), "", "");
    user.mail = format!("{alias}@{SAMPLE_MAIL}");
    user
}
