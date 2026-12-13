//! An address's parts and the domains around it.
//!
//! Thunderbird asks Mozilla's Public Suffix List for a host's registrable domain (its eTLD+1). This crate keeps a
//! small built-in rule instead: the last two labels, or three when the last two are a country's public second
//! level (`com.br`, `co.uk`, `com.au`…). Private suffixes (`github.io`, `blogspot.com`) and the rarer public ones
//! (`k12.ca.us`, `kawasaki.jp`) are missed; for them the lookups by MX ask one level too high, which only costs a
//! request that finds nothing.

/// An e-mail address split at its `@`, the domain in lower case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Address {
    pub local: String,
    pub domain: String,
}

impl Address {
    /// The whole address, as the user typed it but with the domain in lower case.
    pub fn email(&self) -> String {
        format!("{}@{}", self.local, self.domain)
    }
}

/// Splits an address; `None` when it is not one (no `@`, an empty side, spaces, a domain without a dot).
pub(crate) fn split(email: &str) -> Option<Address> {
    let (local, domain) = email.trim().split_once('@')?;
    let domain = domain.trim_end_matches('.').to_ascii_lowercase();
    let valid = !local.is_empty()
        && !domain.starts_with('.')
        && domain.contains('.')
        && !domain.contains("..")
        && !email.trim().chars().any(char::is_whitespace)
        && !domain.contains('@')
        && domain.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '.');
    valid.then(|| Address {
        local: local.to_owned(),
        domain,
    })
}

/// The second-level labels a two-letter country code puts under itself as public suffixes.
const COUNTRY_SECOND_LEVELS: &[&str] = &[
    "ac", "co", "com", "edu", "gov", "mil", "net", "nom", "org", "ne", "or", "go", "gob", "art", "blog", "ind", "eng",
    "adv", "med",
];

/// A host's registrable domain (its eTLD+1) by the rule in the module's documentation.
pub(crate) fn base_domain(host: &str) -> String {
    let labels = labels(host);
    let keep = suffix_length(&labels) + 1;
    labels[labels.len().saturating_sub(keep)..].join(".")
}

/// A host's labels in lower case, without the root's trailing dot.
fn labels(host: &str) -> Vec<String> {
    host.trim_end_matches('.')
        .split('.')
        .map(str::to_ascii_lowercase)
        .collect()
}

/// How many of the last labels are the public suffix.
fn suffix_length(labels: &[String]) -> usize {
    match labels {
        [.., second, top] if top.len() == 2 && COUNTRY_SECOND_LEVELS.contains(&second.as_str()) => 2,
        _ => 1,
    }
}

/// The registrable domain and one label more (Thunderbird's `getNextSubDomain`); `None` when the host is no
/// longer than its registrable domain.
pub(crate) fn next_subdomain(host: &str) -> Option<String> {
    let labels = labels(host);
    let keep = suffix_length(&labels) + 2;
    (labels.len() >= keep).then(|| labels[labels.len() - keep..].join("."))
}

/// The NetBIOS-style domain Windows sign-ins often take: the domain's first label in upper case.
pub(crate) fn netbios(domain: &str) -> String {
    domain.split('.').next().unwrap_or_default().to_ascii_uppercase()
}

/// The host of an `http` or `https` URL, in lower case, without its port.
pub(crate) fn url_host(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority.rsplit('@').next()?.split(':').next()?;
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_an_address_and_lowers_its_domain() {
        let address = split(" Ana@Example.COM ").unwrap();
        assert_eq!(address.local, "Ana");
        assert_eq!(address.domain, "example.com");
        assert_eq!(address.email(), "Ana@example.com");
    }

    #[test]
    fn refuses_what_is_not_an_address() {
        for text in [
            "",
            "ana",
            "@example.com",
            "ana@",
            "a na@example.com",
            "a@b@example.com",
            "a@localhost",
        ] {
            assert_eq!(split(text), None, "{text}");
        }
    }

    #[test]
    fn base_domain_takes_two_labels_or_three_under_a_country_suffix() {
        assert_eq!(base_domain("mx-br.spfbl.net"), "spfbl.net");
        assert_eq!(base_domain("aspmx.l.google.com."), "google.com");
        assert_eq!(base_domain("mx.uol.com.br"), "uol.com.br");
        assert_eq!(base_domain("mail.example.co.uk"), "example.co.uk");
        assert_eq!(base_domain("Example.COM"), "example.com");
        // A two-letter domain under a country is a name, not a suffix.
        assert_eq!(base_domain("mail.ab.de"), "ab.de");
    }

    #[test]
    fn next_subdomain_adds_one_label() {
        assert_eq!(next_subdomain("aspmx.l.google.com").as_deref(), Some("l.google.com"));
        assert_eq!(next_subdomain("mx-br.spfbl.net").as_deref(), Some("mx-br.spfbl.net"));
        assert_eq!(next_subdomain("a.b.mx.uol.com.br").as_deref(), Some("mx.uol.com.br"));
        assert_eq!(next_subdomain("spfbl.net"), None);
    }

    #[test]
    fn netbios_is_the_first_label_upper_case() {
        assert_eq!(netbios("example.com.br"), "EXAMPLE");
    }

    #[test]
    fn url_host_drops_scheme_port_and_path() {
        assert_eq!(
            url_host("https://Mail.Example.com:8443/EWS/Exchange.asmx").as_deref(),
            Some("mail.example.com")
        );
        assert_eq!(url_host("http://example.com").as_deref(), Some("example.com"));
        assert_eq!(url_host("ftp://example.com/"), None);
    }
}
