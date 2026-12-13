//! `config-v1.1.xml`, the file both the ISP database and a provider's own autoconfig serve, read as Thunderbird's
//! `readFromXML` does.

use crate::domain::Address;
use crate::{Endpoint, Found, Security, Source};

/// A server's protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Protocol {
    Imap,
    Pop3,
    Smtp,
}

/// One `incomingServer` or `outgoingServer`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Server {
    pub protocol: Protocol,
    pub endpoint: Endpoint,
}

/// A provider's servers, IMAP before POP3 and otherwise in the file's order.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Config {
    pub incoming: Vec<Server>,
    pub outgoing: Vec<Server>,
}

/// What a configuration offers the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Offer {
    Found(Found),
    /// Only POP3 incoming, on this host.
    PopOnly(String),
    /// No incoming or no outgoing server.
    Incomplete,
}

/// Reads a `clientConfig` document for an address.
pub(crate) fn parse(xml: &str, address: &Address) -> Result<Config, String> {
    let document = roxmltree::Document::parse(xml).map_err(|e| e.to_string())?;
    let root = document.root_element();
    if root.tag_name().name() != "clientConfig" {
        return Err(format!("<{}> em vez de <clientConfig>", root.tag_name().name()));
    }
    let provider = child(root, "emailProvider").ok_or("sem <emailProvider>")?;
    let mut config = Config::default();
    for node in provider.children().filter(roxmltree::Node::is_element) {
        let outgoing = match node.tag_name().name() {
            "incomingServer" => false,
            "outgoingServer" => true,
            _ => continue,
        };
        let Some(server) = server(node, address) else { continue };
        match (outgoing, server.protocol) {
            (false, Protocol::Imap | Protocol::Pop3) => config.incoming.push(server),
            (true, Protocol::Smtp) => config.outgoing.push(server),
            _ => {}
        }
    }
    // Stable: the file's order within each protocol.
    config.incoming.sort_by_key(|server| server.protocol != Protocol::Imap);
    Ok(config)
}

/// One server element; `None` for a protocol, host, port or socket type this crate does not take.
fn server(node: roxmltree::Node, address: &Address) -> Option<Server> {
    let protocol = match node.attribute("type")? {
        "imap" => Protocol::Imap,
        "pop3" => Protocol::Pop3,
        "smtp" => Protocol::Smtp,
        _ => return None,
    };
    let host = substitute(text(node, "hostname")?, address);
    let port = text(node, "port")?.parse().ok().filter(|port| *port > 0)?;
    let security = match text(node, "socketType")? {
        "SSL" => Security::Tls,
        "STARTTLS" => Security::StartTls,
        "plain" => Security::Plain,
        _ => return None,
    };
    let username = text(node, "username").map_or_else(String::new, |name| substitute(name, address));
    let methods: Vec<&str> = node
        .children()
        .filter(|n| n.has_tag_name("authentication"))
        .filter_map(|n| n.text())
        .map(str::trim)
        .collect();
    let password = methods
        .iter()
        .any(|m| matches!(*m, "password-cleartext" | "plain" | "password-encrypted" | "secure"));
    let oauth = methods.contains(&"OAuth2") && !password;
    Some(Server {
        protocol,
        endpoint: Endpoint {
            host,
            port,
            security,
            username,
            oauth,
        },
    })
}

fn child<'a, 'input>(node: roxmltree::Node<'a, 'input>, name: &str) -> Option<roxmltree::Node<'a, 'input>> {
    node.children().find(|n| n.has_tag_name(name))
}

fn text<'a>(node: roxmltree::Node<'a, '_>, name: &str) -> Option<&'a str> {
    child(node, name)?.text().map(str::trim).filter(|t| !t.is_empty())
}

impl Config {
    /// The first IMAP server with the first SMTP server; the SMTP server borrows the IMAP user name when it
    /// names none.
    pub fn offer(&self, source: Source) -> Offer {
        let imap = self.incoming.iter().find(|s| s.protocol == Protocol::Imap);
        let smtp = self.outgoing.first();
        match (imap, smtp) {
            (Some(imap), Some(smtp)) => {
                let mut outgoing = smtp.endpoint.clone();
                if outgoing.username.is_empty() {
                    outgoing.username.clone_from(&imap.endpoint.username);
                }
                Offer::Found(Found::Imap {
                    incoming: imap.endpoint.clone(),
                    outgoing,
                    source,
                })
            }
            (None, _) => match self.incoming.first() {
                Some(pop) => Offer::PopOnly(pop.endpoint.host.clone()),
                None => Offer::Incomplete,
            },
            (Some(_), None) => Offer::Incomplete,
        }
    }
}

/// Fills Thunderbird's placeholders in a user or host name.
pub(crate) fn substitute(text: &str, address: &Address) -> String {
    text.replace("%EMAILADDRESS%", &address.email())
        .replace("%EMAILLOCALPART%", &address.local)
        .replace("%EMAILDOMAIN%", &address.domain)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn address(email: &str) -> Address {
        crate::domain::split(email).unwrap()
    }

    #[test]
    fn reads_outlook_from_the_isp_database_as_oauth_imap() {
        let config = parse(
            include_str!("testdata/ispdb-outlook.com.xml"),
            &address("someone@outlook.com"),
        )
        .unwrap();
        assert_eq!(config.incoming.len(), 2);
        assert_eq!(config.incoming[1].protocol, Protocol::Pop3);
        let Offer::Found(Found::Imap {
            incoming,
            outgoing,
            source,
        }) = config.offer(Source::Ispdb)
        else {
            panic!("no IMAP offer");
        };
        assert_eq!(source, Source::Ispdb);
        assert_eq!(
            incoming,
            Endpoint {
                host: "outlook.office365.com".into(),
                port: 993,
                security: Security::Tls,
                username: "someone@outlook.com".into(),
                oauth: true,
            }
        );
        assert_eq!(outgoing.host, "smtp-mail.outlook.com");
        assert_eq!(outgoing.port, 587);
        assert_eq!(outgoing.security, Security::StartTls);
        assert!(outgoing.oauth);
    }

    #[test]
    fn a_password_method_beside_oauth_keeps_the_password() {
        let config = parse(
            include_str!("testdata/ispdb-yahoo.com.br.xml"),
            &address("someone@yahoo.com.br"),
        )
        .unwrap();
        let Offer::Found(Found::Imap { incoming, outgoing, .. }) = config.offer(Source::Ispdb) else {
            panic!("no IMAP offer");
        };
        assert_eq!(incoming.host, "imap.mail.yahoo.com");
        assert!(!incoming.oauth);
        assert_eq!(
            (outgoing.host.as_str(), outgoing.port, outgoing.security),
            ("smtp.mail.yahoo.com", 465, Security::Tls)
        );
    }

    const POP_FIRST: &str = r#"<?xml version="1.0"?>
<clientConfig version="1.1">
  <emailProvider id="example.com.br">
    <incomingServer type="pop3">
      <hostname>pop.%EMAILDOMAIN%</hostname>
      <port>995</port>
      <socketType>SSL</socketType>
      <username>%EMAILLOCALPART%</username>
      <authentication>password-cleartext</authentication>
    </incomingServer>
    <incomingServer type="imap">
      <hostname>imap.example.com.br</hostname>
      <port>143</port>
      <socketType>STARTTLS</socketType>
      <username>%EMAILLOCALPART%@%EMAILDOMAIN%</username>
      <authentication>password-encrypted</authentication>
    </incomingServer>
    <incomingServer type="exchange"><hostname>x</hostname><port>443</port><socketType>SSL</socketType></incomingServer>
    <outgoingServer type="smtp">
      <hostname>smtp.example.com.br</hostname>
      <port>25</port>
      <socketType>plain</socketType>
      <authentication>password-cleartext</authentication>
    </outgoingServer>
  </emailProvider>
</clientConfig>"#;

    #[test]
    fn ranks_imap_first_fills_placeholders_and_borrows_the_incoming_user() {
        let config = parse(POP_FIRST, &address("Ana@Example.com.br")).unwrap();
        assert_eq!(
            config.incoming.iter().map(|s| s.protocol).collect::<Vec<_>>(),
            [Protocol::Imap, Protocol::Pop3]
        );
        assert_eq!(config.incoming[1].endpoint.host, "pop.example.com.br");
        let Offer::Found(Found::Imap {
            incoming,
            outgoing,
            source,
        }) = config.offer(Source::Isp)
        else {
            panic!("no IMAP offer");
        };
        assert_eq!(source, Source::Isp);
        assert_eq!(incoming.username, "Ana@example.com.br");
        assert_eq!(incoming.security, Security::StartTls);
        assert_eq!(outgoing.security, Security::Plain);
        assert_eq!(outgoing.username, "Ana@example.com.br");
    }

    #[test]
    fn a_provider_with_only_pop3_is_reported_as_such() {
        let only_pop = POP_FIRST.replace(r#"type="imap""#, r#"type="pop3""#);
        let config = parse(&only_pop, &address("ana@example.com.br")).unwrap();
        assert_eq!(config.offer(Source::Isp), Offer::PopOnly("pop.example.com.br".into()));
    }

    #[test]
    fn no_outgoing_server_is_incomplete() {
        let config = parse(
            r#"<clientConfig><emailProvider><incomingServer type="imap"><hostname>imap.a.com</hostname>
               <port>993</port><socketType>SSL</socketType></incomingServer></emailProvider></clientConfig>"#,
            &address("a@a.com"),
        )
        .unwrap();
        assert_eq!(config.offer(Source::Isp), Offer::Incomplete);
    }

    #[test]
    fn refuses_what_is_not_a_client_config() {
        assert!(parse("<html><body>Just a moment...</body></html>", &address("a@a.com")).is_err());
        assert!(parse("not xml", &address("a@a.com")).is_err());
    }

    #[test]
    fn skips_a_server_with_a_bad_port_or_socket_type() {
        let bad = POP_FIRST
            .replace("<port>143</port>", "<port>http</port>")
            .replace("SSL", "TLS1");
        let config = parse(&bad, &address("a@example.com.br")).unwrap();
        assert_eq!(config.incoming, []);
        assert_eq!(config.outgoing.len(), 1);
    }

    #[test]
    fn substitutes_every_placeholder() {
        assert_eq!(
            substitute("%EMAILLOCALPART%|%EMAILDOMAIN%|%EMAILADDRESS%", &address("x@y.com")),
            "x|y.com|x@y.com"
        );
    }
}
