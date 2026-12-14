//! MX and SRV records over DNS-over-HTTPS. Thunderbird asks the system resolver; Rust's standard library resolves
//! only addresses, so this asks Google's JSON API and, when that fails, Cloudflare's.

use serde::Deserialize;

/// A record type the lookups need.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Mx,
    Srv,
}

impl Kind {
    const fn code(self) -> u16 {
        match self {
            Self::Mx => 15,
            Self::Srv => 33,
        }
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Mx => "MX",
            Self::Srv => "SRV",
        }
    }
}

/// The resolvers to ask, in order, and the `Accept` header each wants.
pub(crate) fn urls(name: &str, kind: Kind) -> [(String, &'static str); 2] {
    let kind = kind.name();
    [
        (
            format!("https://dns.google/resolve?name={name}&type={kind}"),
            "application/json",
        ),
        (
            format!("https://cloudflare-dns.com/dns-query?name={name}&type={kind}"),
            "application/dns-json",
        ),
    ]
}

/// An SRV record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Srv {
    pub priority: u16,
    pub weight: u16,
    pub port: u16,
    pub target: String,
}

#[derive(Deserialize)]
struct Reply {
    #[serde(rename = "Status")]
    status: u32,
    #[serde(rename = "Answer", default)]
    answer: Vec<Record>,
}

#[derive(Deserialize)]
struct Record {
    #[serde(rename = "type")]
    kind: u16,
    data: String,
}

/// The `data` of every record of a kind in a JSON reply; a name that does not exist has none.
fn records(json: &str, kind: Kind) -> Result<Vec<String>, String> {
    let reply: Reply = serde_json::from_str(json).map_err(|e| e.to_string())?;
    match reply.status {
        // NOERROR, or NXDOMAIN: a name that does not exist has no records.
        0 | 3 => Ok(reply
            .answer
            .into_iter()
            .filter(|r| r.kind == kind.code())
            .map(|r| r.data)
            .collect()),
        status => Err(format!("DNS respondeu com o código {status}")),
    }
}

/// The MX hosts, lowest preference first, without the trailing dot; a null MX (`0 .`) is no host.
pub(crate) fn mx_hosts(json: &str) -> Result<Vec<String>, String> {
    let mut hosts: Vec<(u16, String)> = records(json, Kind::Mx)?
        .iter()
        .filter_map(|data| {
            let (preference, host) = data.split_once(' ')?;
            let host = host.trim().trim_end_matches('.');
            Some((preference.parse().ok()?, host.to_ascii_lowercase())).filter(|(_, h)| !h.is_empty())
        })
        .collect();
    hosts.sort_by_key(|(preference, _)| *preference);
    Ok(hosts.into_iter().map(|(_, host)| host).collect())
}

/// The SRV records, lowest priority first and, within one, heaviest first.
pub(crate) fn srv_records(json: &str) -> Result<Vec<Srv>, String> {
    let mut records: Vec<Srv> = records(json, Kind::Srv)?
        .iter()
        .filter_map(|data| {
            let mut fields = data.split_whitespace();
            let srv = Srv {
                priority: fields.next()?.parse().ok()?,
                weight: fields.next()?.parse().ok()?,
                port: fields.next()?.parse().ok()?,
                target: fields.next()?.trim_end_matches('.').to_ascii_lowercase(),
            };
            Some(srv).filter(|srv| !srv.target.is_empty())
        })
        .collect();
    records.sort_by_key(|srv| (srv.priority, std::cmp::Reverse(srv.weight)));
    Ok(records)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_google_then_cloudflare() {
        assert_eq!(
            urls("example.com", Kind::Mx),
            [
                (
                    "https://dns.google/resolve?name=example.com&type=MX".to_owned(),
                    "application/json"
                ),
                (
                    "https://cloudflare-dns.com/dns-query?name=example.com&type=MX".to_owned(),
                    "application/dns-json"
                ),
            ]
        );
        assert_eq!(
            urls("_autodiscover._tcp.example.com", Kind::Srv)[0].0,
            "https://dns.google/resolve?name=_autodiscover._tcp.example.com&type=SRV"
        );
    }

    #[test]
    fn sorts_mx_hosts_by_number_not_text() {
        let json = r#"{"Status":0,"TC":false,"RD":true,"RA":true,"AD":false,"CD":false,
            "Question":[{"name":"example.com.","type":15}],
            "Answer":[{"name":"example.com.","type":5,"TTL":300,"data":"alias.example.com."},
                      {"name":"example.com.","type":15,"TTL":300,"data":"20 mx-us.mailhost.net."},
                      {"name":"example.com.","type":15,"TTL":300,"data":"5 mx-br.mailhost.net."},
                      {"name":"example.com.","type":15,"TTL":300,"data":"100 backup.mailhost.net."}],
            "Comment":"Response from 192.0.2.1."}"#;
        assert_eq!(
            mx_hosts(json).unwrap(),
            ["mx-br.mailhost.net", "mx-us.mailhost.net", "backup.mailhost.net"]
        );
    }

    #[test]
    fn a_null_mx_or_a_missing_name_has_no_host() {
        let null = r#"{"Status":0,"Answer":[{"name":"example.com","type":15,"TTL":300,"data":"0 ."}]}"#;
        assert_eq!(mx_hosts(null).unwrap(), [] as [String; 0]);
        let nxdomain = r#"{"Status":3,"Authority":[{"name":"com.","type":6,"TTL":900,"data":"a.gtld-servers.net."}]}"#;
        assert_eq!(mx_hosts(nxdomain).unwrap(), [] as [String; 0]);
        let no_answer =
            r#"{"Status":0,"Authority":[{"name":"example.com.","type":6,"TTL":60,"data":"ns. host. 1 2 3 4 5"}]}"#;
        assert_eq!(srv_records(no_answer).unwrap(), []);
    }

    #[test]
    fn a_failing_resolver_is_an_error() {
        assert!(mx_hosts(r#"{"Status":2}"#).is_err());
        assert!(mx_hosts("<html>").is_err());
    }

    #[test]
    fn reads_srv_records_best_first() {
        let json = r#"{"Status":0,"Answer":[
            {"name":"_autodiscover._tcp.example.com.","type":33,"TTL":300,"data":"10 5 443 b.example.net."},
            {"name":"_autodiscover._tcp.example.com.","type":33,"TTL":300,"data":"0 1 443 c.example.net."},
            {"name":"_autodiscover._tcp.example.com.","type":33,"TTL":300,"data":"0 9 8443 a.example.net."}]}"#;
        let records = srv_records(json).unwrap();
        assert_eq!(
            records.iter().map(|r| r.target.as_str()).collect::<Vec<_>>(),
            ["a.example.net", "c.example.net", "b.example.net"]
        );
        assert_eq!(
            records[0],
            Srv {
                priority: 0,
                weight: 9,
                port: 8443,
                target: "a.example.net".into()
            }
        );
    }
}
