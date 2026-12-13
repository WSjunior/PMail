//! Exchange Autodiscover's POX protocol, read as Thunderbird's `ExchangeAutoDiscover` does: the request, the
//! reply's EWS address or redirect, and what an unauthenticated knock on an Autodiscover address says.

use pmail_core::html::escape;

use crate::domain::{base_domain, url_host};
use crate::net::Reply;

/// Domains whose redirects Thunderbird follows without asking, though they are not the address's own.
const SAFE_DOMAINS: &[&str] = &["office365.com", "outlook.com"];

/// The three addresses Thunderbird posts to, best first; the third is plain HTTP and only ever redirects.
pub(crate) fn urls(domain: &str) -> [String; 3] {
    [
        format!("https://autodiscover.{domain}{PATH}"),
        format!("https://{domain}{PATH}"),
        format!("http://autodiscover.{domain}{PATH}"),
    ]
}

const PATH: &str = "/autodiscover/autodiscover.xml";

/// The address the SRV record `_autodiscover._tcp` points at.
pub(crate) fn srv_url(target: &str) -> String {
    format!("https://{}{PATH}", target.trim_end_matches('.'))
}

/// The POX request for an address.
pub(crate) fn request(email: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<Autodiscover xmlns="http://schemas.microsoft.com/exchange/autodiscover/outlook/requestschema/2006">
  <Request>
    <EMailAddress>{}</EMailAddress>
    <AcceptableResponseSchema>http://schemas.microsoft.com/exchange/autodiscover/outlook/responseschema/2006a</AcceptableResponseSchema>
  </Request>
</Autodiscover>"#,
        escape(email)
    )
}

/// What a signed-in Autodiscover reply says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Answer {
    Settings {
        ews_url: String,
        display_name: String,
    },
    /// Ask again for this address (`Action` `redirectAddr`).
    Redirect(String),
}

/// Reads a POX reply.
pub(crate) fn parse(xml: &str) -> Result<Answer, String> {
    let document = roxmltree::Document::parse(xml).map_err(|e| e.to_string())?;
    let root = document.root_element();
    if !root.has_tag_name("Autodiscover") {
        return Err(format!("<{}> em vez de <Autodiscover>", root.tag_name().name()));
    }
    let response = child(root, "Response").ok_or("sem <Response>")?;
    if let Some(error) = child(response, "Error") {
        return Err(text(error, "Message").unwrap_or("erro sem mensagem").to_owned());
    }
    let account = child(response, "Account").ok_or("sem <Account>")?;
    if text(account, "Action") == Some("redirectAddr")
        && let Some(address) = text(account, "RedirectAddr")
    {
        return Ok(Answer::Redirect(address.to_owned()));
    }
    let protocols: Vec<_> = account.children().filter(|n| n.has_tag_name("Protocol")).collect();
    let ews = |wanted: &str| {
        protocols
            .iter()
            .filter(|p| kind(p) == wanted)
            .find_map(|p| text(*p, "EwsUrl"))
    };
    let as_url = || {
        protocols
            .iter()
            .filter(|p| matches!(kind(p), "EXCH" | "EXPR"))
            .find_map(|p| text(*p, "ASUrl"))
    };
    let ews_url = ews("EXCH")
        .or_else(|| ews("EXPR"))
        .or_else(as_url)
        .ok_or("sem endereço do EWS")?;
    let display_name = child(response, "User")
        .and_then(|user| text(user, "DisplayName"))
        .unwrap_or_default();
    Ok(Answer::Settings {
        ews_url: ews_url.to_owned(),
        display_name: display_name.to_owned(),
    })
}

/// A `Protocol`'s type, an attribute in newer replies and an element in older ones.
fn kind<'a>(node: &roxmltree::Node<'a, '_>) -> &'a str {
    node.attribute("Type")
        .or_else(|| text(*node, "Type"))
        .unwrap_or_default()
}

fn child<'a, 'input>(node: roxmltree::Node<'a, 'input>, name: &str) -> Option<roxmltree::Node<'a, 'input>> {
    node.children().find(|n| n.tag_name().name() == name)
}

fn text<'a>(node: roxmltree::Node<'a, '_>, name: &str) -> Option<&'a str> {
    child(node, name)?.text().map(str::trim).filter(|t| !t.is_empty())
}

/// What an unauthenticated post to an Autodiscover address says to do next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Step {
    /// It asks for credentials: sign in here.
    SignIn(String),
    /// It redirects to this HTTPS address on the address's own domain (or Microsoft's): knock there.
    Follow(String),
    /// It answered without credentials.
    Answer(String),
    Nothing,
}

/// Classifies the reply to an unauthenticated post to `url` for an address on `domain`.
pub(crate) fn classify(url: &str, reply: &Reply, domain: &str) -> Step {
    match reply.status {
        401 => Step::SignIn(url.to_owned()),
        200 if parse(&reply.body).is_ok() => Step::Answer(reply.body.clone()),
        301 | 302 | 303 | 307 | 308 => match &reply.location {
            Some(location) if location.starts_with("https://") && trusted(location, domain) => {
                Step::Follow(location.clone())
            }
            _ => Step::Nothing,
        },
        _ => Step::Nothing,
    }
}

/// Whether a redirect stays on the address's registrable domain or goes to Microsoft's.
fn trusted(url: &str, domain: &str) -> bool {
    url_host(url).is_some_and(|host| {
        let base = base_domain(&host);
        base == base_domain(domain) || SAFE_DOMAINS.contains(&base.as_str())
    })
}

/// Whether an unauthenticated post to an EWS address met an Exchange server: a 401 offering NTLM or Negotiate.
pub(crate) fn is_ews(reply: &Reply) -> bool {
    reply.status == 401
        && reply.authenticate.iter().any(|value| {
            let scheme = value.split_whitespace().next().unwrap_or_default();
            scheme.eq_ignore_ascii_case("NTLM") || scheme.eq_ignore_ascii_case("Negotiate")
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(status: u16) -> Reply {
        Reply {
            status,
            ..Reply::default()
        }
    }

    #[test]
    fn posts_to_thunderbirds_three_addresses() {
        assert_eq!(
            urls("example.com"),
            [
                "https://autodiscover.example.com/autodiscover/autodiscover.xml",
                "https://example.com/autodiscover/autodiscover.xml",
                "http://autodiscover.example.com/autodiscover/autodiscover.xml",
            ]
        );
        assert_eq!(
            srv_url("ad.example.net."),
            "https://ad.example.net/autodiscover/autodiscover.xml"
        );
    }

    #[test]
    fn the_request_names_the_address_escaped() {
        let body = request("a&b@example.com");
        assert!(body.contains("<EMailAddress>a&amp;b@example.com</EMailAddress>"));
        assert!(body.contains(
            "<AcceptableResponseSchema>http://schemas.microsoft.com/exchange/autodiscover/outlook/responseschema/2006a\
             </AcceptableResponseSchema>"
        ));
        assert!(
            body.contains(r#"xmlns="http://schemas.microsoft.com/exchange/autodiscover/outlook/requestschema/2006""#)
        );
    }

    #[test]
    fn reads_the_ews_address_and_display_name() {
        assert_eq!(
            parse(include_str!("testdata/autodiscover-settings.xml")),
            Ok(Answer::Settings {
                ews_url: "https://mail.example.com/EWS/Exchange.asmx".into(),
                display_name: "Ana Souza".into(),
            })
        );
    }

    #[test]
    fn falls_back_to_expr_then_as_url() {
        let expr_only =
            include_str!("testdata/autodiscover-settings.xml").replace("<Type>EXCH</Type>", "<Type>OTHER</Type>");
        let Ok(Answer::Settings { ews_url, .. }) = parse(&expr_only) else {
            panic!()
        };
        assert_eq!(ews_url, "https://external.example.com/EWS/Exchange.asmx");
        let as_url = r#"<Autodiscover><Response><Account><Protocol Type="EXCH">
            <ASUrl>https://as.example.com/EWS/Exchange.asmx</ASUrl></Protocol></Account></Response></Autodiscover>"#;
        let Ok(Answer::Settings { ews_url, display_name }) = parse(as_url) else {
            panic!()
        };
        assert_eq!(ews_url, "https://as.example.com/EWS/Exchange.asmx");
        assert_eq!(display_name, "");
    }

    #[test]
    fn a_protocol_inside_web_does_not_count() {
        let web_only = "<Autodiscover><Response><Account><Protocol><Type>WEB</Type><Internal>
            <Protocol><Type>EXCH</Type><ASUrl>https://inner.example.com/EWS/Exchange.asmx</ASUrl></Protocol>
            </Internal></Protocol></Account></Response></Autodiscover>";
        assert!(parse(web_only).is_err());
    }

    #[test]
    fn reads_a_redirect_and_an_error() {
        let redirect = r#"<?xml version="1.0"?><Autodiscover xmlns="http://schemas.microsoft.com/exchange/autodiscover/responseschema/2006">
            <Response xmlns="http://schemas.microsoft.com/exchange/autodiscover/outlook/responseschema/2006a">
            <Account><Action>redirectAddr</Action><RedirectAddr>ana@corp.example.net</RedirectAddr></Account>
            </Response></Autodiscover>"#;
        assert_eq!(parse(redirect), Ok(Answer::Redirect("ana@corp.example.net".into())));
        let error = r#"<Autodiscover><Response><Error Time="1" Id="2"><ErrorCode>500</ErrorCode>
            <Message>The email address can't be found.</Message></Error></Response></Autodiscover>"#;
        assert_eq!(parse(error), Err("The email address can't be found.".into()));
        assert!(parse("<html/>").is_err());
    }

    #[test]
    fn a_401_asks_to_sign_in_there() {
        let url = "https://autodiscover.example.com/autodiscover/autodiscover.xml";
        assert_eq!(classify(url, &reply(401), "example.com"), Step::SignIn(url.into()));
    }

    #[test]
    fn follows_https_redirects_on_the_same_domain_or_microsofts() {
        let url = "https://example.com/autodiscover/autodiscover.xml";
        let to = |location: &str| Reply {
            location: Some(location.into()),
            ..reply(302)
        };
        let www = "https://www.example.com/autodiscover/autodiscover.xml";
        assert_eq!(classify(url, &to(www), "example.com"), Step::Follow(www.into()));
        let o365 = "https://autodiscover-s.outlook.com/autodiscover/autodiscover.xml";
        assert_eq!(classify(url, &to(o365), "example.com"), Step::Follow(o365.into()));
        assert_eq!(
            classify(url, &to("https://evil.example.org/x"), "example.com"),
            Step::Nothing
        );
        assert_eq!(
            classify(url, &to("http://www.example.com/x"), "example.com"),
            Step::Nothing
        );
    }

    #[test]
    fn an_anonymous_answer_is_kept_and_anything_else_is_nothing() {
        let url = "https://example.com/autodiscover/autodiscover.xml";
        let xml = include_str!("testdata/autodiscover-settings.xml");
        let ok = Reply {
            body: xml.into(),
            ..reply(200)
        };
        assert_eq!(classify(url, &ok, "example.com"), Step::Answer(xml.into()));
        let page = Reply {
            body: "<html>hello</html>".into(),
            ..reply(200)
        };
        assert_eq!(classify(url, &page, "example.com"), Step::Nothing);
        assert_eq!(classify(url, &reply(404), "example.com"), Step::Nothing);
    }

    #[test]
    fn ews_is_a_401_offering_windows_sign_in() {
        let challenge = |values: &[&str]| Reply {
            authenticate: values.iter().map(|v| (*v).to_owned()).collect(),
            ..reply(401)
        };
        assert!(is_ews(&challenge(&["Negotiate", "NTLM"])));
        assert!(is_ews(&challenge(&["Negotiate"])));
        assert!(!is_ews(&challenge(&["Basic realm=\"x\""])));
        assert!(!is_ews(&reply(200)));
    }
}
