//! The guess's probe of a mail server, as Thunderbird's `GuessConfig` does it: connect, read the greeting (IMAP
//! `* OK`, SMTP `220`) and, for a server to be upgraded with `STARTTLS`, check that it offers it. It never signs in.

use std::io::{Read, Write};

use crate::net::Service;

/// The longest line a greeting may have.
const LINE_LIMIT: usize = 8 << 10;

/// Reads the greeting on a connected stream and, when `starttls`, asks for the server's capabilities.
pub(crate) fn greet<S: Read + Write>(stream: &mut S, service: Service, starttls: bool) -> Result<(), String> {
    match service {
        Service::Imap => imap(stream, starttls),
        Service::Smtp => smtp(stream, starttls),
    }
}

fn imap<S: Read + Write>(stream: &mut S, starttls: bool) -> Result<(), String> {
    let capabilities = imap_greeting(&read_line(stream)?)?;
    if !starttls {
        return Ok(());
    }
    let offered = if let Some(capabilities) = capabilities {
        capabilities.iter().any(|c| c == "STARTTLS")
    } else {
        send(stream, "a1 CAPABILITY\r\n")?;
        let mut offered = false;
        loop {
            let line = read_line(stream)?;
            if line.starts_with("a1 ") {
                break;
            }
            offered |= imap_capabilities(&line).is_some_and(|c| c.iter().any(|c| c == "STARTTLS"));
        }
        offered
    };
    // Courtesy only: the answer does not matter.
    let _ = send(stream, "a2 LOGOUT\r\n");
    if offered {
        Ok(())
    } else {
        Err("o servidor IMAP não oferece STARTTLS".into())
    }
}

fn smtp<S: Read + Write>(stream: &mut S, starttls: bool) -> Result<(), String> {
    let (code, _) = smtp_reply(stream)?;
    if code != 220 {
        return Err(format!("o servidor SMTP respondeu {code}"));
    }
    if !starttls {
        return Ok(());
    }
    send(stream, "EHLO pmail\r\n")?;
    let (code, lines) = smtp_reply(stream)?;
    let _ = send(stream, "QUIT\r\n");
    let offered = code == 250 && lines.iter().any(|line| line.eq_ignore_ascii_case("STARTTLS"));
    if offered {
        Ok(())
    } else {
        Err("o servidor SMTP não oferece STARTTLS".into())
    }
}

/// A whole SMTP reply: its code and the text of each line.
fn smtp_reply<S: Read>(stream: &mut S) -> Result<(u16, Vec<String>), String> {
    let mut lines = Vec::new();
    loop {
        let line = read_line(stream)?;
        let (code, last, text) = smtp_line(&line).ok_or_else(|| format!("resposta SMTP inválida: {line}"))?;
        lines.push(text.to_owned());
        if last {
            return Ok((code, lines));
        }
    }
}

fn send<S: Write>(stream: &mut S, command: &str) -> Result<(), String> {
    stream
        .write_all(command.as_bytes())
        .and_then(|()| stream.flush())
        .map_err(|e| e.to_string())
}

/// One line without its `CRLF`, a byte at a time so nothing after it is taken from the stream.
fn read_line<S: Read>(stream: &mut S) -> Result<String, String> {
    let mut line = Vec::new();
    let mut byte = [0];
    loop {
        match stream.read(&mut byte) {
            Ok(0) => return Err("o servidor fechou a conexão".into()),
            Ok(_) if byte[0] == b'\n' => break,
            Ok(_) => line.push(byte[0]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e.to_string()),
        }
        if line.len() > LINE_LIMIT {
            return Err("linha longa demais".into());
        }
    }
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    Ok(String::from_utf8_lossy(&line).into_owned())
}

/// The capabilities an IMAP greeting carries (`* OK [CAPABILITY …]`), or an error when it is not a welcome.
pub(crate) fn imap_greeting(line: &str) -> Result<Option<Vec<String>>, String> {
    let rest = line
        .strip_prefix("* OK")
        .or_else(|| line.strip_prefix("* PREAUTH"))
        .ok_or_else(|| format!("saudação IMAP inválida: {line}"))?;
    let capabilities = rest
        .trim_start()
        .strip_prefix("[CAPABILITY ")
        .and_then(|rest| rest.split_once(']'))
        .map(|(list, _)| words(list));
    Ok(capabilities)
}

/// The capabilities of a `* CAPABILITY` line.
pub(crate) fn imap_capabilities(line: &str) -> Option<Vec<String>> {
    line.strip_prefix("* CAPABILITY ").map(words)
}

fn words(list: &str) -> Vec<String> {
    list.split_whitespace().map(str::to_ascii_uppercase).collect()
}

/// An SMTP reply line: its code, whether it is the reply's last, and its text.
pub(crate) fn smtp_line(line: &str) -> Option<(u16, bool, &str)> {
    let code = line.get(..3)?;
    if !code.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let code = code.parse().ok()?;
    match line.as_bytes().get(3) {
        None => Some((code, true, "")),
        Some(b' ') => Some((code, true, &line[4..])),
        Some(b'-') => Some((code, false, &line[4..])),
        Some(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    /// A server that answers with a script and records what it was sent.
    struct Script {
        input: Cursor<Vec<u8>>,
        sent: Vec<u8>,
    }

    impl Script {
        fn new(lines: &str) -> Self {
            Self {
                input: Cursor::new(lines.as_bytes().to_vec()),
                sent: Vec::new(),
            }
        }

        fn sent(&self) -> String {
            String::from_utf8_lossy(&self.sent).into_owned()
        }
    }

    impl Read for Script {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.input.read(buf)
        }
    }

    impl Write for Script {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.sent.write(buf)
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn parses_imap_greetings() {
        assert_eq!(imap_greeting("* OK Dovecot ready."), Ok(None));
        assert_eq!(
            imap_greeting("* OK [CAPABILITY IMAP4rev1 SASL-IR STARTTLS AUTH=PLAIN] ready"),
            Ok(Some(vec![
                "IMAP4REV1".into(),
                "SASL-IR".into(),
                "STARTTLS".into(),
                "AUTH=PLAIN".into()
            ]))
        );
        assert_eq!(imap_greeting("* PREAUTH welcome"), Ok(None));
        assert!(imap_greeting("* BYE too many connections").is_err());
        assert!(imap_greeting("220 smtp.example.com ESMTP").is_err());
        assert_eq!(
            imap_capabilities("* CAPABILITY IMAP4rev1 starttls"),
            Some(vec!["IMAP4REV1".into(), "STARTTLS".into()])
        );
        assert_eq!(imap_capabilities("* OK done"), None);
    }

    #[test]
    fn parses_smtp_lines() {
        assert_eq!(
            smtp_line("220 mx.example.com ESMTP"),
            Some((220, true, "mx.example.com ESMTP"))
        );
        assert_eq!(smtp_line("250-STARTTLS"), Some((250, false, "STARTTLS")));
        assert_eq!(smtp_line("250 OK"), Some((250, true, "OK")));
        assert_eq!(smtp_line("250"), Some((250, true, "")));
        assert_eq!(smtp_line("* OK imap"), None);
    }

    #[test]
    fn an_imap_tls_server_needs_only_its_greeting() {
        let mut server = Script::new("* OK ready\r\n");
        assert_eq!(greet(&mut server, Service::Imap, false), Ok(()));
    }

    #[test]
    fn imap_starttls_is_read_from_the_greeting_or_asked_for() {
        let mut in_greeting = Script::new("* OK [CAPABILITY IMAP4rev1 STARTTLS] ready\r\n* BYE\r\na2 OK\r\n");
        assert_eq!(greet(&mut in_greeting, Service::Imap, true), Ok(()));
        assert!(!in_greeting.sent().contains("CAPABILITY"));

        let mut asked = Script::new("* OK ready\r\n* CAPABILITY IMAP4rev1 STARTTLS\r\na1 OK done\r\n");
        assert_eq!(greet(&mut asked, Service::Imap, true), Ok(()));
        assert!(asked.sent().starts_with("a1 CAPABILITY\r\n"));

        let mut without = Script::new("* OK ready\r\n* CAPABILITY IMAP4rev1 LOGINDISABLED\r\na1 OK done\r\n");
        assert!(greet(&mut without, Service::Imap, true).is_err());
    }

    #[test]
    fn an_smtp_server_greets_with_220_over_several_lines() {
        let mut server = Script::new("220-mx.example.com\r\n220 ESMTP ready\r\n");
        assert_eq!(greet(&mut server, Service::Smtp, false), Ok(()));
        let mut busy = Script::new("554 no service\r\n");
        assert!(greet(&mut busy, Service::Smtp, false).is_err());
        let mut imap = Script::new("* OK ready\r\n");
        assert!(greet(&mut imap, Service::Smtp, false).is_err());
    }

    #[test]
    fn smtp_starttls_is_read_from_ehlo() {
        let mut server =
            Script::new("220 mx ESMTP\r\n250-mx.example.com\r\n250-PIPELINING\r\n250-STARTTLS\r\n250 8BITMIME\r\n");
        assert_eq!(greet(&mut server, Service::Smtp, true), Ok(()));
        assert!(server.sent().starts_with("EHLO "));
        let mut without = Script::new("220 mx ESMTP\r\n250-mx.example.com\r\n250 AUTH PLAIN\r\n");
        assert!(greet(&mut without, Service::Smtp, true).is_err());
    }

    #[test]
    fn a_closed_connection_is_an_error() {
        let mut silent = Script::new("");
        assert!(greet(&mut silent, Service::Imap, false).is_err());
        let mut cut = Script::new("220-mx.example.com\r\n");
        assert!(greet(&mut cut, Service::Smtp, false).is_err());
    }
}
