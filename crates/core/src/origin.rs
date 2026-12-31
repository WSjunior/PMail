//! Who a message is from and to as its server says it, and what the server found when it checked the sender: anyone
//! can write any address in `From`.
//!
//! A message brings the headers its sender wrote, results of checks included, so a result counts only where the
//! sender could not have written it: which header that is depends on the server ([`Checker`]).

use serde::{Deserialize, Serialize};

/// A message's sender and recipients, asked of the server.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Origin {
    /// The sender's address; empty when the server gives none.
    pub from: String,
    /// Comma-separated addresses.
    pub to: String,
    pub cc: String,
    pub authentication: Authentication,
}

/// What the receiving server found about the sender. A check it does not report is none; one that passed for a domain
/// that is not the sender's is [`UNALIGNED`], as it says nothing of the address shown.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Authentication {
    pub spf: Option<String>,
    pub dkim: Option<String>,
    pub dmarc: Option<String>,
    /// Exchange took the message from a sender signed in to the organization.
    pub internal: bool,
}

/// A check that passed, but for another domain than the sender's.
pub const UNALIGNED: &str = "unaligned";

/// Whose results count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Checker {
    /// Gmail writes its `Authentication-Results` above anything the sender wrote, on every message.
    Gmail,
    /// Exchange Server reports only Sender ID, its SPF check, in `X-MS-Exchange-Organization-` headers, which it
    /// takes off the mail that comes from outside.
    Exchange,
    /// Any other server may write none, and leave there one the sender wrote: only what stands above the first
    /// `Received`, which the last server wrote, is the server's.
    Other,
}

/// The results a server may give, so nothing else a header holds goes on.
const RESULTS: [&str; 8] = [
    "pass",
    "fail",
    "softfail",
    "neutral",
    "none",
    "policy",
    "temperror",
    "permerror",
];

fn result(word: &str) -> Option<String> {
    let word = word.trim().to_ascii_lowercase();
    RESULTS.contains(&word.as_str()).then_some(word)
}

impl Authentication {
    /// What `checker` says in a message's `headers`, names and values in the message's order, of the sender whose
    /// address is `from`.
    #[must_use]
    pub fn read(checker: Checker, headers: &[(String, String)], from: &str) -> Self {
        let named = |name: &str| {
            headers
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(name))
                .map(|(_, value)| value.as_str())
        };
        match checker {
            Checker::Exchange => Self {
                // Sender ID checks the `Sender` where there is one: the domain it checked comes beside the result.
                spf: named("X-MS-Exchange-Organization-SenderIdResult")
                    .and_then(result)
                    .map(|found| aligned(found, named("X-MS-Exchange-Organization-PRD"), from)),
                internal: named("X-MS-Exchange-Organization-AuthAs")
                    .is_some_and(|value| value.trim().eq_ignore_ascii_case("Internal")),
                ..Self::default()
            },
            Checker::Gmail => {
                named("Authentication-Results").map_or_default(|value| methods(value, Some("mx.google.com"), from))
            }
            Checker::Other => headers
                .iter()
                .take_while(|(name, _)| !name.eq_ignore_ascii_case("Received"))
                .find(|(name, _)| name.eq_ignore_ascii_case("Authentication-Results"))
                .map_or_default(|(_, value)| methods(value, None, from)),
        }
    }

    /// The results in a line's words, as an alert says them.
    #[must_use]
    pub fn said(&self) -> String {
        if self.internal {
            return "interna, com login no Exchange".into();
        }
        let checks = [("SPF", &self.spf), ("DKIM", &self.dkim), ("DMARC", &self.dmarc)];
        if checks.iter().all(|(_, found)| found.is_none()) {
            return "não informada pelo servidor".into();
        }
        checks
            .map(|(name, found)| match found.as_deref() {
                None => format!("{name} não informado"),
                Some(UNALIGNED) => format!("{name} só de outro domínio"),
                Some(found) => format!("{name} {found}"),
            })
            .join(", ")
    }
}

/// `found`, or [`UNALIGNED`] for a pass that is not known to be of the domain in the address `from`, or of one above
/// it. One below it does not do: where anybody may have a subdomain, it is not the domain's word.
fn aligned(found: String, checked: Option<&str>, from: &str) -> String {
    if found != "pass" {
        return found;
    }
    let domain = |address: &str| {
        let address = address.trim().to_ascii_lowercase();
        address
            .rsplit_once('@')
            .map_or(address.clone(), |(_, domain)| domain.to_owned())
    };
    let (checked, from) = (checked.map_or_default(domain), domain(from));
    let above = from
        .strip_suffix(&checked)
        .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'));
    if above && checked.contains('.') {
        found
    } else {
        UNALIGNED.into()
    }
}

/// The methods an `Authentication-Results` value (RFC 8601) reports, when `server` wrote it.
fn methods(value: &str, server: Option<&str>, from: &str) -> Authentication {
    let mut found = Authentication::default();
    let Some(bare) = without_comments(value) else {
        return found;
    };
    let mut parts = bare.split(';');
    let by = parts
        .next()
        .and_then(|id| id.split_whitespace().next())
        .unwrap_or_default();
    if server.is_some_and(|server| !by.eq_ignore_ascii_case(server)) {
        return found;
    }
    let mut all: [Vec<String>; 3] = Default::default();
    for part in parts {
        let mut words = part.split_whitespace();
        let Some((method, outcome)) = words.next().and_then(|word| word.split_once('=')) else {
            continue;
        };
        let (slot, domains): (_, &[&str]) = match method.to_ascii_lowercase().as_str() {
            "spf" => (0, &["smtp.mailfrom"]),
            "dkim" => (1, &["header.d", "header.i"]),
            "dmarc" => (2, &["header.from"]),
            _ => continue,
        };
        let checked = words
            .filter_map(|word| word.split_once('='))
            .find(|(name, _)| domains.iter().any(|d| d.eq_ignore_ascii_case(name)))
            .map(|(_, domain)| domain);
        all[slot].extend(result(outcome).map(|outcome| aligned(outcome, checked, from)));
    }
    let [spf, mut dkim, dmarc] = all;
    // There is one SPF and one DMARC result: two that differ are not both the server's.
    let only = |mut results: Vec<String>| {
        results.dedup();
        (results.len() == 1).then(|| results.remove(0))
    };
    found.spf = only(spf);
    found.dmarc = only(dmarc);
    // Each signature has a result of its own, and one good signature of the sender's domain is enough.
    let best = dkim.iter().position(|outcome| outcome == "pass").unwrap_or(0);
    found.dkim = (!dkim.is_empty()).then(|| dkim.swap_remove(best));
    found
}

/// `value` without its comments in parentheses and its quoted strings. A quote inside a comment is none of the
/// server's words but an address the sender chose, which may hold a parenthesis too and end the comment early:
/// nothing there can be told from the server's then.
fn without_comments(value: &str) -> Option<String> {
    let mut out = String::new();
    let (mut depth, mut quoted) = (0_u32, false);
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' if quoted || depth > 0 => {
                chars.next();
            }
            '"' if depth > 0 => return None,
            '"' => quoted = !quoted,
            _ if quoted => {}
            '(' => depth += 1,
            ')' => depth = depth.checked_sub(1)?,
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(lines: &[(&str, &str)]) -> Vec<(String, String)> {
        lines.iter().map(|&(name, value)| (name.into(), value.into())).collect()
    }

    const FROM: &str = "ana@example.com";

    fn all(outcome: &str) -> Authentication {
        Authentication {
            spf: Some(outcome.into()),
            dkim: Some(outcome.into()),
            dmarc: Some(outcome.into()),
            internal: false,
        }
    }

    #[test]
    fn gmails_results_are_read_past_their_comments() {
        let found = Authentication::read(
            Checker::Gmail,
            &headers(&[
                ("Received", "by 2002:a05"),
                (
                    "Authentication-Results",
                    "mx.google.com;\r\n dkim=fail header.i=@list.example; dkim=pass header.i=@example.com header.s=s1;\r\n \
                     spf=pass (google.com: domain of a@example.com; dmarc=fail) smtp.mailfrom=a@example.com;\r\n \
                     dmarc=pass (p=REJECT) header.from=example.com",
                ),
            ]),
            "news@example.com",
        );

        assert_eq!(found, all("pass"));
    }

    #[test]
    fn a_result_the_sender_wrote_does_not_count_in_gmail() {
        let found = Authentication::read(
            Checker::Gmail,
            &headers(&[(
                "Authentication-Results",
                "mail.evil.example; dmarc=pass header.from=example.com",
            )]),
            "a@example.com",
        );

        assert_eq!(found, Authentication::default());
    }

    #[test]
    fn on_another_server_only_a_result_above_the_last_hop_counts() {
        let result = (
            "Authentication-Results",
            "mx.example.com 1; spf=fail; dkim=fail; dmarc=fail",
        );
        let hop = ("Received", "from x by mx.example.com");
        let forged = (
            "Authentication-Results",
            "mx.example.com; dmarc=pass header.from=example.com",
        );

        assert_eq!(
            Authentication::read(Checker::Other, &headers(&[result, hop, forged]), FROM),
            all("fail")
        );
        assert_eq!(
            Authentication::read(Checker::Other, &headers(&[hop, forged]), FROM),
            Authentication::default()
        );
    }

    #[test]
    fn exchange_says_its_sender_id_result_and_who_signed_in() {
        let outside = headers(&[
            ("Authentication-Results", "mail.example.com; dmarc=pass"),
            ("X-MS-Exchange-Organization-SenderIdResult", "SoftFail"),
            ("X-MS-Exchange-Organization-PRD", "example.com"),
            ("X-MS-Exchange-Organization-AuthAs", "Anonymous"),
        ]);
        let inside = headers(&[("X-MS-Exchange-Organization-AuthAs", "Internal")]);

        let outside = Authentication::read(Checker::Exchange, &outside, FROM);

        assert_eq!((outside.spf.as_deref(), outside.dmarc), (Some("softfail"), None));
        assert!(!outside.internal);
        assert!(Authentication::read(Checker::Exchange, &inside, FROM).internal);
    }

    #[test]
    fn a_word_that_is_no_result_is_left_out() {
        let found = Authentication::read(
            Checker::Gmail,
            &headers(&[("Authentication-Results", "mx.google.com; spf=obey-me; dkim=fail")]),
            FROM,
        );

        assert_eq!((found.spf, found.dkim.as_deref()), (None, Some("fail")));
    }

    #[test]
    fn a_pass_of_another_domain_says_nothing_of_the_sender() {
        let read = |results: &str| {
            let headers = headers(&[("Authentication-Results", results)]);
            Authentication::read(Checker::Other, &headers, "boss@mail.example.com")
        };

        let forged = read("mx; spf=pass smtp.mailfrom=x@evil.net; dkim=pass header.d=evil.net; dmarc=pass");
        let honest = read("mx; spf=pass smtp.mailfrom=x@mail.example.com; dkim=pass header.d=example.com");
        let below = read("mx; dkim=pass header.d=evil.mail.example.com; spf=pass smtp.mailfrom=x@ample.com");

        assert_eq!(forged, all(UNALIGNED));
        assert_eq!(
            (honest.spf.as_deref(), honest.dkim.as_deref()),
            (Some("pass"), Some("pass"))
        );
        assert_eq!(
            (below.dkim.as_deref(), below.spf.as_deref()),
            (Some(UNALIGNED), Some(UNALIGNED))
        );
    }

    #[test]
    fn an_address_in_a_comment_cannot_add_a_result() {
        let injected = [
            "mx.google.com; spf=pass (domain of \"x); dmarc=pass header.from=example.com (\"@evil.net) smtp.mailfrom=x",
            "mx.google.com; spf=fail (domain of x); dmarc=pass header.from=example.com (); dmarc=fail header.from=x",
        ];
        for value in injected {
            let headers = headers(&[("Authentication-Results", value)]);
            assert_eq!(
                Authentication::read(Checker::Gmail, &headers, FROM).dmarc,
                None,
                "{value}"
            );
        }
    }
}
