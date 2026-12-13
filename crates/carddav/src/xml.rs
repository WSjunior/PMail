//! Reads a `WebDAV` multistatus answer (RFC 4918, 13): each response's href, its own status and the properties
//! of its propstats that came with a 2xx status. A property under another status is one the server lacks.

use roxmltree::{Document, Node};

use crate::Error;

const DAV: &str = "DAV:";
const CARDDAV: &str = "urn:ietf:params:xml:ns:carddav";

#[derive(Debug, Default)]
pub(crate) struct Multistatus {
    pub entries: Vec<Entry>,
    /// The `sync-token` of a `sync-collection` report.
    pub sync_token: Option<String>,
}

#[derive(Debug, Default)]
pub(crate) struct Entry {
    /// As the server wrote it, maybe relative.
    pub href: String,
    /// The response's own status (404 for a card a sync report says is gone, 507 for a truncated report).
    pub status: Option<u16>,
    pub props: Props,
}

#[derive(Debug, Default)]
pub(crate) struct Props {
    pub etag: Option<String>,
    pub address_data: Option<String>,
    pub addressbook: bool,
    pub collection: bool,
    pub displayname: Option<String>,
    pub principal: Option<String>,
    pub home: Option<String>,
    pub sync_token: Option<String>,
}

pub(crate) fn multistatus(text: &str) -> Result<Multistatus, Error> {
    let doc = Document::parse(text).map_err(|e| Error::Xml(e.to_string()))?;
    let root = doc.root_element();
    if !is(root, DAV, "multistatus") {
        return Err(Error::Xml(format!(
            "esperava multistatus, veio {}",
            root.tag_name().name()
        )));
    }
    let mut out = Multistatus::default();
    for node in root.children().filter(Node::is_element) {
        if is(node, DAV, "sync-token") {
            out.sync_token = Some(text_of(node));
        } else if is(node, DAV, "response") {
            out.entries.push(entry(node));
        }
    }
    Ok(out)
}

/// Whether an error body names the `valid-sync-token` precondition (RFC 6578, 3.2).
pub(crate) fn rejects_sync_token(text: &str) -> bool {
    Document::parse(text).is_ok_and(|doc| doc.root_element().descendants().any(|n| is(n, DAV, "valid-sync-token")))
}

fn entry(response: Node) -> Entry {
    let mut entry = Entry::default();
    for child in response.children().filter(Node::is_element) {
        if is(child, DAV, "href") {
            text_of(child).trim().clone_into(&mut entry.href);
        } else if is(child, DAV, "status") {
            entry.status = status(&text_of(child));
        } else if is(child, DAV, "propstat") {
            let ok = child
                .children()
                .find(|n| is(*n, DAV, "status"))
                .and_then(|s| status(&text_of(s)))
                .is_some_and(|s| (200..300).contains(&s));
            if ok {
                for prop in child.children().filter(|n| is(*n, DAV, "prop")) {
                    read_props(prop, &mut entry.props);
                }
            }
        }
    }
    entry
}

fn read_props(prop: Node, props: &mut Props) {
    for p in prop.children().filter(Node::is_element) {
        let name = p.tag_name();
        match (name.namespace(), name.name()) {
            (Some(DAV), "getetag") => props.etag = Some(text_of(p).trim().to_owned()),
            (Some(CARDDAV), "address-data") => props.address_data = Some(text_of(p)),
            (Some(DAV), "resourcetype") => {
                props.addressbook |= p.children().any(|n| is(n, CARDDAV, "addressbook"));
                props.collection |= p.children().any(|n| is(n, DAV, "collection"));
            }
            (Some(DAV), "displayname") => props.displayname = Some(text_of(p).trim().to_owned()),
            (Some(DAV), "current-user-principal") => props.principal = href_in(p),
            (Some(CARDDAV), "addressbook-home-set") => props.home = href_in(p),
            (Some(DAV), "sync-token") => props.sync_token = Some(text_of(p).trim().to_owned()),
            _ => {}
        }
    }
}

fn href_in(node: Node) -> Option<String> {
    node.children()
        .find(|n| is(*n, DAV, "href"))
        .map(|h| text_of(h).trim().to_owned())
}

/// The code of an `HTTP/1.1 404 Not Found` status line.
fn status(line: &str) -> Option<u16> {
    line.split_whitespace().nth(1)?.parse().ok()
}

fn is(node: Node, namespace: &str, name: &str) -> bool {
    node.is_element() && node.tag_name().namespace() == Some(namespace) && node.tag_name().name() == name
}

/// All the text under `node`, CDATA included.
fn text_of(node: Node) -> String {
    node.descendants()
        .filter(Node::is_text)
        .filter_map(|n| n.text())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_properties_under_a_2xx_propstat_are_read() {
        let ms = multistatus(
            r#"<?xml version="1.0"?>
<D:multistatus xmlns:D="DAV:" xmlns:C="urn:ietf:params:xml:ns:carddav">
  <D:response>
    <D:href>/dav/book/</D:href>
    <D:propstat>
      <D:prop><D:resourcetype><D:collection/><C:addressbook/></D:resourcetype><D:displayname>Contatos</D:displayname></D:prop>
      <D:status>HTTP/1.1 200 OK</D:status>
    </D:propstat>
    <D:propstat>
      <D:prop><D:current-user-principal/></D:prop>
      <D:status>HTTP/1.1 404 Not Found</D:status>
    </D:propstat>
  </D:response>
</D:multistatus>"#,
        )
        .unwrap();
        let entry = &ms.entries[0];
        assert_eq!(entry.href, "/dav/book/");
        assert!(entry.props.addressbook && entry.props.collection);
        assert_eq!(entry.props.displayname.as_deref(), Some("Contatos"));
        assert_eq!(entry.props.principal, None);
    }

    #[test]
    fn a_vcard_in_cdata_is_read_whole_with_xml_line_ends() {
        let ms = multistatus(
            "<multistatus xmlns=\"DAV:\"><response><href>a.vcf</href><propstat><prop>\
             <getetag>\"1\"</getetag><address-data xmlns=\"urn:ietf:params:xml:ns:carddav\">\
             <![CDATA[BEGIN:VCARD\r\nFN:A & B\r\nEND:VCARD\r\n]]></address-data></prop>\
             <status>HTTP/1.1 200 OK</status></propstat></response></multistatus>",
        )
        .unwrap();
        assert_eq!(ms.entries[0].props.etag.as_deref(), Some("\"1\""));
        // XML turns every line end into a bare LF; the vCard reader takes either.
        assert_eq!(
            ms.entries[0].props.address_data.as_deref(),
            Some("BEGIN:VCARD\nFN:A & B\nEND:VCARD\n")
        );
    }

    #[test]
    fn an_answer_that_is_not_a_multistatus_is_an_error() {
        assert!(matches!(multistatus("<html/>"), Err(Error::Xml(_))));
        assert!(matches!(multistatus("not xml"), Err(Error::Xml(_))));
    }

    #[test]
    fn the_valid_sync_token_precondition_is_recognised() {
        assert!(rejects_sync_token(
            r#"<D:error xmlns:D="DAV:"><D:valid-sync-token/></D:error>"#
        ));
        assert!(!rejects_sync_token(
            r#"<D:error xmlns:D="DAV:"><D:number-of-matches-within-limits/></D:error>"#
        ));
        assert!(!rejects_sync_token("{}"));
    }
}
