//! The server's push: the subscription, the events a streaming reply brings and how the client waits on them.

use std::sync::Mutex;
use std::time::Duration;

use pmail_ews::Error;
use pmail_ews::client::Client;
use pmail_ews::watch::{self, Envelopes, Part, Told};

const NS: &str = r#"xmlns:t="http://schemas.microsoft.com/exchange/services/2006/types" xmlns:m="http://schemas.microsoft.com/exchange/services/2006/messages""#;

/// An envelope as Exchange 2019 streams it: the root unprefixed.
fn envelope(body: &str) -> String {
    format!(
        r#"<Envelope xmlns="http://schemas.xmlsoap.org/soap/envelope/"><soap11:Body xmlns:soap11="http://schemas.xmlsoap.org/soap/envelope/" {NS}>{body}</soap11:Body></Envelope>"#
    )
}

fn message(class: &str, inside: &str) -> String {
    envelope(&format!(
        r#"<m:GetStreamingEventsResponse><m:ResponseMessages><m:GetStreamingEventsResponseMessage ResponseClass="{class}">{inside}</m:GetStreamingEventsResponseMessage></m:ResponseMessages></m:GetStreamingEventsResponse>"#
    ))
}

fn alive() -> String {
    message(
        "Success",
        "<m:ResponseCode>NoError</m:ResponseCode><m:ConnectionStatus>OK</m:ConnectionStatus>",
    )
}

fn notified(events: &str) -> String {
    message(
        "Success",
        &format!(
            "<m:ResponseCode>NoError</m:ResponseCode><m:Notifications><m:Notification><t:SubscriptionId>S1</t:SubscriptionId>{events}</m:Notification></m:Notifications>"
        ),
    )
}

fn new_mail(folder: &str) -> String {
    notified(&format!(
        r#"<t:NewMailEvent><t:TimeStamp>2026-12-31T17:00:00Z</t:TimeStamp><t:ItemId Id="M1" ChangeKey="c"/><t:ParentFolderId Id="{folder}" ChangeKey="c"/></t:NewMailEvent>"#
    ))
}

fn refused(code: &str) -> String {
    message(
        "Error",
        &format!("<m:MessageText>refused</m:MessageText><m:ResponseCode>{code}</m:ResponseCode>"),
    )
}

fn subscribed() -> String {
    envelope(
        r#"<m:SubscribeResponse><m:ResponseMessages><m:SubscribeResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:SubscriptionId>S1</m:SubscriptionId></m:SubscribeResponseMessage></m:ResponseMessages></m:SubscribeResponse>"#,
    )
}

#[test]
fn an_events_folders_are_named_once_and_a_move_names_both() {
    let moved = r#"<t:MovedEvent><t:ItemId Id="M2"/><t:ParentFolderId Id="B"/><t:OldItemId Id="M1"/><t:OldParentFolderId Id="A"/></t:MovedEvent><t:ModifiedEvent><t:ItemId Id="M3"/><t:ParentFolderId Id="B"/></t:ModifiedEvent>"#;

    assert_eq!(
        watch::parse_events(&notified(moved)).unwrap(),
        Part::Folders(vec!["B".into(), "A".into()])
    );
    assert_eq!(watch::parse_events(&alive()).unwrap(), Part::Folders(Vec::new()));
}

#[test]
fn a_reply_in_pieces_is_cut_into_its_envelopes() {
    let reply = format!("{}\r\n{}", alive(), new_mail("Reuniões"));
    let mut envelopes = Envelopes::default();
    let cut: Vec<String> = reply.as_bytes().chunks(7).flat_map(|p| envelopes.push(p)).collect();

    assert_eq!(cut, [alive(), new_mail("Reuniões")]);
}

#[test]
fn a_watch_subscribes_once_and_tells_the_folders_that_changed() {
    let client = Client::with_transport(|soap: &str| {
        Ok(if soap.contains("<m:Subscribe>") {
            subscribed()
        } else {
            assert!(soap.contains("<t:SubscriptionId>S1<"));
            alive() + &new_mail("INBOX")
        })
    });
    let mut heard = Vec::new();
    let mut told = |what| {
        heard.push(what);
        true
    };

    client.watch(Duration::from_mins(3), &mut told).unwrap();
    client.watch(Duration::from_mins(3), &mut told).unwrap();

    let inbox = Told::Folders(vec!["INBOX".into()]);
    assert_eq!(heard, [Told::Restarted, Told::Quiet, inbox.clone(), Told::Quiet, inbox]);
}

#[test]
fn a_subscription_the_server_lost_is_made_again_and_said() {
    let replies = Mutex::new(vec![subscribed(), refused("ErrorSubscriptionNotFound"), subscribed()]);
    let client = Client::with_transport(move |_: &str| Ok(replies.lock().unwrap().pop().unwrap()));
    let mut heard = Vec::new();

    client
        .watch(Duration::from_mins(3), &mut |what| {
            heard.push(what);
            true
        })
        .unwrap();

    assert_eq!(heard, [Told::Restarted, Told::Restarted]);
}

#[test]
fn another_refusal_is_the_watchs_error() {
    let client = Client::with_transport(|soap: &str| {
        Ok(if soap.contains("<m:Subscribe>") {
            subscribed()
        } else {
            refused("ErrorAccessDenied")
        })
    });

    let failed = client.watch(Duration::from_mins(3), &mut |_| true).unwrap_err();

    assert!(matches!(failed, Error::Server(_)));
}
