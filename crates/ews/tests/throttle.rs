//! Exchange's throttling: a busy server says how long to back off, and the request goes again after that wait.

use std::cell::RefCell;
use std::time::Duration;

use pmail_ews::Error;
use pmail_ews::soap;
use pmail_ews::transport::retry_busy;

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

#[test]
fn a_busy_response_message_says_how_long_to_back_off() {
    assert_eq!(soap::back_off(&fixture("busy.xml")), Some(Duration::from_secs(2)));
}

#[test]
fn a_busy_fault_says_how_long_to_back_off_capped_at_five_minutes() {
    assert_eq!(
        soap::back_off(&fixture("busy-fault.xml")),
        Some(Duration::from_secs(300))
    );
}

#[test]
fn a_reply_that_is_not_busy_asks_for_no_wait() {
    assert_eq!(soap::back_off(&fixture("find.xml")), None);
    assert_eq!(soap::back_off(&fixture("fault.xml")), None);
    assert_eq!(soap::back_off("not xml"), None);
}

#[test]
fn a_busy_server_is_asked_again_after_the_wait_it_named() {
    let replies = RefCell::new(vec![fixture("find.xml"), fixture("busy.xml")]);
    let waits = RefCell::new(Vec::new());
    let reply = retry_busy(|| Ok(replies.borrow_mut().pop().unwrap()), &|wait| {
        waits.borrow_mut().push(wait);
    })
    .unwrap();
    assert_eq!(reply, fixture("find.xml"));
    assert_eq!(*waits.borrow(), [Duration::from_secs(2)]);
}

#[test]
fn a_server_still_busy_after_three_retries_answers_its_busy_reply() {
    let sent = RefCell::new(0);
    let waits = RefCell::new(0);
    let reply = retry_busy(
        || {
            *sent.borrow_mut() += 1;
            Ok(fixture("busy.xml"))
        },
        &|_| *waits.borrow_mut() += 1,
    )
    .unwrap();
    assert_eq!((*sent.borrow(), *waits.borrow()), (4, 3));
    assert_eq!(reply, fixture("busy.xml"));
}

#[test]
fn a_network_error_is_not_retried() {
    let sent = RefCell::new(0);
    let result = retry_busy(
        || {
            *sent.borrow_mut() += 1;
            Err(Error::Http("caiu".into()))
        },
        &|_| panic!("no wait for a network error"),
    );
    assert!(matches!(result, Err(Error::Http(_))));
    assert_eq!(*sent.borrow(), 1);
}
