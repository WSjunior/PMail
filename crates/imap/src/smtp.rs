//! Sending over SMTP, with a password or XOAUTH2, as Thunderbird sends: the raw message [`crate::compose`] wrote,
//! to the envelope's recipients.

use lettre::address::Envelope;
use lettre::transport::smtp::authentication::{Credentials, Mechanism};
use lettre::{Address, SmtpTransport, Transport};

use crate::{Auth, Error, Security, Server};

/// An account's SMTP server.
pub struct Smtp {
    server: Server,
    auth: Auth,
}

impl Smtp {
    #[must_use]
    pub fn new(server: Server, auth: Auth) -> Self {
        Self { server, auth }
    }

    fn transport(&self) -> Result<SmtpTransport, Error> {
        let Server { host, port, security } = &self.server;
        let builder = match security {
            Security::Tls => SmtpTransport::relay(host),
            Security::StartTls => SmtpTransport::starttls_relay(host),
            Security::Plain => Ok(SmtpTransport::builder_dangerous(host)),
        }
        .map_err(|e| Error::Smtp(e.to_string()))?
        .port(*port);
        let builder = match &self.auth {
            Auth::Password { user, password } => builder.credentials(Credentials::new(user.clone(), password.clone())),
            Auth::OAuth2 { user, token } => builder
                .credentials(Credentials::new(user.clone(), token().map_err(Error::Token)?))
                .authentication(vec![Mechanism::Xoauth2]),
        };
        Ok(builder.build())
    }

    /// Connects and signs in, the way the account settings test a server.
    ///
    /// # Errors
    /// [`Error::Auth`] when the server refuses the sign-in, else why it could not be reached.
    pub fn check(&self) -> Result<(), Error> {
        self.transport()?.test_connection().map(|_| ()).map_err(|e| failed(&e))
    }

    /// Sends `raw` from `from` to `to` (every recipient, the Cc and Bcc ones too).
    ///
    /// # Errors
    /// [`Error::Smtp`] when an address does not parse or the server refuses, [`Error::Auth`] when it refuses the
    /// sign-in.
    pub fn send(&self, raw: &[u8], from: &str, to: &[String]) -> Result<(), Error> {
        let envelope = envelope(from, to)?;
        self.transport()?
            .send_raw(&envelope, raw)
            .map(|_| ())
            .map_err(|e| failed(&e))
    }
}

/// The envelope a message travels in.
fn envelope(from: &str, to: &[String]) -> Result<Envelope, Error> {
    let parse = |a: &str| {
        a.trim()
            .parse::<Address>()
            .map_err(|_| Error::Smtp(format!("endereço inválido: {a}")))
    };
    let to = to.iter().map(|a| parse(a)).collect::<Result<Vec<_>, _>>()?;
    Envelope::new(Some(parse(from)?), to).map_err(|e| Error::Smtp(e.to_string()))
}

fn failed(error: &lettre::transport::smtp::Error) -> Error {
    if error.status().is_some_and(|code| code.to_string() == "535") {
        Error::Auth(error.to_string())
    } else {
        Error::Smtp(error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_envelope_carries_every_recipient() {
        let envelope = envelope("ana@x.com", &["bia@x.com".into(), " caio@y.com".into()]).unwrap();

        assert_eq!(envelope.from().map(ToString::to_string).as_deref(), Some("ana@x.com"));
        assert_eq!(envelope.to().len(), 2);
    }

    #[test]
    fn a_message_with_no_recipient_or_a_bad_address_is_refused() {
        assert!(matches!(envelope("ana@x.com", &[]), Err(Error::Smtp(_))));
        assert!(matches!(envelope("ana@x.com", &["bia".into()]), Err(Error::Smtp(_))));
    }
}
