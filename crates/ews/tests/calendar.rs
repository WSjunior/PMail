//! The calendar's EWS requests, read back as XML, and its replies, shaped as Exchange 2016 writes them.

use chrono::{DateTime, TimeZone, Utc};
use pmail_ews::Error;
use pmail_ews::soap::{self, Event, NewEvent};
use roxmltree::{Document, Node};

const TYPES: &str = "http://schemas.microsoft.com/exchange/services/2006/types";
const MESSAGES: &str = "http://schemas.microsoft.com/exchange/services/2006/messages";

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn at(y: i32, m: u32, d: u32, h: u32, min: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(y, m, d, h, min, 0).unwrap()
}

/// The one element named `name` in `namespace`.
fn element<'a>(doc: &'a Document, namespace: &str, name: &str) -> Node<'a, 'a> {
    let mut found = doc
        .descendants()
        .filter(|n| n.tag_name().namespace() == Some(namespace) && n.tag_name().name() == name);
    let node = found.next().unwrap_or_else(|| panic!("no {name}"));
    assert!(found.next().is_none(), "more than one {name}");
    node
}

fn text<'a>(doc: &'a Document, name: &str) -> &'a str {
    element(doc, TYPES, name).text().unwrap_or_default()
}

fn meeting() -> NewEvent {
    NewEvent {
        subject: "Revisão <trimestral> & metas".into(),
        start: at(2026, 12, 14, 13, 0),
        end: at(2026, 12, 14, 14, 30),
        location: "Sala \"A\"".into(),
        all_day: false,
        body: "Trazer os números de <novembro>.".into(),
    }
}

#[test]
fn calendar_view_asks_the_calendar_between_the_two_instants_in_utc() {
    let xml = soap::calendar(&at(2026, 12, 1, 3, 0), &at(2027, 1, 1, 3, 0));
    let doc = Document::parse(&xml).unwrap();
    let find = element(&doc, MESSAGES, "FindItem");
    assert_eq!(find.attribute("Traversal"), Some("Shallow"));
    let view = element(&doc, MESSAGES, "CalendarView");
    assert_eq!(view.attribute("StartDate"), Some("2026-12-01T03:00:00Z"));
    assert_eq!(view.attribute("EndDate"), Some("2027-01-01T03:00:00Z"));
    assert_eq!(view.attribute("MaxEntriesReturned"), Some("500"));
    let folder = element(&doc, TYPES, "DistinguishedFolderId");
    assert_eq!(folder.attribute("Id"), Some("calendar"));
    assert_eq!(folder.parent().unwrap().tag_name().name(), "ParentFolderIds");
}

#[test]
fn calendar_view_asks_the_fields_an_event_shows_and_not_its_body() {
    let xml = soap::calendar(&at(2026, 12, 1, 0, 0), &at(2026, 12, 2, 0, 0));
    let doc = Document::parse(&xml).unwrap();
    let fields: Vec<&str> = doc
        .descendants()
        .filter(|n| n.tag_name().name() == "FieldURI")
        .filter_map(|n| n.attribute("FieldURI"))
        .collect();
    assert_eq!(
        fields,
        [
            "item:Subject",
            "calendar:Start",
            "calendar:End",
            "calendar:Location",
            "calendar:IsAllDayEvent",
            "calendar:Organizer"
        ]
    );
}

#[test]
fn calendar_reply_reads_each_event() {
    let events = soap::parse_calendar(&fixture("calendar.xml")).unwrap();
    assert_eq!(
        events[1],
        Event {
            id: "AAMk-reuniao".into(),
            change_key: "DwAA-reuniao".into(),
            subject: "Reunião de planejamento".into(),
            start: "2026-12-14T13:00:00Z".into(),
            end: "2026-12-14T14:30:00Z".into(),
            location: "Sala 2".into(),
            all_day: false,
            organizer: "marina@example.com".into(),
        }
    );
}

#[test]
fn calendar_reply_reads_an_all_day_event_with_its_organizer_name() {
    let events = soap::parse_calendar(&fixture("calendar.xml")).unwrap();
    assert_eq!(events.len(), 2);
    let holiday = &events[0];
    assert!(holiday.all_day);
    assert_eq!(holiday.subject, "Feriado & recesso");
    assert_eq!(holiday.organizer, "Ana");
    assert_eq!(holiday.location, "");
    assert_eq!(
        (holiday.start.as_str(), holiday.end.as_str()),
        ("2026-12-25T03:00:00Z", "2026-12-26T03:00:00Z")
    );
}

#[test]
fn an_event_serializes_as_the_app_reads_it() {
    let events = soap::parse_calendar(&fixture("calendar.xml")).unwrap();
    let json = serde_json::to_value(&events[0]).unwrap();
    assert_eq!(json["changeKey"], "DwAA-feriado");
    assert_eq!(json["allDay"], true);
}

#[test]
fn an_empty_calendar_view_has_no_events() {
    let xml = fixture("calendar.xml");
    let (start, end) = (xml.find("<t:Items>").unwrap(), xml.find("</t:Items>").unwrap());
    let empty = format!("{}<t:Items/>{}", &xml[..start], &xml[end + "</t:Items>".len()..]);
    assert_eq!(soap::parse_calendar(&empty).unwrap(), Vec::<Event>::new());
}

#[test]
fn a_refused_calendar_view_reports_the_server_message() {
    let error = soap::parse_calendar(&fixture("calendar-refused.xml")).unwrap_err();
    assert!(matches!(error, Error::Server(ref m) if m == "The specified folder could not be found in the store."));
}

#[test]
fn a_soap_fault_on_the_calendar_reports_its_fault_string() {
    let error = soap::parse_calendar(&fixture("fault.xml")).unwrap_err();
    assert!(matches!(error, Error::Server(ref m) if m == "The request failed schema validation."));
}

#[test]
fn a_new_event_is_saved_in_the_calendar_without_inviting_anyone() {
    let xml = soap::create_event(&meeting());
    let doc = Document::parse(&xml).unwrap();
    let create = element(&doc, MESSAGES, "CreateItem");
    assert_eq!(create.attribute("SendMeetingInvitations"), Some("SendToNone"));
    let saved = element(&doc, MESSAGES, "SavedItemFolderId");
    let folder = saved.first_element_child().unwrap();
    assert_eq!(
        (folder.tag_name().name(), folder.attribute("Id")),
        ("DistinguishedFolderId", Some("calendar"))
    );
    assert_eq!(
        element(&doc, TYPES, "CalendarItem").parent().unwrap().tag_name().name(),
        "Items"
    );
    assert!(!xml.contains("RequiredAttendees"));
}

#[test]
fn a_new_event_carries_its_fields_escaped_and_its_times_in_utc() {
    let xml = soap::create_event(&meeting());
    let doc = Document::parse(&xml).unwrap();
    assert_eq!(text(&doc, "Subject"), "Revisão <trimestral> & metas");
    assert_eq!(text(&doc, "Body"), "Trazer os números de <novembro>.");
    assert_eq!(element(&doc, TYPES, "Body").attribute("BodyType"), Some("Text"));
    assert_eq!(text(&doc, "Location"), "Sala \"A\"");
    assert_eq!(text(&doc, "Start"), "2026-12-14T13:00:00Z");
    assert_eq!(text(&doc, "End"), "2026-12-14T14:30:00Z");
    assert_eq!(text(&doc, "IsAllDayEvent"), "false");
    assert!(xml.contains("Revisão &lt;trimestral&gt; &amp; metas"));
}

#[test]
fn a_new_event_lists_its_fields_in_the_schema_order() {
    let xml = soap::create_event(&meeting());
    let doc = Document::parse(&xml).unwrap();
    let order: Vec<&str> = element(&doc, TYPES, "CalendarItem")
        .children()
        .filter(Node::is_element)
        .map(|n| n.tag_name().name())
        .collect();
    assert_eq!(order, ["Subject", "Body", "Start", "End", "IsAllDayEvent", "Location"]);
}

#[test]
fn an_all_day_event_without_a_place_says_so() {
    let event = NewEvent {
        location: String::new(),
        all_day: true,
        start: at(2026, 12, 25, 0, 0),
        end: at(2026, 12, 26, 0, 0),
        ..meeting()
    };
    let xml = soap::create_event(&event);
    let doc = Document::parse(&xml).unwrap();
    assert_eq!(text(&doc, "IsAllDayEvent"), "true");
    assert!(!xml.contains("Location"));
}

#[test]
fn created_event_reply_gives_its_id() {
    assert_eq!(
        soap::parse_created_event(&fixture("event-created.xml")).unwrap(),
        "AAMk-novo"
    );
}

#[test]
fn created_event_reply_without_an_id_is_unexpected() {
    let error = soap::parse_created_event(&fixture("created.xml")).unwrap_err();
    assert!(matches!(error, Error::Xml(_)));
}

#[test]
fn an_event_ending_before_it_starts_is_refused_in_the_app_language() {
    let error = soap::parse_created_event(&fixture("event-refused.xml")).unwrap_err();
    assert!(matches!(error, Error::Server(ref m) if m == "o evento termina antes de começar"));
}

#[test]
fn deleting_an_event_moves_it_to_the_trash_without_telling_attendees() {
    let xml = soap::delete_event("AAMk-a\"b");
    let doc = Document::parse(&xml).unwrap();
    let delete = element(&doc, MESSAGES, "DeleteItem");
    assert_eq!(delete.attribute("DeleteType"), Some("MoveToDeletedItems"));
    assert_eq!(delete.attribute("SendMeetingCancellations"), Some("SendToNone"));
    assert_eq!(element(&doc, TYPES, "ItemId").attribute("Id"), Some("AAMk-a\"b"));
}

#[test]
fn deleted_event_reply_is_success() {
    assert!(soap::parse_done(&fixture("event-deleted.xml"), "DeleteItemResponseMessage").is_ok());
}
