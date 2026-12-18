//! Exchange's cmdlets, typed: what each listing reads and what each change sends. A change sends only what differs
//! from the object as read, so a field left alone is never rewritten (and Exchange's address policy keeps the
//! addresses it made unless one is changed here).

use chrono::NaiveDateTime;
use psrp_rs::{Command, PsValue};

use crate::model::{
    Access, ContactFields, Domain, Group, GroupChange, MailContact, Mailbox, MailboxChange, MailboxKind, Member,
    NewGroup, NewMailbox, Recipient, Restriction, Right, Usage,
};
use crate::powershell::{Session, command};
use crate::value::{bytes, flag, list, number, property, some, text, texts};
use crate::{Error, Result};

/// How many recipients a search in a picker brings.
const PICKED: i32 = 30;

const GROUP_FIELDS: &[&str] = &[
    "Guid",
    "Name",
    "DisplayName",
    "Alias",
    "PrimarySmtpAddress",
    "EmailAddresses",
    "GroupType",
    "ManagedBy",
    "MemberJoinRestriction",
    "MemberDepartRestriction",
    "RequireSenderAuthenticationEnabled",
    "HiddenFromAddressListsEnabled",
    "OrganizationalUnit",
];

const MEMBER_FIELDS: &[&str] = &[
    "Guid",
    "Name",
    "DisplayName",
    "PrimarySmtpAddress",
    "RecipientTypeDetails",
];

const MAILBOX_FIELDS: &[&str] = &[
    "Guid",
    "Name",
    "DisplayName",
    "Alias",
    "PrimarySmtpAddress",
    "EmailAddresses",
    "RecipientTypeDetails",
    "HiddenFromAddressListsEnabled",
    "ForwardingAddress",
    "ForwardingSmtpAddress",
    "DeliverToMailboxAndForward",
    "GrantSendOnBehalfTo",
    "Database",
    "OrganizationalUnit",
    "UserPrincipalName",
    "SamAccountName",
    "WhenCreated",
    "IssueWarningQuota",
    "ProhibitSendQuota",
    "ProhibitSendReceiveQuota",
    "UseDatabaseQuotaDefaults",
];

const CONTACT_FIELDS: &[&str] = &[
    "Guid",
    "Name",
    "DisplayName",
    "Alias",
    "ExternalEmailAddress",
    "HiddenFromAddressListsEnabled",
    "OrganizationalUnit",
];

/// `Select-Object` keeping `fields`: Exchange's objects carry a hundred properties or more.
fn select(fields: &[&str]) -> Command {
    Command::new("Select-Object").with_parameter(
        "Property",
        PsValue::List(fields.iter().map(|f| PsValue::String((*f).to_owned())).collect()),
    )
}

fn identity(id: &str) -> (&'static str, PsValue) {
    ("Identity", PsValue::String(id.to_owned()))
}

fn yes(value: bool) -> PsValue {
    PsValue::Bool(value)
}

/// `-Confirm:$false`: the cmdlets that remove ask otherwise, and a remote session cannot answer.
fn unconfirmed() -> (&'static str, PsValue) {
    ("Confirm", PsValue::Bool(false))
}

fn date(value: Option<&PsValue>) -> Option<NaiveDateTime> {
    let text = match value? {
        PsValue::DateTime(text) | PsValue::String(text) => text.clone(),
        other => text(Some(other)),
    };
    chrono::DateTime::parse_from_rfc3339(text.trim())
        .map(|d| d.naive_local())
        .ok()
        .or_else(|| NaiveDateTime::parse_from_str(text.trim(), "%Y-%m-%dT%H:%M:%S%.f").ok())
}

/// A plain address from Exchange's `SMTP:`/`smtp:` form.
fn plain(address: &str) -> String {
    let address = address.trim();
    match address.split_once(':') {
        Some((kind, rest)) if kind.eq_ignore_ascii_case("smtp") => rest.to_owned(),
        _ => address.to_owned(),
    }
}

/// A group as `Get-DistributionGroup` writes it.
#[must_use]
pub fn group_of(value: &PsValue) -> Group {
    let get = |name: &str| property(value, name);
    Group {
        id: text(get("Guid")),
        name: text(get("Name")),
        display_name: text(get("DisplayName")),
        alias: text(get("Alias")),
        address: text(get("PrimarySmtpAddress")),
        addresses: texts(get("EmailAddresses")),
        security: text(get("GroupType")).contains("SecurityEnabled"),
        owners: texts(get("ManagedBy")),
        join: Restriction::parse(&text(get("MemberJoinRestriction"))),
        depart: Restriction::parse(&text(get("MemberDepartRestriction"))),
        internal_only: flag(get("RequireSenderAuthenticationEnabled")),
        hidden: flag(get("HiddenFromAddressListsEnabled")),
        unit: text(get("OrganizationalUnit")),
    }
}

/// A recipient as `Get-Recipient` and `Get-DistributionGroupMember` write it.
#[must_use]
pub fn member_of(value: &PsValue) -> Member {
    let get = |name: &str| property(value, name);
    Member {
        id: text(get("Guid")),
        name: text(get("Name")),
        display_name: text(get("DisplayName")),
        address: text(get("PrimarySmtpAddress")),
        kind: text(get("RecipientTypeDetails")),
    }
}

/// A mailbox as `Get-Mailbox` writes it.
#[must_use]
pub fn mailbox_of(value: &PsValue) -> Mailbox {
    let get = |name: &str| property(value, name);
    Mailbox {
        id: text(get("Guid")),
        name: text(get("Name")),
        display_name: text(get("DisplayName")),
        alias: text(get("Alias")),
        address: text(get("PrimarySmtpAddress")),
        addresses: texts(get("EmailAddresses")),
        kind: MailboxKind::parse(&text(get("RecipientTypeDetails"))),
        hidden: flag(get("HiddenFromAddressListsEnabled")),
        forward_to: text(get("ForwardingAddress")),
        forward_smtp: plain(&text(get("ForwardingSmtpAddress"))),
        keep_forwarded: flag(get("DeliverToMailboxAndForward")),
        send_on_behalf: texts(get("GrantSendOnBehalfTo")),
        database: text(get("Database")),
        unit: text(get("OrganizationalUnit")),
        user_principal: text(get("UserPrincipalName")),
        account: text(get("SamAccountName")),
        created: date(get("WhenCreated")),
        warning_quota: text(get("IssueWarningQuota")),
        send_quota: text(get("ProhibitSendQuota")),
        receive_quota: text(get("ProhibitSendReceiveQuota")),
        database_quotas: flag(get("UseDatabaseQuotaDefaults")),
    }
}

/// A mail contact as `Get-MailContact` writes it.
#[must_use]
pub fn contact_of(value: &PsValue) -> MailContact {
    let get = |name: &str| property(value, name);
    MailContact {
        id: text(get("Guid")),
        name: text(get("Name")),
        display_name: text(get("DisplayName")),
        alias: text(get("Alias")),
        external: plain(&text(get("ExternalEmailAddress"))),
        hidden: flag(get("HiddenFromAddressListsEnabled")),
        unit: text(get("OrganizationalUnit")),
    }
}

/// Every distribution group, by display name.
///
/// # Errors
/// When Exchange refuses.
pub fn groups(session: &Session) -> Result<Vec<Group>> {
    let out = session.run(&[
        command("Get-DistributionGroup", vec![("ResultSize", some("Unlimited"))]),
        select(GROUP_FIELDS),
    ])?;
    let mut groups: Vec<Group> = out.iter().map(group_of).collect();
    groups.sort_by_key(|g| g.display_name.to_lowercase());
    Ok(groups)
}

/// One group, read again.
///
/// # Errors
/// When Exchange does not find it.
pub fn group(session: &Session, id: &str) -> Result<Group> {
    let out = session.run(&[
        command("Get-DistributionGroup", vec![identity(id)]),
        select(GROUP_FIELDS),
    ])?;
    out.first()
        .map(group_of)
        .ok_or_else(|| Error::Exchange(format!("O grupo {id} não foi encontrado.")))
}

/// A group's members, by display name.
///
/// # Errors
/// When Exchange refuses.
pub fn members(session: &Session, group: &str) -> Result<Vec<Member>> {
    let out = session.run(&[
        command(
            "Get-DistributionGroupMember",
            vec![identity(group), ("ResultSize", some("Unlimited"))],
        ),
        select(MEMBER_FIELDS),
    ])?;
    let mut members: Vec<Member> = out.iter().map(member_of).collect();
    members.sort_by_key(|m| m.display_name.to_lowercase());
    Ok(members)
}

/// The commands that make `new`: the group, then what `New-DistributionGroup` does not take.
#[must_use]
pub fn create_group_commands(new: &NewGroup) -> Vec<Command> {
    vec![command(
        "New-DistributionGroup",
        vec![
            ("Name", some(&new.name)),
            ("DisplayName", some(&new.display_name)),
            ("Alias", some(&new.alias)),
            ("PrimarySmtpAddress", some(&new.address)),
            ("Type", some(if new.security { "Security" } else { "Distribution" })),
            ("OrganizationalUnit", some(&new.unit)),
            (
                "ManagedBy",
                if new.owners.is_empty() {
                    PsValue::Null
                } else {
                    list(&new.owners)
                },
            ),
            (
                "Members",
                if new.members.is_empty() {
                    PsValue::Null
                } else {
                    list(&new.members)
                },
            ),
            ("MemberJoinRestriction", some(new.join.name())),
            ("MemberDepartRestriction", some(new.depart.name())),
            ("RequireSenderAuthenticationEnabled", yes(new.internal_only)),
        ],
    )]
}

/// Makes a group; it as Exchange made it.
///
/// # Errors
/// When Exchange refuses it: a name or address taken, an owner not found.
pub fn create_group(session: &Session, new: &NewGroup) -> Result<Group> {
    let out = session.run(&create_group_commands(new))?;
    let made = out
        .first()
        .map(group_of)
        .ok_or_else(|| Error::Exchange("O Exchange não devolveu o grupo criado.".into()))?;
    if new.hidden {
        session.run(&[command(
            "Set-DistributionGroup",
            vec![identity(&made.id), ("HiddenFromAddressListsEnabled", yes(true))],
        )])?;
    }
    group(session, &made.id)
}

/// The `Set-DistributionGroup` that turns `current` into `change`, with only what differs; none when nothing does.
#[must_use]
pub fn update_group_command(current: &Group, change: &GroupChange) -> Option<Command> {
    let mut parameters: Vec<(&str, PsValue)> = Vec::new();
    if change.display_name.trim() != current.display_name {
        parameters.push(("DisplayName", PsValue::String(change.display_name.trim().to_owned())));
    }
    if change.alias.trim() != current.alias && !change.alias.trim().is_empty() {
        parameters.push(("Alias", PsValue::String(change.alias.trim().to_owned())));
    }
    if !change.address.trim().is_empty() && !change.address.trim().eq_ignore_ascii_case(&current.address) {
        parameters.push(("EmailAddressPolicyEnabled", yes(false)));
        parameters.push(("PrimarySmtpAddress", PsValue::String(change.address.trim().to_owned())));
    }
    if change.owners != current.owners {
        parameters.push(("ManagedBy", list(&change.owners)));
    }
    if change.join != current.join {
        parameters.push(("MemberJoinRestriction", some(change.join.name())));
    }
    if change.depart != current.depart {
        parameters.push(("MemberDepartRestriction", some(change.depart.name())));
    }
    if change.internal_only != current.internal_only {
        parameters.push(("RequireSenderAuthenticationEnabled", yes(change.internal_only)));
    }
    if change.hidden != current.hidden {
        parameters.push(("HiddenFromAddressListsEnabled", yes(change.hidden)));
    }
    if parameters.is_empty() {
        return None;
    }
    let mut command =
        Command::new("Set-DistributionGroup").with_parameter("Identity", PsValue::String(current.id.clone()));
    for (name, value) in parameters {
        command = command.with_parameter(name, value);
    }
    Some(command.with_switch("BypassSecurityGroupManagerCheck"))
}

/// Changes a group.
///
/// # Errors
/// When Exchange refuses the change.
pub fn update_group(session: &Session, current: &Group, change: &GroupChange) -> Result<Group> {
    if let Some(command) = update_group_command(current, change) {
        session.run(&[command])?;
    }
    group(session, &current.id)
}

/// Adds `member` (a name, address or id) to a group.
///
/// # Errors
/// When Exchange refuses: the member not found or already in it.
pub fn add_member(session: &Session, group: &str, member: &str) -> Result<()> {
    session
        .run(&[command(
            "Add-DistributionGroupMember",
            vec![identity(group), ("Member", some(member))],
        )
        .with_switch("BypassSecurityGroupManagerCheck")])
        .map(|_| ())
}

/// Takes `member` out of a group.
///
/// # Errors
/// When Exchange refuses.
pub fn remove_member(session: &Session, group: &str, member: &str) -> Result<()> {
    session
        .run(&[command(
            "Remove-DistributionGroupMember",
            vec![identity(group), ("Member", some(member)), unconfirmed()],
        )
        .with_switch("BypassSecurityGroupManagerCheck")])
        .map(|_| ())
}

/// Removes a group.
///
/// # Errors
/// When Exchange refuses.
pub fn delete_group(session: &Session, group: &str) -> Result<()> {
    session
        .run(&[
            command("Remove-DistributionGroup", vec![identity(group), unconfirmed()])
                .with_switch("BypassSecurityGroupManagerCheck"),
        ])
        .map(|_| ())
}

/// Every mailbox, by display name.
///
/// # Errors
/// When Exchange refuses.
pub fn mailboxes(session: &Session) -> Result<Vec<Mailbox>> {
    let out = session.run(&[
        command("Get-Mailbox", vec![("ResultSize", some("Unlimited"))]),
        select(MAILBOX_FIELDS),
    ])?;
    let mut mailboxes: Vec<Mailbox> = out.iter().map(mailbox_of).collect();
    mailboxes.sort_by_key(|m| m.display_name.to_lowercase());
    Ok(mailboxes)
}

/// One mailbox, read again.
///
/// # Errors
/// When Exchange does not find it.
pub fn mailbox(session: &Session, id: &str) -> Result<Mailbox> {
    let out = session.run(&[command("Get-Mailbox", vec![identity(id)]), select(MAILBOX_FIELDS)])?;
    out.first()
        .map(mailbox_of)
        .ok_or_else(|| Error::Exchange(format!("A caixa {id} não foi encontrada.")))
}

/// What a mailbox holds.
///
/// # Errors
/// When Exchange refuses.
pub fn usage(session: &Session, id: &str) -> Result<Usage> {
    let out = session.run(&[command("Get-MailboxStatistics", vec![identity(id)])])?;
    let Some(stats) = out.first() else {
        return Ok(Usage::default());
    };
    Ok(Usage {
        bytes: bytes(&text(property(stats, "TotalItemSize"))),
        items: number(property(stats, "ItemCount")),
        last_logon: date(property(stats, "LastLogonTime")),
    })
}

/// Whether a permission entry is one given to someone, not the mailbox's own, inherited or a denial.
fn granted(entry: &PsValue) -> Option<String> {
    let user = text(property(entry, "User"));
    let own = user.ends_with("\\SELF") || user.is_empty();
    if own || flag(property(entry, "IsInherited")) || flag(property(entry, "Deny")) {
        return None;
    }
    Some(user)
}

/// The full access entries given to people: `Get-MailboxPermission`'s, without the mailbox's own, the inherited
/// ones and the denials.
#[must_use]
pub fn full_access_of(entries: &[PsValue]) -> Vec<String> {
    let mut users: Vec<String> = entries
        .iter()
        .filter(|e| {
            texts(property(e, "AccessRights"))
                .iter()
                .any(|r| r.contains("FullAccess"))
        })
        .filter_map(granted)
        .collect();
    users.sort();
    users.dedup();
    users
}

/// The send-as entries given to people: `Get-ADPermission`'s with the `Send-As` right.
#[must_use]
pub fn send_as_of(entries: &[PsValue]) -> Vec<String> {
    let mut users: Vec<String> = entries
        .iter()
        .filter(|e| {
            texts(property(e, "ExtendedRights"))
                .iter()
                .any(|r| r.eq_ignore_ascii_case("Send-As"))
        })
        .filter_map(granted)
        .collect();
    users.sort();
    users.dedup();
    users
}

/// Who may use a mailbox besides its owner.
///
/// # Errors
/// When Exchange refuses.
pub fn access(session: &Session, mailbox: &Mailbox) -> Result<Access> {
    let full = session.run(&[command("Get-MailboxPermission", vec![identity(&mailbox.id)])])?;
    let send_as = session.run(&[command("Get-ADPermission", vec![identity(&mailbox.id)])])?;
    Ok(Access {
        full: full_access_of(&full),
        send_as: send_as_of(&send_as),
        on_behalf: mailbox.send_on_behalf.clone(),
    })
}

/// The command that gives (`grant`) or takes away `right` on a mailbox from `user`.
#[must_use]
pub fn access_command(mailbox: &str, user: &str, right: Right, grant: bool) -> Command {
    let user_value = some(user);
    match (right, grant) {
        (Right::Full, true) => command(
            "Add-MailboxPermission",
            vec![
                identity(mailbox),
                ("User", user_value),
                ("AccessRights", some("FullAccess")),
                ("InheritanceType", some("All")),
                ("AutoMapping", yes(true)),
            ],
        ),
        (Right::Full, false) => command(
            "Remove-MailboxPermission",
            vec![
                identity(mailbox),
                ("User", user_value),
                ("AccessRights", some("FullAccess")),
                ("InheritanceType", some("All")),
                unconfirmed(),
            ],
        ),
        (Right::SendAs, true) => command(
            "Add-ADPermission",
            vec![
                identity(mailbox),
                ("User", user_value),
                ("ExtendedRights", some("Send-As")),
            ],
        ),
        (Right::SendAs, false) => command(
            "Remove-ADPermission",
            vec![
                identity(mailbox),
                ("User", user_value),
                ("ExtendedRights", some("Send-As")),
                unconfirmed(),
            ],
        ),
        (Right::OnBehalf, grant) => command(
            "Set-Mailbox",
            vec![
                identity(mailbox),
                (
                    "GrantSendOnBehalfTo",
                    PsValue::Dict(vec![(
                        PsValue::String(if grant { "Add" } else { "Remove" }.to_owned()),
                        PsValue::String(user.trim().to_owned()),
                    )]),
                ),
            ],
        ),
    }
}

/// Gives or takes away a right on a mailbox.
///
/// # Errors
/// When Exchange refuses: the user not found, the right already there or not.
pub fn set_access(session: &Session, mailbox: &str, user: &str, right: Right, grant: bool) -> Result<()> {
    session.run(&[access_command(mailbox, user, right, grant)]).map(|_| ())
}

/// The addresses a mailbox keeps after an edit: the primary (`SMTP:`), the others (`smtp:`), and every address of
/// another kind (`X500:`, `SIP:`…) as it was.
#[must_use]
pub fn addresses_for(current: &[String], primary: &str, others: &[String]) -> Vec<String> {
    let mut kept: Vec<String> = vec![format!("SMTP:{}", primary.trim())];
    for other in others {
        let other = plain(other);
        if !other.is_empty() && !other.eq_ignore_ascii_case(primary.trim()) {
            let entry = format!("smtp:{other}");
            if !kept.iter().any(|k| k.eq_ignore_ascii_case(&entry)) {
                kept.push(entry);
            }
        }
    }
    kept.extend(
        current
            .iter()
            .filter(|a| !a.to_ascii_lowercase().starts_with("smtp:"))
            .cloned(),
    );
    kept
}

/// The plain addresses of a mailbox besides its primary.
#[must_use]
pub fn other_addresses(mailbox: &Mailbox) -> Vec<String> {
    mailbox
        .addresses
        .iter()
        .filter(|a| a.starts_with("smtp:"))
        .map(|a| plain(a))
        .filter(|a| !a.eq_ignore_ascii_case(&mailbox.address))
        .collect()
}

/// The `Set-Mailbox` that turns `current` into `change`, with only what differs; none when nothing does.
#[must_use]
pub fn update_mailbox_command(current: &Mailbox, change: &MailboxChange) -> Option<Command> {
    let mut parameters: Vec<(&str, PsValue)> = Vec::new();
    if change.display_name.trim() != current.display_name {
        parameters.push(("DisplayName", PsValue::String(change.display_name.trim().to_owned())));
    }
    if change.alias.trim() != current.alias && !change.alias.trim().is_empty() {
        parameters.push(("Alias", PsValue::String(change.alias.trim().to_owned())));
    }
    let primary = change.address.trim();
    let mut others: Vec<String> = change.other_addresses.iter().map(|a| a.trim().to_lowercase()).collect();
    others.sort();
    let mut had: Vec<String> = other_addresses(current).iter().map(|a| a.to_lowercase()).collect();
    had.sort();
    if !primary.is_empty() && (!primary.eq_ignore_ascii_case(&current.address) || others != had) {
        parameters.push(("EmailAddressPolicyEnabled", yes(false)));
        parameters.push((
            "EmailAddresses",
            list(&addresses_for(&current.addresses, primary, &change.other_addresses)),
        ));
    }
    if change.hidden != current.hidden {
        parameters.push(("HiddenFromAddressListsEnabled", yes(change.hidden)));
    }
    if change.forward_to.trim() != current.forward_to {
        parameters.push(("ForwardingAddress", some(&change.forward_to)));
    }
    if change.forward_smtp.trim() != current.forward_smtp {
        let smtp = change.forward_smtp.trim();
        parameters.push((
            "ForwardingSmtpAddress",
            if smtp.is_empty() {
                PsValue::Null
            } else {
                PsValue::String(format!("smtp:{smtp}"))
            },
        ));
    }
    if change.keep_forwarded != current.keep_forwarded {
        parameters.push(("DeliverToMailboxAndForward", yes(change.keep_forwarded)));
    }
    if let Some(kind) = &change.kind
        && *kind != current.kind
    {
        match kind {
            MailboxKind::Shared => parameters.push(("Type", some("Shared"))),
            MailboxKind::User => parameters.push(("Type", some("Regular"))),
            MailboxKind::Room => parameters.push(("Type", some("Room"))),
            MailboxKind::Equipment => parameters.push(("Type", some("Equipment"))),
            MailboxKind::Other(_) => {}
        }
    }
    if change.database_quotas != current.database_quotas {
        parameters.push(("UseDatabaseQuotaDefaults", yes(change.database_quotas)));
    }
    if !change.database_quotas {
        for (name, now, was) in [
            ("IssueWarningQuota", &change.warning_quota, &current.warning_quota),
            ("ProhibitSendQuota", &change.send_quota, &current.send_quota),
            (
                "ProhibitSendReceiveQuota",
                &change.receive_quota,
                &current.receive_quota,
            ),
        ] {
            let now = now.trim();
            if !now.is_empty() && !same_size(now, was) {
                parameters.push((name, PsValue::String(now.to_owned())));
            }
        }
    }
    if parameters.is_empty() {
        return None;
    }
    let mut command = Command::new("Set-Mailbox").with_parameter("Identity", PsValue::String(current.id.clone()));
    for (name, value) in parameters {
        command = command.with_parameter(name, value);
    }
    Some(command)
}

/// Whether a quota typed (`2 GB`, `2GB`, `Unlimited`) is the one Exchange wrote (`2 GB (2,147,483,648 bytes)`).
fn same_size(typed: &str, written: &str) -> bool {
    let squash = |s: &str| s.split(" (").next().unwrap_or_default().replace(' ', "").to_lowercase();
    squash(typed) == squash(written)
}

/// Changes a mailbox.
///
/// # Errors
/// When Exchange refuses the change.
pub fn update_mailbox(session: &Session, current: &Mailbox, change: &MailboxChange) -> Result<Mailbox> {
    if let Some(command) = update_mailbox_command(current, change) {
        session.run(&[command])?;
    }
    mailbox(session, &current.id)
}

/// The `New-Mailbox` for `new`, with `password` the sealed first password of a person's mailbox.
#[must_use]
pub fn create_mailbox_command(new: &NewMailbox, domain: &str, password: PsValue) -> Command {
    let name = if new.name.trim().is_empty() {
        new.display_name.trim()
    } else {
        new.name.trim()
    };
    let mut parameters: Vec<(&str, PsValue)> = vec![
        ("Name", some(name)),
        ("DisplayName", some(&new.display_name)),
        ("Alias", some(&new.alias)),
        ("FirstName", some(&new.first)),
        ("LastName", some(&new.last)),
        ("PrimarySmtpAddress", some(&new.address)),
        ("OrganizationalUnit", some(&new.unit)),
        ("Database", some(&new.database)),
    ];
    let mut command = match new.kind {
        MailboxKind::User | MailboxKind::Other(_) => {
            let account = new.account.trim();
            let principal = if new.user_principal.trim().is_empty() && !account.is_empty() {
                format!("{account}@{domain}")
            } else {
                new.user_principal.trim().to_owned()
            };
            parameters.push(("SamAccountName", some(account)));
            parameters.push(("UserPrincipalName", some(&principal)));
            parameters.push(("Password", password));
            parameters.push(("ResetPasswordOnNextLogon", yes(new.must_change)));
            command("New-Mailbox", parameters)
        }
        MailboxKind::Shared => command("New-Mailbox", parameters).with_switch("Shared"),
        MailboxKind::Room => command("New-Mailbox", parameters).with_switch("Room"),
        MailboxKind::Equipment => command("New-Mailbox", parameters).with_switch("Equipment"),
    };
    if matches!(
        new.kind,
        MailboxKind::Shared | MailboxKind::Room | MailboxKind::Equipment
    ) && !new.account.trim().is_empty()
    {
        command = command.with_parameter("SamAccountName", PsValue::String(new.account.trim().to_owned()));
    }
    command
}

/// Makes a mailbox, and for a person their account; it as Exchange made it.
///
/// # Errors
/// When Exchange refuses it: a name taken, a password the domain's policy refuses.
pub fn create_mailbox(session: &Session, new: &NewMailbox, domain: &str, password: Option<&str>) -> Result<Mailbox> {
    let out = session.run_with(password, |sealed| vec![create_mailbox_command(new, domain, sealed)])?;
    let made = out
        .first()
        .map(mailbox_of)
        .ok_or_else(|| Error::Exchange("O Exchange não devolveu a caixa criada.".into()))?;
    // It exists now, with its password set: a failed second read keeps what New-Mailbox said.
    Ok(mailbox(session, &made.id).unwrap_or(made))
}

/// Takes a mailbox away and keeps its account (`delete_account` false), or removes both.
///
/// # Errors
/// When Exchange refuses.
pub fn remove_mailbox(session: &Session, id: &str, delete_account: bool) -> Result<()> {
    let cmdlet = if delete_account {
        "Remove-Mailbox"
    } else {
        "Disable-Mailbox"
    };
    session
        .run(&[command(cmdlet, vec![identity(id), unconfirmed()])])
        .map(|_| ())
}

/// Every mail contact, by display name.
///
/// # Errors
/// When Exchange refuses.
pub fn contacts(session: &Session) -> Result<Vec<MailContact>> {
    let out = session.run(&[
        command("Get-MailContact", vec![("ResultSize", some("Unlimited"))]),
        select(CONTACT_FIELDS),
    ])?;
    let mut contacts: Vec<MailContact> = out.iter().map(contact_of).collect();
    contacts.sort_by_key(|c| c.display_name.to_lowercase());
    Ok(contacts)
}

fn contact(session: &Session, id: &str) -> Result<MailContact> {
    let out = session.run(&[command("Get-MailContact", vec![identity(id)]), select(CONTACT_FIELDS)])?;
    out.first()
        .map(contact_of)
        .ok_or_else(|| Error::Exchange(format!("O contato {id} não foi encontrado.")))
}

/// Makes a mail contact.
///
/// # Errors
/// When Exchange refuses it.
pub fn create_contact(session: &Session, fields: &ContactFields) -> Result<MailContact> {
    let name = if fields.name.trim().is_empty() {
        fields.display_name.trim()
    } else {
        fields.name.trim()
    };
    let out = session.run(&[command(
        "New-MailContact",
        vec![
            ("Name", some(name)),
            ("DisplayName", some(&fields.display_name)),
            ("FirstName", some(&fields.first)),
            ("LastName", some(&fields.last)),
            ("Alias", some(&fields.alias)),
            ("ExternalEmailAddress", some(&fields.external)),
            ("OrganizationalUnit", some(&fields.unit)),
        ],
    )])?;
    let made = out
        .first()
        .map(contact_of)
        .ok_or_else(|| Error::Exchange("O Exchange não devolveu o contato criado.".into()))?;
    if fields.hidden {
        session.run(&[command(
            "Set-MailContact",
            vec![identity(&made.id), ("HiddenFromAddressListsEnabled", yes(true))],
        )])?;
    }
    contact(session, &made.id)
}

/// The `Set-MailContact` that turns `current` into `fields`, with only what differs; none when nothing does.
#[must_use]
pub fn update_contact_command(current: &MailContact, fields: &ContactFields) -> Option<Command> {
    let mut parameters: Vec<(&str, PsValue)> = Vec::new();
    if fields.display_name.trim() != current.display_name {
        parameters.push(("DisplayName", PsValue::String(fields.display_name.trim().to_owned())));
    }
    if fields.alias.trim() != current.alias && !fields.alias.trim().is_empty() {
        parameters.push(("Alias", PsValue::String(fields.alias.trim().to_owned())));
    }
    if !fields.external.trim().is_empty() && !fields.external.trim().eq_ignore_ascii_case(&current.external) {
        parameters.push((
            "ExternalEmailAddress",
            PsValue::String(fields.external.trim().to_owned()),
        ));
    }
    if fields.hidden != current.hidden {
        parameters.push(("HiddenFromAddressListsEnabled", yes(fields.hidden)));
    }
    if parameters.is_empty() {
        return None;
    }
    let mut command = Command::new("Set-MailContact").with_parameter("Identity", PsValue::String(current.id.clone()));
    for (name, value) in parameters {
        command = command.with_parameter(name, value);
    }
    Some(command)
}

/// Changes a mail contact.
///
/// # Errors
/// When Exchange refuses the change.
pub fn update_contact(session: &Session, current: &MailContact, fields: &ContactFields) -> Result<MailContact> {
    if let Some(command) = update_contact_command(current, fields) {
        session.run(&[command])?;
    }
    contact(session, &current.id)
}

/// Removes a mail contact.
///
/// # Errors
/// When Exchange refuses.
pub fn delete_contact(session: &Session, id: &str) -> Result<()> {
    session
        .run(&[command("Remove-MailContact", vec![identity(id), unconfirmed()])])
        .map(|_| ())
}

/// The recipients whose name, alias or address starts with `query` (Exchange's ambiguous name resolution).
///
/// # Errors
/// When Exchange refuses.
pub fn recipients(session: &Session, query: &str) -> Result<Vec<Recipient>> {
    let query = query.trim();
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let out = session.run(&[
        command(
            "Get-Recipient",
            vec![("Anr", some(query)), ("ResultSize", PsValue::I32(PICKED))],
        ),
        select(MEMBER_FIELDS),
    ])?;
    Ok(out
        .iter()
        .map(|v| {
            let m = member_of(v);
            Recipient {
                id: m.id,
                name: m.name,
                display_name: m.display_name,
                address: m.address,
                kind: m.kind,
            }
        })
        .collect())
}

/// The domains the organization takes mail for, the default first.
///
/// # Errors
/// When Exchange refuses.
pub fn domains(session: &Session) -> Result<Vec<Domain>> {
    let out = session.run(&[command("Get-AcceptedDomain", vec![])])?;
    let mut domains: Vec<Domain> = out
        .iter()
        .map(|d| Domain {
            name: text(property(d, "DomainName")),
            default: flag(property(d, "Default")),
        })
        .collect();
    domains.sort_by_key(|d| (!d.default, d.name.clone()));
    Ok(domains)
}

/// The mailbox databases, by name.
///
/// # Errors
/// When Exchange refuses.
pub fn databases(session: &Session) -> Result<Vec<String>> {
    let out = session.run(&[command("Get-MailboxDatabase", vec![])])?;
    let mut names: Vec<String> = out.iter().map(|d| text(property(d, "Name"))).collect();
    names.sort();
    Ok(names)
}

#[cfg(test)]
mod tests {
    use psrp_rs::PsObject;

    use super::*;

    fn object(properties: Vec<(&str, PsValue)>) -> PsValue {
        let mut object = PsObject::new();
        for (name, value) in properties {
            object.properties.insert(name.to_owned(), value);
        }
        PsValue::Object(object)
    }

    fn strings(items: &[&str]) -> PsValue {
        object(vec![(
            "_value",
            PsValue::List(items.iter().map(|i| PsValue::String((*i).to_owned())).collect()),
        )])
    }

    fn denial(value: bool) -> PsValue {
        let mut object = PsObject::new();
        object.to_string = Some(if value { "True" } else { "False" }.to_owned());
        PsValue::Object(object)
    }

    #[test]
    fn a_group_reads_its_kind_owners_and_restrictions() {
        let group = group_of(&object(vec![
            ("Guid", PsValue::String("g1".into())),
            ("DisplayName", PsValue::String("Vendas".into())),
            ("GroupType", PsValue::String("Universal, SecurityEnabled".into())),
            ("ManagedBy", strings(&["corp.example/Users/Ana"])),
            ("MemberJoinRestriction", PsValue::String("ApprovalRequired".into())),
            ("RequireSenderAuthenticationEnabled", PsValue::Bool(true)),
        ]));
        assert_eq!(
            (
                group.security,
                group.owners,
                group.join,
                group.depart,
                group.internal_only
            ),
            (
                true,
                vec!["corp.example/Users/Ana".to_owned()],
                Restriction::ApprovalRequired,
                Restriction::Closed,
                true
            )
        );
    }

    #[test]
    fn full_access_leaves_out_the_mailbox_itself_inherited_entries_and_denials() {
        let entry = |user: &str, inherited: bool, deny: bool| {
            object(vec![
                ("User", PsValue::String(user.into())),
                ("AccessRights", strings(&["FullAccess"])),
                ("IsInherited", PsValue::Bool(inherited)),
                ("Deny", denial(deny)),
            ])
        };
        let entries = [
            entry("NT AUTHORITY\\SELF", false, false),
            entry("CORP\\ana", false, false),
            entry("CORP\\Domain Admins", true, false),
            entry("CORP\\bia", false, true),
        ];
        assert_eq!(full_access_of(&entries), ["CORP\\ana"]);
    }

    #[test]
    fn send_as_is_read_from_the_extended_rights() {
        let entries = [
            object(vec![
                ("User", PsValue::String("CORP\\ana".into())),
                ("ExtendedRights", strings(&["Send-As"])),
                ("IsInherited", PsValue::Bool(false)),
                ("Deny", denial(false)),
            ]),
            object(vec![
                ("User", PsValue::String("CORP\\bia".into())),
                ("ExtendedRights", PsValue::Null),
                ("IsInherited", PsValue::Bool(false)),
                ("Deny", denial(false)),
            ]),
        ];
        assert_eq!(send_as_of(&entries), ["CORP\\ana"]);
    }

    #[test]
    fn an_edit_of_the_addresses_keeps_the_other_kinds() {
        let current = vec![
            "SMTP:ana@corp.example".to_owned(),
            "smtp:ana.souza@corp.example".to_owned(),
            "X500:/o=Org/cn=ana".to_owned(),
        ];
        assert_eq!(
            addresses_for(&current, "ana@corp.example", &["contato@corp.example".to_owned()]),
            [
                "SMTP:ana@corp.example",
                "smtp:contato@corp.example",
                "X500:/o=Org/cn=ana"
            ]
        );
    }

    fn mailbox() -> Mailbox {
        Mailbox {
            id: "m1".into(),
            display_name: "Ana".into(),
            alias: "ana".into(),
            address: "ana@corp.example".into(),
            addresses: vec!["SMTP:ana@corp.example".into()],
            send_quota: "Unlimited".into(),
            warning_quota: "Unlimited".into(),
            receive_quota: "Unlimited".into(),
            database_quotas: true,
            ..Mailbox::default()
        }
    }

    fn change_of(mailbox: &Mailbox) -> MailboxChange {
        MailboxChange {
            display_name: mailbox.display_name.clone(),
            alias: mailbox.alias.clone(),
            address: mailbox.address.clone(),
            other_addresses: other_addresses(mailbox),
            hidden: mailbox.hidden,
            forward_to: mailbox.forward_to.clone(),
            forward_smtp: mailbox.forward_smtp.clone(),
            keep_forwarded: mailbox.keep_forwarded,
            kind: None,
            database_quotas: mailbox.database_quotas,
            warning_quota: mailbox.warning_quota.clone(),
            send_quota: mailbox.send_quota.clone(),
            receive_quota: mailbox.receive_quota.clone(),
        }
    }

    #[test]
    fn a_mailbox_edit_that_changes_nothing_sends_nothing() {
        let current = mailbox();
        assert!(update_mailbox_command(&current, &change_of(&current)).is_none());
    }

    #[test]
    fn a_mailbox_edit_sends_only_what_changed() {
        let current = mailbox();
        let mut change = change_of(&current);
        change.hidden = true;
        change.forward_smtp = "fora@example.net".into();
        let sent = format!("{:?}", update_mailbox_command(&current, &change).unwrap());
        assert!(sent.contains("HiddenFromAddressListsEnabled"), "{sent}");
        assert!(sent.contains("smtp:fora@example.net"), "{sent}");
        assert!(!sent.contains("DisplayName"), "{sent}");
        assert!(!sent.contains("EmailAddresses"), "{sent}");
    }

    #[test]
    fn a_quota_typed_as_exchange_wrote_it_is_no_change() {
        assert!(same_size("2 GB", "2 GB (2,147,483,648 bytes)"));
        assert!(same_size("2GB", "2 GB (2,147,483,648 bytes)"));
        assert!(!same_size("3GB", "2 GB (2,147,483,648 bytes)"));
    }

    #[test]
    fn a_group_edit_that_changes_the_address_turns_the_policy_off() {
        let current = Group {
            id: "g1".into(),
            display_name: "Vendas".into(),
            alias: "vendas".into(),
            address: "vendas@corp.example".into(),
            ..Group::default()
        };
        let change = GroupChange {
            display_name: "Vendas".into(),
            alias: "vendas".into(),
            address: "comercial@corp.example".into(),
            ..GroupChange::default()
        };
        let sent = format!("{:?}", update_group_command(&current, &change).unwrap());
        assert!(sent.contains("EmailAddressPolicyEnabled"), "{sent}");
        assert!(sent.contains("comercial@corp.example"), "{sent}");
    }

    #[test]
    fn a_person_s_mailbox_gets_a_principal_name_in_the_domain() {
        let new = NewMailbox {
            display_name: "Ana Souza".into(),
            account: "ana.souza".into(),
            ..NewMailbox::default()
        };
        let sent = format!(
            "{:?}",
            create_mailbox_command(&new, "corp.example", PsValue::SecureString("x".into()))
        );
        assert!(sent.contains("ana.souza@corp.example"), "{sent}");
        assert!(sent.contains("SecureString"), "{sent}");
    }

    #[test]
    fn a_shared_mailbox_takes_no_password() {
        let new = NewMailbox {
            kind: MailboxKind::Shared,
            display_name: "Financeiro".into(),
            ..NewMailbox::default()
        };
        let sent = format!("{:?}", create_mailbox_command(&new, "corp.example", PsValue::Null));
        assert!(sent.contains("Shared"), "{sent}");
        assert!(!sent.contains("Password"), "{sent}");
    }

    #[test]
    fn a_date_is_read_in_its_own_offset() {
        assert_eq!(
            date(Some(&PsValue::DateTime("2023-05-18T20:09:57-03:00".into()))),
            NaiveDateTime::parse_from_str("2023-05-18 20:09:57", "%Y-%m-%d %H:%M:%S").ok()
        );
    }
}
