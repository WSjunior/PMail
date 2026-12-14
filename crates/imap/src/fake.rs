//! A scripted IMAP server over an in-memory stream, for the tests: it checks every line the client writes against
//! the script and answers with the script's lines, the tagged one carrying the tag the client used.

use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use crate::net::{Link, Wire};

/// One exchange: what the client must write (without its tag) and the server's answer. In the answer, a line
/// starting with `T ` is the tagged one: `T` becomes the tag of the client's last tagged command.
pub(crate) type Step = (String, String);

/// A step from string slices; the answer's lines are joined with CRLF.
pub(crate) fn step(command: &str, lines: &[&str]) -> Step {
    (command.to_owned(), lines.join("\r\n"))
}

/// The server hangs up on whatever the client writes next.
pub(crate) fn hangup() -> Step {
    (HANGUP.to_owned(), String::new())
}

const HANGUP: &str = "\u{0}hangup";

/// A literal as IMAP writes one inside a line: its length in braces, CRLF, then the bytes.
pub(crate) fn literal(text: &str) -> String {
    format!("{{{}}}\r\n{text}", text.len())
}

#[derive(Default)]
struct Script {
    steps: VecDeque<Step>,
    outbox: VecDeque<u8>,
    inbox: Vec<u8>,
    /// The bytes of a literal still to come, and the command line it continues.
    literal: Option<usize>,
    tag: String,
    timeout: bool,
    closed: bool,
    errors: Vec<String>,
}

impl Script {
    fn answer(&mut self, line: &str) {
        let (tag, command) = match line.split_once(' ') {
            Some((tag, rest))
                if tag.len() > 1 && tag.starts_with('a') && tag[1..].bytes().all(|b| b.is_ascii_digit()) =>
            {
                (Some(tag), rest)
            }
            _ => (None, line),
        };
        if let Some(tag) = tag {
            self.tag = tag.to_owned();
        }
        if self.closed {
            return;
        }
        let reply = match self.steps.pop_front() {
            Some((expected, _)) if expected == HANGUP => {
                self.closed = true;
                return;
            }
            Some((expected, reply)) if expected == command => reply,
            Some((expected, _)) => {
                self.errors.push(format!("expected {expected:?}, got {command:?}"));
                "T BAD unexpected".to_owned()
            }
            None => {
                self.errors.push(format!("unscripted {command:?}"));
                "T BAD unexpected".to_owned()
            }
        };
        if reply.is_empty() {
            return;
        }
        let tagged: Vec<String> = reply
            .split("\r\n")
            .map(|l| match l.strip_prefix("T ") {
                Some(rest) => format!("{} {rest}", self.tag),
                None => l.to_owned(),
            })
            .collect();
        self.outbox.extend(tagged.join("\r\n").bytes());
        self.outbox.extend(b"\r\n");
    }

    fn take_lines(&mut self) {
        loop {
            if let Some(n) = self.literal {
                if self.inbox.len() < n {
                    return;
                }
                let Some(end) = find_crlf(&self.inbox[n..]) else {
                    return;
                };
                let line: Vec<u8> = self.inbox.drain(..n + end + 2).collect();
                self.literal = None;
                let text = String::from_utf8_lossy(&line[..line.len() - 2]).into_owned();
                self.answer(&text);
                continue;
            }
            let Some(end) = find_crlf(&self.inbox) else {
                return;
            };
            let line: Vec<u8> = self.inbox.drain(..end + 2).collect();
            let text = String::from_utf8_lossy(&line[..end]).into_owned();
            self.literal = text
                .strip_suffix('}')
                .and_then(|t| t.rsplit_once('{'))
                .and_then(|(_, n)| n.parse().ok());
            self.answer(&text);
        }
    }
}

fn find_crlf(bytes: &[u8]) -> Option<usize> {
    bytes.windows(2).position(|w| w == b"\r\n")
}

/// The server's side of a connection.
pub(crate) struct Fake(Arc<Mutex<Script>>);

/// The test's hold on a fake, to check the script ran out.
#[derive(Clone)]
pub(crate) struct Probe(Arc<Mutex<Script>>);

impl Fake {
    /// A server that greets and then follows `steps`.
    pub(crate) fn start(steps: Vec<Step>) -> (Wire, Probe) {
        let script = Script {
            steps: steps.into(),
            outbox: b"* OK IMAP4rev1 ready\r\n".iter().copied().collect(),
            ..Script::default()
        };
        let shared = Arc::new(Mutex::new(script));
        (Wire::new(Box::new(Self(shared.clone()))), Probe(shared))
    }
}

impl Probe {
    /// Panics unless every step ran as scripted.
    pub(crate) fn finished(&self) {
        let script = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        assert!(script.errors.is_empty(), "{:#?}", script.errors);
        let left: Vec<&String> = script.steps.iter().map(|s| &s.0).collect();
        assert!(left.is_empty(), "steps left: {left:#?}");
    }
}

impl Read for Fake {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut script = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if script.outbox.is_empty() {
            // Nothing scripted to say: a read with a timeout times out, else the server hung up.
            return if script.timeout && !script.closed {
                Err(io::ErrorKind::TimedOut.into())
            } else {
                Ok(0)
            };
        }
        let n = buf.len().min(script.outbox.len());
        for (slot, byte) in buf.iter_mut().zip(script.outbox.drain(..n)) {
            *slot = byte;
        }
        Ok(n)
    }
}

impl Write for Fake {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut script = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        script.inbox.extend_from_slice(buf);
        script.take_lines();
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Link for Fake {
    fn set_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).timeout = timeout.is_some();
        Ok(())
    }
}
