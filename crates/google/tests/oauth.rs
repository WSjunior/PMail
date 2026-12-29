//! Signing in with Google in the browser: the address PMail opens, what the browser hands back to it, and the
//! tokens Google answers.

use std::io::{Read as _, Write as _};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use pmail_google::Error;
use pmail_google::oauth::{self, App, Loopback};

fn app() -> App {
    App {
        id: "123.apps.googleusercontent.com".into(),
        secret: "shh".into(),
    }
}

#[test]
fn the_challenge_is_the_verifiers_sha256_in_base64url() {
    // RFC 7636, appendix B.
    assert_eq!(
        oauth::challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
        "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
    );
}

#[test]
fn each_sign_in_gets_its_own_verifier() {
    let (a, b) = (oauth::Pkce::new().unwrap(), oauth::Pkce::new().unwrap());

    assert_ne!(a.verifier, b.verifier);
}

#[test]
fn a_verifier_is_long_enough_for_google() {
    // RFC 7636 asks for 43 to 128 characters.
    assert!((43..=128).contains(&oauth::Pkce::new().unwrap().verifier.len()));
}

#[test]
fn the_sign_in_page_asks_for_the_contacts_over_carddav() {
    let url = oauth::authorize_url(&app(), "http://127.0.0.1:5000", "CH", "ST", "ana@gmail.com");

    assert!(
        url.contains("https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fcarddav"),
        "{url}"
    );
}

#[test]
fn the_sign_in_page_asks_for_the_filters_the_mail_permission_does_not_cover() {
    let url = oauth::authorize_url(&app(), "http://127.0.0.1:5000", "CH", "ST", "ana@gmail.com");

    assert!(url.contains("auth%2Fgmail.settings.basic"), "{url}");
}

#[test]
fn the_sign_in_page_asks_for_mail_and_calendar_with_a_refresh_token() {
    let url = oauth::authorize_url(&app(), "http://127.0.0.1:5000", "CH", "ST", "ana@gmail.com");

    for part in [
        "https://accounts.google.com/o/oauth2/v2/auth?",
        "client_id=123.apps.googleusercontent.com",
        "redirect_uri=http%3A%2F%2F127.0.0.1%3A5000",
        "response_type=code",
        "code_challenge=CH",
        "code_challenge_method=S256",
        "state=ST",
        "access_type=offline",
        "prompt=consent",
        "login_hint=ana%40gmail.com",
        "https%3A%2F%2Fmail.google.com%2F",
        "https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fcalendar",
    ] {
        assert!(url.contains(part), "{part} missing from {url}");
    }
}

#[test]
fn the_redirect_gives_the_code() {
    let code = oauth::redirect("GET /?state=ST&code=4%2F0Ab-x&scope=email HTTP/1.1", "ST").unwrap();

    assert_eq!(code.as_deref(), Some("4/0Ab-x"));
}

#[test]
fn a_redirect_for_another_sign_in_is_refused() {
    assert!(oauth::redirect("GET /?state=OTHER&code=x HTTP/1.1", "ST").is_err());
}

#[test]
fn a_refused_consent_says_so() {
    assert!(matches!(
        oauth::redirect("GET /?error=access_denied&state=ST HTTP/1.1", "ST"),
        Err(Error::Denied)
    ));
}

#[test]
fn the_browsers_other_requests_are_not_the_redirect() {
    assert_eq!(oauth::redirect("GET /favicon.ico HTTP/1.1", "ST").unwrap(), None);
}

fn id_token(claims: &str) -> String {
    format!("h.{}.s", URL_SAFE_NO_PAD.encode(claims))
}

#[test]
fn the_tokens_carry_the_address_that_signed_in() {
    let reply = format!(
        r#"{{"access_token":"ya29","expires_in":3599,"refresh_token":"1//r","scope":"openid https://mail.google.com/ https://www.googleapis.com/auth/calendar https://www.googleapis.com/auth/userinfo.email","token_type":"Bearer","id_token":"{}"}}"#,
        id_token(r#"{"email":"ana@gmail.com","email_verified":true}"#)
    );

    let tokens = oauth::tokens(&reply).unwrap();

    assert_eq!(
        (tokens.email.as_str(), tokens.refresh.as_str(), tokens.access.as_str()),
        ("ana@gmail.com", "1//r", "ya29")
    );
}

#[test]
fn a_consent_without_gmail_is_refused() {
    let reply = format!(
        r#"{{"access_token":"ya29","expires_in":3599,"refresh_token":"1//r","scope":"openid https://www.googleapis.com/auth/calendar","id_token":"{}"}}"#,
        id_token(r#"{"email":"ana@gmail.com"}"#)
    );

    assert!(matches!(oauth::tokens(&reply), Err(Error::Scope(_))));
}

#[test]
fn a_refreshed_token_keeps_its_lifetime() {
    let (token, seconds) = oauth::refreshed(r#"{"access_token":"ya29.new","expires_in":3599}"#).unwrap();

    assert_eq!((token.as_str(), seconds), ("ya29.new", 3599));
}

#[test]
fn a_revoked_refresh_token_asks_to_sign_in_again() {
    assert!(matches!(
        oauth::refreshed(r#"{"error":"invalid_grant","error_description":"Token has been expired or revoked."}"#),
        Err(Error::Revoked)
    ));
}

#[test]
fn the_client_file_google_hands_out_is_read() {
    let app = App::from_json(
        r#"{"installed":{"client_id":"9.apps.googleusercontent.com","project_id":"p","client_secret":"s3","redirect_uris":["http://localhost"]}}"#,
    )
    .unwrap();

    assert_eq!(
        (app.id.as_str(), app.secret.as_str()),
        ("9.apps.googleusercontent.com", "s3")
    );
}

#[test]
fn the_loopback_answers_the_browser_and_gives_the_code() {
    let loopback = Loopback::bind().unwrap();
    let address = loopback.redirect_uri().trim_start_matches("http://").to_owned();
    let browser = std::thread::spawn(move || {
        let mut stream = std::net::TcpStream::connect(address).unwrap();
        stream
            .write_all(b"GET /?state=ST&code=abc HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
            .unwrap();
        let mut page = String::new();
        stream.read_to_string(&mut page).unwrap();
        page
    });

    let code = loopback.wait("ST").unwrap();
    let page = browser.join().unwrap();

    assert_eq!(code, "abc");
    assert!(page.starts_with("HTTP/1.1 200"));
}

#[test]
fn a_cancelled_sign_in_stops_waiting() {
    let loopback = Loopback::bind().unwrap();
    let cancel = loopback.canceller();
    let canceller = std::thread::spawn(move || cancel.cancel());

    let waited = loopback.wait("ST");
    canceller.join().unwrap();

    assert!(matches!(waited, Err(Error::Cancelled)));
}

#[test]
fn a_connection_that_sends_nothing_does_not_hold_up_the_redirect() {
    let loopback = Loopback::bind().unwrap();
    let address = loopback.redirect_uri().trim_start_matches("http://").to_owned();
    // A browser opens connections ahead of use; this one never sends a request.
    let idle = std::net::TcpStream::connect(&address).unwrap();
    let browser = std::thread::spawn(move || {
        let mut stream = std::net::TcpStream::connect(address).unwrap();
        stream
            .write_all(b"GET /?state=ST&code=abc HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
            .unwrap();
        let mut page = String::new();
        stream.read_to_string(&mut page).unwrap();
    });
    let (sent, got) = std::sync::mpsc::channel();
    std::thread::spawn(move || sent.send(loopback.wait("ST")));

    // estavel: generous ceiling, reached only when the wait hangs on the idle connection
    let code = got.recv_timeout(std::time::Duration::from_secs(30));
    drop(idle);
    browser.join().unwrap();

    assert_eq!(code.ok().and_then(Result::ok).as_deref(), Some("abc"));
}
