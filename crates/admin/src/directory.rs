//! Active Directory over LDAPS (port 636), bound as the account with its password: users, their groups and the
//! organizational units. A domain's controller usually shows a certificate from the domain's own authority, which
//! no machine outside the domain trusts; Detectar shows its SHA-256 and, once kept, only that certificate is
//! accepted. Each call opens its own connection: an idle one is dropped by the controller anyway.

use std::collections::HashSet;
use std::net::{TcpStream, ToSocketAddrs as _};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use chrono::{DateTime, Local, NaiveDateTime, TimeZone as _, Utc};
use ldap3::adapters::{Adapter, EntriesOnly, PagedResults};
use ldap3::{LdapConn, LdapConnSettings, LdapError, LdapResult, Mod, Scope, SearchEntry, ldap_escape};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use serde::{Deserialize, Serialize};

use crate::model::{DirectoryGroup, Reset, Unit, User, UserChange};
use crate::{Config, Error, Login, Result};

/// How long the controller may take to accept a connection, and to answer.
const WAIT: Duration = Duration::from_secs(15);

const ACCOUNT_DISABLED: u32 = 0x2;
const LOCKED_OUT: u32 = 0x10;
const PASSWORD_NEVER_EXPIRES: u32 = 0x10000;

const USER_FIELDS: &[&str] = &[
    "cn",
    "displayName",
    "givenName",
    "sn",
    "sAMAccountName",
    "userPrincipalName",
    "mail",
    "title",
    "department",
    "company",
    "physicalDeliveryOfficeName",
    "telephoneNumber",
    "mobile",
    "description",
    "userAccountControl",
    "msDS-User-Account-Control-Computed",
    "lockoutTime",
    "pwdLastSet",
    "lastLogonTimestamp",
    "whenCreated",
    "memberOf",
];

/// What the controller's certificate is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Certificate {
    /// Its SHA-256, in pairs of hex digits split by colons.
    pub sha256: String,
    /// Whether a known authority vouches for it: no pin is needed then.
    pub trusted: bool,
}

/// What the controller says of itself before any sign-in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Root {
    /// The domain's naming context.
    pub base: String,
    /// The configuration partition's, where Exchange keeps its servers.
    pub configuration: String,
    /// The controller's own name.
    pub host: String,
}

impl Root {
    /// The domain's DNS name, from its naming context.
    #[must_use]
    pub fn domain(&self) -> String {
        domain_of(&self.base)
    }
}

/// `corp.example.com` from `DC=corp,DC=example,DC=com`.
#[must_use]
pub fn domain_of(base: &str) -> String {
    base.split(',')
        .filter_map(|part| {
            let (kind, value) = part.trim().split_once('=')?;
            kind.eq_ignore_ascii_case("DC").then(|| value.to_owned())
        })
        .collect::<Vec<_>>()
        .join(".")
}

/// The SHA-256 of a certificate, as [`Certificate::sha256`] writes it.
#[must_use]
pub fn fingerprint(der: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, der)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":")
}

fn same_pin(a: &str, b: &str) -> bool {
    let squash = |s: &str| {
        s.chars()
            .filter(char::is_ascii_hexdigit)
            .collect::<String>()
            .to_uppercase()
    };
    !squash(a).is_empty() && squash(a) == squash(b)
}

/// Accepts the certificate whose SHA-256 is the pin; with no pin, any, only to read it.
#[derive(Debug)]
struct Pinned {
    pin: Option<String>,
    seen: Arc<Mutex<Option<String>>>,
    provider: Arc<rustls::crypto::CryptoProvider>,
}

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        let found = fingerprint(end_entity.as_ref());
        *self.seen.lock().unwrap_or_else(PoisonError::into_inner) = Some(found.clone());
        match &self.pin {
            None => Ok(ServerCertVerified::assertion()),
            Some(pin) if same_pin(pin, &found) => Ok(ServerCertVerified::assertion()),
            Some(_) => Err(rustls::Error::General("pinned certificate changed".into())),
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

/// The TLS settings for the controller: the pin when there is one, else the known authorities.
fn tls(pin: &str, seen: Arc<Mutex<Option<String>>>) -> Result<Arc<rustls::ClientConfig>> {
    let provider = Arc::new(crate::ring());
    let builder = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(|e| Error::Directory(e.to_string()))?;
    let config = if pin.trim().is_empty() {
        let roots = rustls::RootCertStore {
            roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
        };
        builder.with_root_certificates(roots).with_no_client_auth()
    } else {
        builder
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(Pinned {
                pin: Some(pin.to_owned()),
                seen,
                provider,
            }))
            .with_no_client_auth()
    };
    Ok(Arc::new(config))
}

/// The host and port of the controller's LDAPS.
fn ldaps(controller: &str) -> (String, u16) {
    let controller = controller.trim();
    match controller.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') && port.parse::<u16>().is_ok() => {
            (host.to_owned(), port.parse().unwrap_or(636))
        }
        _ => (controller.trim_matches(['[', ']']).to_owned(), 636),
    }
}

/// Reads the controller's certificate: a TLS handshake, nothing sent after it.
///
/// # Errors
/// When the controller is out of reach or speaks no TLS on 636.
pub fn certificate(controller: &str) -> Result<Certificate> {
    let (host, port) = ldaps(controller);
    let seen = Arc::new(Mutex::new(None));
    let provider = Arc::new(crate::ring());
    let config = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(|e| Error::Directory(e.to_string()))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Pinned {
            pin: None,
            seen: seen.clone(),
            provider,
        }))
        .with_no_client_auth();
    handshake(&host, port, Arc::new(config))?;
    let sha256 = seen
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
        .ok_or_else(|| Error::Directory("o controlador não mostrou certificado".into()))?;
    let trusted = handshake(&host, port, tls("", seen)?).is_ok();
    Ok(Certificate { sha256, trusted })
}

fn handshake(host: &str, port: u16, config: Arc<rustls::ClientConfig>) -> Result<()> {
    let address = format!("{host}:{port}");
    let target = (host, port)
        .to_socket_addrs()
        .map_err(|e| Error::network(&address, e))?
        .next()
        .ok_or_else(|| Error::network(&address, "o nome não resolve"))?;
    let mut stream = TcpStream::connect_timeout(&target, WAIT).map_err(|e| Error::network(&address, e))?;
    stream
        .set_read_timeout(Some(WAIT))
        .map_err(|e| Error::network(&address, e))?;
    let name = ServerName::try_from(host.to_owned()).map_err(|e| Error::Directory(e.to_string()))?;
    let mut tls = rustls::ClientConnection::new(config, name).map_err(|e| Error::Directory(e.to_string()))?;
    while tls.is_handshaking() {
        tls.complete_io(&mut stream).map_err(|e| Error::network(&address, e))?;
    }
    tls.send_close_notify();
    let _ = tls.write_tls(&mut stream);
    Ok(())
}

/// A connection to the controller, the certificate checked against the pin.
fn connect(controller: &str, pin: &str) -> Result<LdapConn> {
    let (host, port) = ldaps(controller);
    let seen = Arc::new(Mutex::new(None));
    let settings = LdapConnSettings::new()
        .set_conn_timeout(WAIT)
        .set_config(tls(pin, seen.clone())?);
    let url = if host.contains(':') {
        format!("ldaps://[{host}]:{port}")
    } else {
        format!("ldaps://{host}:{port}")
    };
    LdapConn::with_settings(settings, &url).map_err(|error| {
        let found = seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
        match found {
            Some(found) if !pin.is_empty() && !same_pin(pin, &found) => Error::Certificate {
                expected: pin.to_owned(),
                found,
            },
            _ => Error::network(&format!("{host}:{port}"), ldap_words(&error)),
        }
    })
}

/// What the controller says of itself, read without signing in.
///
/// # Errors
/// When the controller is out of reach or its certificate is not the pinned one.
pub fn root(controller: &str, pin: &str) -> Result<Root> {
    let mut ldap = connect(controller, pin)?;
    let (entries, _) = ldap
        .search(
            "",
            Scope::Base,
            "(objectClass=*)",
            vec!["defaultNamingContext", "configurationNamingContext", "dnsHostName"],
        )
        .and_then(ldap3::SearchResult::success)
        .map_err(|e| Error::Directory(ldap_words(&e)))?;
    let entry = entries
        .into_iter()
        .next()
        .map(SearchEntry::construct)
        .ok_or_else(|| Error::Directory("o controlador não respondeu a raiz do diretório".into()))?;
    let _ = ldap.unbind();
    Ok(Root {
        base: first(&entry, "defaultNamingContext"),
        configuration: first(&entry, "configurationNamingContext"),
        host: first(&entry, "dnsHostName"),
    })
}

/// The logon name in a "Who am I?" answer: `u:DOMAIN\name`, or `u:name@domain`.
fn account_of(said: &str) -> Option<String> {
    let id = said.trim().strip_prefix("u:")?;
    let name = crate::bare_user(id);
    (!name.is_empty()).then(|| name.to_owned())
}

fn first(entry: &SearchEntry, name: &str) -> String {
    entry
        .attrs
        .get(name)
        .and_then(|values| values.first())
        .cloned()
        .unwrap_or_default()
}

fn all(entry: &SearchEntry, name: &str) -> Vec<String> {
    entry.attrs.get(name).cloned().unwrap_or_default()
}

/// LDAP's reasons in the person's words, for the result codes an administrator meets.
fn result_words(result: &LdapResult) -> String {
    let said = result.text.trim();
    let why = match result.rc {
        19 => "a senha não atende à política do domínio (tamanho, complexidade ou histórico)",
        32 => "o objeto não existe no diretório",
        49 => "o usuário ou a senha não conferem",
        50 => "sua conta não tem permissão para isso no AD",
        53 => "o AD recusou a operação",
        68 => "já existe um objeto com esse nome",
        _ => "",
    };
    match (why.is_empty(), said.is_empty()) {
        (true, true) => format!("o AD respondeu o código {}", result.rc),
        (true, false) => said.to_owned(),
        (false, true) => why.to_owned(),
        (false, false) => format!("{why} ({said})"),
    }
}

fn ldap_words(error: &LdapError) -> String {
    match error {
        LdapError::LdapResult { result } => result_words(result),
        other => other.to_string(),
    }
}

fn failed(error: &LdapError) -> Error {
    match error {
        LdapError::LdapResult { result } if result.rc == 49 => Error::Refused,
        other => Error::Directory(ldap_words(other)),
    }
}

fn done(result: std::result::Result<LdapResult, LdapError>) -> Result<()> {
    result.and_then(LdapResult::success).map(|_| ()).map_err(|e| failed(&e))
}

/// A signed-in connection to the organization's directory.
pub struct Directory {
    ldap: LdapConn,
    base: String,
}

impl Directory {
    /// Opens a connection and signs in as `login`.
    ///
    /// # Errors
    /// When the controller is out of reach, its certificate is not the pinned one, or it refuses the login.
    pub fn open(config: &Config, login: &Login) -> Result<Self> {
        // An empty password is an anonymous bind, which the directory may answer as a success.
        if login.password.is_empty() {
            return Err(Error::Invalid("A conta não tem senha guardada.".into()));
        }
        let mut ldap = connect(&config.controller, &config.pin)?;
        let principal = format!("{}@{}", login.user, config.domain);
        done(ldap.simple_bind(&principal, &login.password))?;
        Ok(Self {
            ldap,
            base: config.base.clone(),
        })
    }

    /// The logon name (`sAMAccountName`) of the account signed in, as the directory knows it (RFC 4532's "Who am
    /// I?"): the name typed in the account may be an address that differs from it.
    ///
    /// # Errors
    /// When the directory does not say.
    pub fn whoami(&mut self) -> Result<String> {
        let ldap3::exop::Exop { val, .. } = self
            .ldap
            .extended(ldap3::exop::WhoAmI)
            .and_then(ldap3::result::ExopResult::success)
            .map_err(|e| failed(&e))?
            .0;
        let said = val.map_or_else(String::new, |v| String::from_utf8_lossy(&v).into_owned());
        account_of(&said).ok_or_else(|| Error::Directory("o diretório não disse quem é a conta conectada".into()))
    }

    /// Refuses `account` when it is the one signed in.
    fn not_me(&mut self, account: &str, refusal: &str) -> Result<()> {
        if self.whoami()?.eq_ignore_ascii_case(account.trim()) {
            return Err(Error::Invalid(refusal.to_owned()));
        }
        Ok(())
    }

    /// Every entry under `base` that `filter` finds, a page at a time.
    fn find(&mut self, base: &str, scope: Scope, filter: &str, fields: &[&str]) -> Result<Vec<SearchEntry>> {
        let adapters: Vec<Box<dyn Adapter<_, _>>> =
            vec![Box::new(EntriesOnly::new()), Box::new(PagedResults::new(500))];
        let mut search = self
            .ldap
            .streaming_search_with(adapters, base, scope, filter, fields.to_vec())
            .map_err(|e| failed(&e))?;
        let mut entries = Vec::new();
        while let Some(entry) = search.next().map_err(|e| failed(&e))? {
            entries.push(SearchEntry::construct(entry));
        }
        search.result().success().map_err(|e| failed(&e))?;
        Ok(entries)
    }

    /// The users whose names or addresses start with `query` (the directory's ambiguous name resolution), or every
    /// user when it is empty; by display name.
    ///
    /// # Errors
    /// When the directory refuses.
    pub fn users(&mut self, query: &str) -> Result<Vec<User>> {
        let query = query.trim();
        let filter = if query.is_empty() {
            "(&(objectCategory=person)(objectClass=user))".to_owned()
        } else {
            format!(
                "(&(objectCategory=person)(objectClass=user)(anr={}))",
                ldap_escape(query)
            )
        };
        let base = self.base.clone();
        let mut users: Vec<User> = self
            .find(&base, Scope::Subtree, &filter, USER_FIELDS)?
            .iter()
            .map(user_of)
            .collect();
        users.sort_by_key(|u| u.display_name.to_lowercase());
        Ok(users)
    }

    /// One user, read again.
    ///
    /// # Errors
    /// When the directory does not find it.
    pub fn user(&mut self, dn: &str) -> Result<User> {
        self.find(dn, Scope::Base, "(objectClass=user)", USER_FIELDS)?
            .first()
            .map(user_of)
            .ok_or_else(|| Error::Directory(format!("{dn} não existe no diretório")))
    }

    /// The user whose logon name is `account`.
    ///
    /// # Errors
    /// When the directory does not find it.
    pub fn user_named(&mut self, account: &str) -> Result<User> {
        let filter = format!(
            "(&(objectCategory=person)(objectClass=user)(sAMAccountName={}))",
            ldap_escape(account)
        );
        let base = self.base.clone();
        self.find(&base, Scope::Subtree, &filter, USER_FIELDS)?
            .first()
            .map(user_of)
            .ok_or_else(|| Error::Directory(format!("{account} não existe no diretório")))
    }

    /// Changes a user's descriptive fields: only those that differ from `current`; an emptied one is removed.
    ///
    /// # Errors
    /// When the directory refuses.
    pub fn update_user(&mut self, current: &User, change: &UserChange) -> Result<User> {
        let mods = user_mods(current, change);
        if !mods.is_empty() {
            done(self.ldap.modify(&current.dn, mods))?;
        }
        self.user(&current.dn)
    }

    /// Sets a user's password (`reset.password`, or one made here), and, as asked, makes them change it at the
    /// next logon and unlocks the account; the password set. The account signed in here is refused: its password
    /// is the one this app keeps.
    ///
    /// # Errors
    /// When the user is the one signed in, the password must change but never expires, or the directory refuses
    /// the password.
    pub fn reset_password(&mut self, dn: &str, reset: &Reset) -> Result<String> {
        let user = self.user(dn)?;
        self.not_me(
            &user.account,
            "Esta é a conta com que o PMail entra: troque a senha dela pelo Windows e depois nas configurações da conta.",
        )?;
        if reset.must_change && user.never_expires {
            return Err(Error::Invalid(
                "A senha desta conta nunca expira, então ela não pode ser obrigada a trocar no próximo logon.".into(),
            ));
        }
        let password = if reset.password.is_empty() {
            crate::password::generate(&[&user.account, &user.display_name, &user.first, &user.last])
        } else {
            reset.password.clone()
        };
        // One modify, which the directory applies whole or not at all: a password set never comes back as a failure.
        let mut mods = vec![Mod::Replace(
            b"unicodePwd".to_vec(),
            HashSet::from([unicode_password(&password)]),
        )];
        if reset.must_change {
            mods.push(replace("pwdLastSet", "0"));
        }
        if reset.unlock {
            mods.push(replace("lockoutTime", "0"));
        }
        done(self.ldap.modify(dn, mods))?;
        Ok(password)
    }

    /// Unlocks an account locked by wrong passwords.
    ///
    /// # Errors
    /// When the directory refuses.
    pub fn unlock(&mut self, dn: &str) -> Result<()> {
        done(self.ldap.modify(dn, vec![replace("lockoutTime", "0")]))
    }

    /// Enables or disables an account.
    ///
    /// # Errors
    /// When the account is the one signed in (to disable), or the directory refuses.
    pub fn set_enabled(&mut self, dn: &str, enabled: bool) -> Result<()> {
        let found = self.find(
            dn,
            Scope::Base,
            "(objectClass=user)",
            &["userAccountControl", "sAMAccountName"],
        )?;
        let entry = found
            .first()
            .ok_or_else(|| Error::Directory(format!("{dn} não existe no diretório")))?;
        let (account, control) = (first(entry, "sAMAccountName"), first(entry, "userAccountControl"));
        if !enabled {
            self.not_me(&account, "O PMail não desativa a conta com que ele mesmo entra.")?;
        }
        // The account's other flags are written back as read: one not read is not guessed.
        let control: u32 = control
            .parse()
            .map_err(|_| Error::Directory(format!("não consegui ler o estado da conta {account}")))?;
        let control = if enabled {
            control & !ACCOUNT_DISABLED
        } else {
            control | ACCOUNT_DISABLED
        };
        done(
            self.ldap
                .modify(dn, vec![replace("userAccountControl", &control.to_string())]),
        )
    }

    /// The groups whose names start with `query`, by name.
    ///
    /// # Errors
    /// When the directory refuses.
    pub fn groups(&mut self, query: &str) -> Result<Vec<DirectoryGroup>> {
        let query = query.trim();
        let filter = if query.is_empty() {
            "(objectClass=group)".to_owned()
        } else {
            format!("(&(objectClass=group)(anr={}))", ldap_escape(query))
        };
        let base = self.base.clone();
        let mut groups: Vec<DirectoryGroup> = self
            .find(&base, Scope::Subtree, &filter, &["cn", "description", "mail"])?
            .iter()
            .map(|e| DirectoryGroup {
                dn: e.dn.clone(),
                name: first(e, "cn"),
                description: first(e, "description"),
                mail: first(e, "mail"),
            })
            .collect();
        groups.sort_by_key(|g| g.name.to_lowercase());
        Ok(groups)
    }

    /// Puts a user in a group (`join`) or takes them out.
    ///
    /// # Errors
    /// When the directory refuses: already a member, or not one.
    pub fn membership(&mut self, user: &str, group: &str, join: bool) -> Result<()> {
        let members = HashSet::from([user.as_bytes().to_vec()]);
        let change = if join {
            Mod::Add(b"member".to_vec(), members)
        } else {
            Mod::Delete(b"member".to_vec(), members)
        };
        done(self.ldap.modify(group, vec![change]))
    }

    /// The organizational units, and the default Users container, by canonical name.
    ///
    /// # Errors
    /// When the directory refuses.
    pub fn units(&mut self) -> Result<Vec<Unit>> {
        let base = self.base.clone();
        let mut units: Vec<Unit> = self
            .find(&base, Scope::Subtree, "(objectClass=organizationalUnit)", &["ou"])?
            .into_iter()
            .map(|e| Unit {
                path: canonical(&e.dn),
                dn: e.dn,
            })
            .collect();
        let users = format!("CN=Users,{base}");
        units.push(Unit {
            path: canonical(&users),
            dn: users,
        });
        units.sort_by_key(|u| u.path.to_lowercase());
        Ok(units)
    }

    /// The Exchange servers the configuration partition `configuration` lists, by name, those with mailboxes first.
    ///
    /// # Errors
    /// When the directory refuses.
    pub fn exchange_servers(&mut self, configuration: &str) -> Result<Vec<String>> {
        let found = self.find(
            &format!("CN=Microsoft Exchange,CN=Services,{configuration}"),
            Scope::Subtree,
            "(objectClass=msExchExchangeServer)",
            &["networkAddress", "msExchCurrentServerRoles", "cn"],
        )?;
        let mut servers: Vec<(bool, String)> = found
            .iter()
            .filter_map(|e| {
                let name = all(e, "networkAddress")
                    .iter()
                    .find_map(|a| a.strip_prefix("ncacn_ip_tcp:").map(str::to_owned))?;
                let roles: u32 = first(e, "msExchCurrentServerRoles").parse().unwrap_or(0);
                Some((roles & 2 == 0, name.to_lowercase()))
            })
            .collect();
        servers.sort();
        Ok(servers.into_iter().map(|(_, name)| name).collect())
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = self.ldap.unbind();
    }
}

fn replace(name: &str, value: &str) -> Mod<Vec<u8>> {
    Mod::Replace(name.as_bytes().to_vec(), HashSet::from([value.as_bytes().to_vec()]))
}

/// The modifications that turn `current` into `change`.
fn user_mods(current: &User, change: &UserChange) -> Vec<Mod<Vec<u8>>> {
    let pairs = [
        ("displayName", &current.display_name, &change.display_name),
        ("givenName", &current.first, &change.first),
        ("sn", &current.last, &change.last),
        ("title", &current.title, &change.title),
        ("department", &current.department, &change.department),
        ("company", &current.company, &change.company),
        ("physicalDeliveryOfficeName", &current.office, &change.office),
        ("telephoneNumber", &current.phone, &change.phone),
        ("mobile", &current.mobile, &change.mobile),
        ("description", &current.description, &change.description),
    ];
    pairs
        .into_iter()
        .filter(|(_, was, now)| was.trim() != now.trim())
        .map(|(name, _, now)| {
            let values = if now.trim().is_empty() {
                HashSet::new()
            } else {
                HashSet::from([now.trim().as_bytes().to_vec()])
            };
            Mod::Replace(name.as_bytes().to_vec(), values)
        })
        .collect()
}

/// A password as `unicodePwd` takes it: quoted, in UTF-16 little-endian.
#[must_use]
pub fn unicode_password(password: &str) -> Vec<u8> {
    format!("\"{password}\"")
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect()
}

/// The canonical name of a distinguished name: `corp.example.com/Sales/Users` for
/// `OU=Users,OU=Sales,DC=corp,DC=example,DC=com`.
#[must_use]
pub fn canonical(dn: &str) -> String {
    let parts = split_dn(dn);
    let domain = parts
        .iter()
        .filter(|(kind, _)| kind.eq_ignore_ascii_case("DC"))
        .map(|(_, value)| value.as_str())
        .collect::<Vec<_>>()
        .join(".");
    let mut path = vec![domain];
    path.extend(
        parts
            .iter()
            .rev()
            .filter(|(kind, _)| !kind.eq_ignore_ascii_case("DC"))
            .map(|(_, value)| value.clone()),
    );
    path.join("/")
}

/// The name of an entry: the value of its first part (`Ana Souza` for `CN=Ana Souza,OU=…`).
#[must_use]
pub fn rdn_name(dn: &str) -> String {
    split_dn(dn)
        .into_iter()
        .next()
        .map_or_else(String::new, |(_, value)| value)
}

/// A distinguished name's parts, with their escapes read (`\,` is a comma in the value).
fn split_dn(dn: &str) -> Vec<(String, String)> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut escaped = false;
    for c in dn.chars() {
        if escaped {
            current.push(c);
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == ',' {
            parts.push(std::mem::take(&mut current));
        } else {
            current.push(c);
        }
    }
    if !current.is_empty() {
        parts.push(current);
    }
    parts
        .into_iter()
        .filter_map(|p| {
            let (kind, value) = p.split_once('=')?;
            Some((kind.trim().to_owned(), value.trim().to_owned()))
        })
        .collect()
}

/// A Windows file time (100 ns since 1601) as local time; none for 0 and "never".
#[must_use]
pub fn file_time(value: &str) -> Option<NaiveDateTime> {
    let ticks: i64 = value.trim().parse().ok()?;
    if ticks <= 0 || ticks == i64::MAX {
        return None;
    }
    let unix = ticks / 10_000_000 - 11_644_473_600;
    Utc.timestamp_opt(unix, 0)
        .single()
        .map(|t| t.with_timezone(&Local).naive_local())
}

/// A directory time (`20240131235959.0Z`) as local time.
#[must_use]
pub fn generalized_time(value: &str) -> Option<NaiveDateTime> {
    let digits = value.trim().get(..14)?;
    let utc = NaiveDateTime::parse_from_str(digits, "%Y%m%d%H%M%S").ok()?;
    Some(
        DateTime::<Utc>::from_naive_utc_and_offset(utc, Utc)
            .with_timezone(&Local)
            .naive_local(),
    )
}

/// A user from its entry.
fn user_of(entry: &SearchEntry) -> User {
    let control: u32 = first(entry, "userAccountControl").parse().unwrap_or(0);
    let computed: u32 = first(entry, "msDS-User-Account-Control-Computed").parse().unwrap_or(0);
    let lockout: i64 = first(entry, "lockoutTime").parse().unwrap_or(0);
    let name = first(entry, "cn");
    let display_name = first(entry, "displayName");
    User {
        dn: entry.dn.clone(),
        display_name: if display_name.is_empty() {
            name.clone()
        } else {
            display_name
        },
        name,
        first: first(entry, "givenName"),
        last: first(entry, "sn"),
        account: first(entry, "sAMAccountName"),
        user_principal: first(entry, "userPrincipalName"),
        mail: first(entry, "mail"),
        title: first(entry, "title"),
        department: first(entry, "department"),
        company: first(entry, "company"),
        office: first(entry, "physicalDeliveryOfficeName"),
        phone: first(entry, "telephoneNumber"),
        mobile: first(entry, "mobile"),
        description: first(entry, "description"),
        enabled: control & ACCOUNT_DISABLED == 0,
        locked: computed & LOCKED_OUT != 0 || (computed == 0 && lockout > 0),
        never_expires: control & PASSWORD_NEVER_EXPIRES != 0,
        must_change: first(entry, "pwdLastSet") == "0",
        last_logon: file_time(&first(entry, "lastLogonTimestamp")),
        password_set: file_time(&first(entry, "pwdLastSet")),
        created: generalized_time(&first(entry, "whenCreated")),
        groups: all(entry, "memberOf"),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    #[test]
    fn who_am_i_answers_the_logon_name() {
        assert_eq!(
            [
                account_of("u:CORP\\ana.souza"),
                account_of("u:asouza@corp.example.com"),
                account_of("dn:CN=Ana,DC=corp"),
                account_of(""),
            ],
            [Some("ana.souza".to_owned()), Some("asouza".to_owned()), None, None]
        );
    }

    fn entry(attrs: &[(&str, &str)]) -> SearchEntry {
        let mut map: HashMap<String, Vec<String>> = HashMap::new();
        for (name, value) in attrs {
            map.entry((*name).to_owned()).or_default().push((*value).to_owned());
        }
        SearchEntry {
            dn: "CN=Ana Souza,OU=Vendas,DC=corp,DC=example,DC=com".into(),
            attrs: map,
            bin_attrs: HashMap::new(),
        }
    }

    #[test]
    fn a_naming_context_is_the_domain_s_name() {
        assert_eq!(domain_of("DC=corp,DC=example,DC=com"), "corp.example.com");
    }

    #[test]
    fn a_distinguished_name_reads_as_its_canonical_name() {
        assert_eq!(
            canonical("OU=Users,OU=Sales\\, East,DC=corp,DC=example,DC=com"),
            "corp.example.com/Sales, East/Users"
        );
    }

    #[test]
    fn an_entry_is_named_by_its_first_part() {
        assert_eq!(rdn_name("CN=Souza\\, Ana,OU=Vendas,DC=corp"), "Souza, Ana");
    }

    #[test]
    fn a_password_goes_quoted_in_utf16() {
        assert_eq!(unicode_password("ab"), [b'"', 0, b'a', 0, b'b', 0, b'"', 0]);
    }

    #[test]
    fn a_user_reads_its_state_from_the_account_control() {
        let user = user_of(&entry(&[
            ("cn", "Ana Souza"),
            ("userAccountControl", "66050"),
            ("msDS-User-Account-Control-Computed", "16"),
            ("pwdLastSet", "0"),
        ]));
        assert_eq!(
            (
                user.enabled,
                user.locked,
                user.never_expires,
                user.must_change,
                user.display_name.as_str()
            ),
            (false, true, true, true, "Ana Souza")
        );
    }

    #[test]
    fn a_never_set_time_is_none() {
        assert_eq!([file_time("0"), file_time("9223372036854775807")], [None, None]);
    }

    #[test]
    fn an_edit_changes_only_what_differs_and_removes_what_was_emptied() {
        let current = User {
            title: "Analista".into(),
            phone: "123".into(),
            ..User::default()
        };
        let change = UserChange {
            title: "Analista".into(),
            phone: String::new(),
            department: "Vendas".into(),
            ..UserChange::default()
        };
        let mods = user_mods(&current, &change);
        let names: Vec<String> = mods
            .iter()
            .map(|m| match m {
                Mod::Replace(name, values) => format!("{}:{}", String::from_utf8_lossy(name), values.len()),
                _ => String::new(),
            })
            .collect();
        assert_eq!(names, ["department:1", "telephoneNumber:0"]);
    }

    #[test]
    fn the_same_pin_reads_with_or_without_colons() {
        assert!(same_pin("AB:CD", "abcd"));
        assert!(!same_pin("", ""));
    }
}
