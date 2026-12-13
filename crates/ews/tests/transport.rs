//! The NTLM handshake's pieces the transport reads from a server's reply.

use pmail_ews::transport::challenge_token;

#[test]
fn the_challenge_is_read_under_the_ntlm_or_the_negotiate_prefix() {
    assert_eq!(challenge_token(["NTLM TlRMTVNTUAACAAAA"]), Some("TlRMTVNTUAACAAAA"));
    assert_eq!(
        challenge_token(["Negotiate", "Negotiate TlRMTVNTUAACAAAA"]),
        Some("TlRMTVNTUAACAAAA")
    );
}

#[test]
fn a_bare_scheme_offer_carries_no_challenge() {
    assert_eq!(challenge_token(["Negotiate", "NTLM", "Basic realm=\"x\""]), None);
}
