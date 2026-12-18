//! Finds an organization from its domain controller's address, as an administrator would by hand: the
//! controller's certificate first (to be trusted before a password goes to it), then the domain from the
//! directory's root, the Exchange servers from its configuration partition, and an address this machine reaches
//! the first one by: the address the controller's DNS gives for it, or its name.

use crate::directory::{self, Certificate, Directory};
use crate::{Config, Error, Login, Result, dns};

/// Reads the controller's certificate, to be shown before it is trusted.
///
/// # Errors
/// When the controller is out of reach or speaks no TLS on 636.
pub fn certificate(controller: &str) -> Result<Certificate> {
    directory::certificate(controller)
}

/// The organization behind the controller at `controller`, whose certificate is `pin` (empty when a known
/// authority vouches for it), as `login` sees it.
///
/// # Errors
/// When the controller is out of reach, refuses the login, or knows no Exchange server.
pub fn detect(controller: &str, pin: &str, login: &Login) -> Result<Config> {
    let controller = controller.trim();
    let root = directory::root(controller, pin)?;
    let mut config = Config {
        controller: controller.to_owned(),
        controller_name: root.host.to_lowercase(),
        domain: root.domain(),
        base: root.base.clone(),
        exchange: String::new(),
        endpoint: String::new(),
        pin: pin.trim().to_owned(),
    };
    let servers = Directory::open(&config, login)?.exchange_servers(&root.configuration)?;
    let exchange = servers
        .into_iter()
        .next()
        .ok_or_else(|| Error::Invalid("O diretório não lista nenhum servidor do Exchange.".into()))?;
    config.endpoint = format!(
        "http://{}/PowerShell/",
        reachable(&exchange, controller, &config.controller_name)?
    );
    config.exchange = exchange;
    Ok(config)
}

/// How this machine reaches `server`: the address the controller's DNS gives (it answers at once, while a resolver
/// without the domain's names takes seconds to give up), else its name when it resolves here, else the controller
/// itself when they are the same machine.
fn reachable(server: &str, controller: &str, controller_name: &str) -> Result<String> {
    if let Some(address) = dns::lookup(server, controller) {
        return Ok(address.to_string());
    }
    if dns::resolves(server) {
        return Ok(server.to_owned());
    }
    if server.eq_ignore_ascii_case(controller_name) {
        return Ok(controller.to_owned());
    }
    Err(Error::Invalid(format!(
        "Não achei o endereço de {server} a partir desta máquina: preencha o endereço do PowerShell."
    )))
}
