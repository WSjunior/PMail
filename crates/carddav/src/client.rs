//! The `CardDAV` conversations: discovery, sync and write-back.

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, RandomState};

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use pmail_core::vcard::{self, Version};
use pmail_core::{Contact, ContactBatch, ContactChange, RemoteContact};
use url::Url;

use crate::http::{Request, Response, Transport, Ureq};
use crate::xml::{self, Multistatus};
use crate::{Auth, BookInfo, Error, GOOGLE_HOST, body};

/// Hrefs per `addressbook-multiget`, Thunderbird's `carddav.multiget.batchSize`.
const BATCH: usize = 500;

/// Redirects followed for one request, at most.
const REDIRECTS: usize = 5;

const XML: &str = "application/xml; charset=utf-8";

/// A signed-in `CardDAV` client.
pub struct Client {
    http: Box<dyn Transport>,
    auth: Auth,
}

/// Whether a request reads or writes: a 403 on a read means the sign-in lacks access, on a write a read-only book.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Read,
    Write,
}

impl Client {
    #[must_use]
    pub fn new(auth: Auth) -> Self {
        Self::with_transport(auth, Box::new(Ureq::new()))
    }

    pub(crate) fn with_transport(auth: Auth, http: Box<dyn Transport>) -> Self {
        Self { http, auth }
    }

    /// The address books under `base`: an address book's own URL, or any URL on the server, found through
    /// `/.well-known/carddav`, the signed-in principal and its `addressbook-home-set` (RFC 6764, RFC 6352).
    ///
    /// # Errors
    /// [`Error::Auth`] or [`Error::Scope`] when the server refuses the sign-in, [`Error::NoBooks`] when nothing
    /// is found.
    pub fn discover(&self, base: &str) -> Result<Vec<BookInfo>, Error> {
        let base = parse_url(base)?;
        let mut candidates = Vec::new();
        if base.path() != "/" {
            candidates.push(base.clone());
        }
        candidates.push(join(&base, "/.well-known/carddav")?);
        candidates.push(join(&base, "/")?);
        let mut found = None;
        for candidate in candidates {
            if let Some(answer) = self.probe(&candidate)? {
                found = Some(answer);
                break;
            }
        }
        let (mut url, mut answer) = found.ok_or(Error::NoBooks)?;
        if !answer.entries.iter().any(|e| e.props.addressbook) {
            let principal = answer
                .entries
                .iter()
                .find_map(|e| e.props.principal.clone())
                .ok_or(Error::NoBooks)?;
            let principal = join(&url, &principal)?;
            let (at, reply) = self.request("PROPFIND", &principal, Some("0"), &[], body::HOME_SET, Kind::Read)?;
            let home = multistatus(&reply)?
                .entries
                .into_iter()
                .find_map(|e| e.props.home)
                .ok_or(Error::NoBooks)?;
            let home = join(&at, &home)?;
            let (at, reply) = self.request("PROPFIND", &home, Some("1"), &[], body::BOOKS, Kind::Read)?;
            (url, answer) = (at, multistatus(&reply)?);
        }
        let mut books: Vec<BookInfo> = Vec::new();
        for entry in answer.entries.into_iter().filter(|e| e.props.addressbook) {
            let book = join(&url, &entry.href)?;
            let name = entry.props.displayname.filter(|n| !n.is_empty()).unwrap_or_else(|| {
                book.path_segments()
                    .and_then(|mut s| s.rfind(|p| !p.is_empty()))
                    .unwrap_or_default()
                    .to_owned()
            });
            if !books.iter().any(|b| b.url == book.as_str()) {
                books.push(BookInfo { url: book.into(), name });
            }
        }
        if books.is_empty() {
            Err(Error::NoBooks)
        } else {
            Ok(books)
        }
    }

    /// One place discovery tries: its answer when it names an address book or the principal. A sign-in refused
    /// ends discovery; any other failure moves on to the next place.
    fn probe(&self, url: &Url) -> Result<Option<(Url, Multistatus)>, Error> {
        let (at, reply) = match self.request("PROPFIND", url, Some("0"), &[], body::PROBE, Kind::Read) {
            Ok(answer) => answer,
            Err(e @ (Error::Auth | Error::Scope | Error::Token(_))) => return Err(e),
            Err(_) => return Ok(None),
        };
        let useful = xml::multistatus(&reply.body).ok().filter(|m| {
            m.entries
                .iter()
                .any(|e| e.props.addressbook || e.props.principal.is_some())
        });
        Ok(useful.map(|m| (at, m)))
    }

    /// One sync step. `known` = the hrefs and etags the caller holds, used only for the full-listing fallback.
    ///
    /// With a token it asks for the changes since (RFC 6578); without one, or when the server refuses it, it lists
    /// the whole book and compares it with `known`. Changed cards the answer leaves out are fetched by
    /// `addressbook-multiget`, [`BATCH`] at a time.
    ///
    /// # Errors
    /// [`Error::Auth`] or [`Error::Scope`] when the server refuses the sign-in, or the network or server error.
    pub fn sync(&self, book: &str, token: Option<&str>, known: &[(String, String)]) -> Result<ContactBatch, Error> {
        let book = parse_url(book)?;
        if let Some(token) = token.filter(|t| !t.is_empty())
            && let Some(batch) = self.changes_since(&book, token)?
        {
            return Ok(batch);
        }
        self.full_listing(&book, known)
    }

    /// The `sync-collection` report, or `None` when the server no longer takes `token`.
    fn changes_since(&self, book: &Url, token: &str) -> Result<Option<ContactBatch>, Error> {
        // RFC 6578 wants Depth 0; Google answers only Depth 1, which Thunderbird sends to every server.
        let depth = if book.host_str() == Some(GOOGLE_HOST) { "1" } else { "0" };
        let request = self.build("REPORT", book, Some(depth), &[], &body::sync_collection(token), XML)?;
        let (at, reply) = self.send(request)?;
        if insufficient_scope(&reply) {
            return Err(Error::Scope);
        }
        // The refusal's status is not specified: 400, 403, 409 and 412 are all in use, with or without a body.
        if matches!(reply.status, 400 | 403 | 409 | 412) || xml::rejects_sync_token(&reply.body) {
            return Ok(None);
        }
        let answer = multistatus(&checked(reply, Kind::Read)?)?;
        let mut batch = ContactBatch {
            state: answer.sync_token.unwrap_or_default(),
            ..ContactBatch::default()
        };
        let mut fetch = Vec::new();
        for entry in answer.entries {
            let href = join(&at, &entry.href)?;
            if same_place(&href, book) {
                batch.more |= entry.status == Some(507);
                continue;
            }
            if entry.status == Some(404) {
                batch.changes.push(ContactChange::Remove(href.into()));
                continue;
            }
            let Some(etag) = entry.props.etag else { continue };
            match entry.props.address_data {
                Some(text) => batch.changes.extend(upsert(href, etag, &text)),
                None => fetch.push(href),
            }
        }
        batch.changes.extend(self.multiget(book, &fetch)?);
        Ok(Some(batch))
    }

    /// Every card's etag compared with `known`: the missing ones removed, the new and changed ones fetched. The
    /// book's sync token is read first, so a change made while listing comes with the next sync.
    fn full_listing(&self, book: &Url, known: &[(String, String)]) -> Result<ContactBatch, Error> {
        let (_, reply) = self.request("PROPFIND", book, Some("0"), &[], body::SYNC_TOKEN, Kind::Read)?;
        let state = multistatus(&reply)?
            .entries
            .into_iter()
            .find_map(|e| e.props.sync_token)
            .unwrap_or_default();
        let (at, reply) = self.request("PROPFIND", book, Some("1"), &[], body::LISTING, Kind::Read)?;
        let etags: HashMap<&str, &str> = known.iter().map(|(h, e)| (h.as_str(), e.as_str())).collect();
        let mut seen = HashSet::new();
        let mut fetch = Vec::new();
        for entry in multistatus(&reply)?.entries {
            if entry.props.collection || entry.status.is_some() {
                continue;
            }
            let href = join(&at, &entry.href)?;
            if same_place(&href, book) {
                continue;
            }
            seen.insert(href.to_string());
            let unchanged = entry
                .props
                .etag
                .as_deref()
                .is_some_and(|etag| etags.get(href.as_str()) == Some(&etag));
            if !unchanged {
                fetch.push(href);
            }
        }
        let mut changes: Vec<ContactChange> = known
            .iter()
            .filter(|(href, _)| seen.insert(href.clone()))
            .map(|(href, _)| ContactChange::Remove(href.clone()))
            .collect();
        changes.extend(self.multiget(book, &fetch)?);
        Ok(ContactBatch {
            changes,
            state,
            more: false,
        })
    }

    /// The cards at `hrefs`, by `addressbook-multiget` on `book`, [`BATCH`] at a time. A card gone meanwhile is
    /// left out.
    fn multiget(&self, book: &Url, hrefs: &[Url]) -> Result<Vec<ContactChange>, Error> {
        let mut changes = Vec::new();
        for chunk in hrefs.chunks(BATCH) {
            let body = body::multiget(chunk.iter().map(Url::path));
            let (at, reply) = self.request("REPORT", book, Some("1"), &[], &body, Kind::Read)?;
            for entry in multistatus(&reply)?.entries {
                if let (Some(etag), Some(text)) = (entry.props.etag, entry.props.address_data) {
                    changes.extend(upsert(join(&at, &entry.href)?, etag, &text));
                }
            }
        }
        Ok(changes)
    }

    /// Writes `contact`: a new card in `book` when `href` is `None`, else over the card at `href`. Answers the
    /// card's href and etag as the server keeps them (the etag may be empty).
    ///
    /// A new card is sent with `If-None-Match: *` and a changed one with `If-Match` and its etag, so a card
    /// changed elsewhere is not overwritten. Google moves a new card without saying where; as Thunderbird does, a
    /// multiget at the address written finds it.
    ///
    /// # Errors
    /// [`Error::Conflict`] when the card changed on the server since `etag`, or a new one's name is taken.
    pub fn put(
        &self,
        book: &str,
        contact: &Contact,
        href: Option<&str>,
        etag: Option<&str>,
        version: Version,
    ) -> Result<(String, String), Error> {
        let book = parse_url(book)?;
        let mut contact = contact.clone();
        if contact.uid.trim().is_empty() {
            contact.uid = new_uid();
        }
        let (url, condition) = match href {
            Some(href) => (join(&book, href)?, etag.map(|e| ("If-Match", quoted(e)))),
            None => (
                join(&book, &format!("{}.vcf", file_name(&contact.uid)))?,
                Some(("If-None-Match", "*".to_owned())),
            ),
        };
        let conditions: Vec<_> = condition.into_iter().collect();
        let card = vcard::render(&contact, version);
        let request = self.build("PUT", &url, None, &conditions, &card, "text/vcard; charset=utf-8")?;
        let (at, reply) = self.send(request)?;
        let written = checked(reply, Kind::Write)?;
        let sent_etag = written.header("etag").unwrap_or_default().to_owned();
        // The card is written; a failed look-up only leaves its href and etag to the next sync.
        let found = self.multiget(&book, std::slice::from_ref(&at)).unwrap_or_default();
        Ok(found
            .into_iter()
            .find_map(|change| match change {
                ContactChange::Upsert(remote) => Some((remote.id, remote.etag)),
                ContactChange::Remove(_) => None,
            })
            .unwrap_or_else(|| (at.into(), sent_etag)))
    }

    /// Deletes the card at `href`; one already gone is no error.
    ///
    /// # Errors
    /// [`Error::Conflict`] when the card changed on the server since `etag`.
    pub fn delete(&self, href: &str, etag: Option<&str>) -> Result<(), Error> {
        let url = parse_url(href)?;
        let conditions: Vec<_> = etag.map(|e| ("If-Match", quoted(e))).into_iter().collect();
        let request = self.build("DELETE", &url, None, &conditions, "", XML)?;
        let (_, reply) = self.send(request)?;
        if matches!(reply.status, 404 | 410) {
            return Ok(());
        }
        checked(reply, Kind::Write).map(|_| ())
    }

    /// Sends one request and answers the final URL and the reply, refused with the error its status means.
    fn request(
        &self,
        method: &'static str,
        url: &Url,
        depth: Option<&str>,
        headers: &[(&'static str, String)],
        body: &str,
        kind: Kind,
    ) -> Result<(Url, Response), Error> {
        let request = self.build(method, url, depth, headers, body, XML)?;
        let (at, reply) = self.send(request)?;
        Ok((at, checked(reply, kind)?))
    }

    fn build(
        &self,
        method: &'static str,
        url: &Url,
        depth: Option<&str>,
        extra: &[(&'static str, String)],
        body: &str,
        content_type: &str,
    ) -> Result<Request, Error> {
        let mut headers = vec![("Authorization", self.authorization()?)];
        if let Some(depth) = depth {
            headers.push(("Depth", depth.to_owned()));
        }
        if !body.is_empty() {
            headers.push(("Content-Type", content_type.to_owned()));
        }
        headers.extend(extra.iter().cloned());
        Ok(Request {
            method,
            url: url.to_string(),
            headers,
            body: body.to_owned(),
        })
    }

    fn authorization(&self) -> Result<String, Error> {
        match &self.auth {
            Auth::Bearer(token) => Ok(format!("Bearer {}", token().map_err(Error::Token)?)),
            Auth::Basic { user, password } => Ok(format!(
                "Basic {}",
                BASE64_STANDARD.encode(format!("{user}:{password}"))
            )),
        }
    }

    /// Sends `request`, following redirects with the same method and body (a well-known URL usually moves); the
    /// credentials go only to the host they were given for.
    fn send(&self, mut request: Request) -> Result<(Url, Response), Error> {
        let origin = parse_url(&request.url)?;
        for _ in 0..=REDIRECTS {
            let reply = self.http.send(&request)?;
            let at = parse_url(&request.url)?;
            let location = reply
                .header("location")
                .filter(|_| matches!(reply.status, 301 | 302 | 303 | 307 | 308));
            let Some(location) = location else {
                return Ok((at, reply));
            };
            let next = join(&at, location)?;
            if next.origin() != origin.origin() {
                request.headers.retain(|(name, _)| *name != "Authorization");
            }
            request.url = next.into();
        }
        Err(Error::Network("redirecionamentos demais".into()))
    }
}

/// The reply when its status is a success, else the error the status means.
fn checked(reply: Response, kind: Kind) -> Result<Response, Error> {
    if (200..300).contains(&reply.status) {
        return Ok(reply);
    }
    if insufficient_scope(&reply) {
        return Err(Error::Scope);
    }
    Err(match (reply.status, kind) {
        (401, _) | (403, Kind::Read) => Error::Auth,
        (403, Kind::Write) => Error::Forbidden,
        (412, _) => Error::Conflict,
        (status, _) => Error::Status(status),
    })
}

/// Google's refusal of a token granted without the `CardDAV` scope: a 403 whose JSON says the scopes are
/// insufficient, or a `WWW-Authenticate` naming `insufficient_scope` (RFC 6750).
fn insufficient_scope(reply: &Response) -> bool {
    matches!(reply.status, 401 | 403)
        && (reply.body.to_ascii_lowercase().contains("insufficient")
            || reply
                .header("www-authenticate")
                .is_some_and(|h| h.contains("insufficient_scope")))
}

fn multistatus(reply: &Response) -> Result<Multistatus, Error> {
    if reply.status != 207 {
        return Err(Error::Status(reply.status));
    }
    xml::multistatus(&reply.body)
}

fn upsert(href: Url, etag: String, text: &str) -> Option<ContactChange> {
    let contact = vcard::parse(text)?;
    Some(ContactChange::Upsert(RemoteContact {
        id: href.into(),
        etag,
        contact,
    }))
}

fn parse_url(text: &str) -> Result<Url, Error> {
    Url::parse(text).map_err(|_| Error::Url(text.to_owned()))
}

fn join(base: &Url, href: &str) -> Result<Url, Error> {
    base.join(href).map_err(|_| Error::Url(href.to_owned()))
}

/// Whether two URLs name the same collection, with or without the final slash.
fn same_place(a: &Url, b: &Url) -> bool {
    a.origin() == b.origin() && a.path().trim_end_matches('/') == b.path().trim_end_matches('/')
}

/// An etag as `If-Match` takes it: quoted, as some servers send it bare.
fn quoted(etag: &str) -> String {
    if etag.starts_with('"') || etag.starts_with("W/") {
        etag.to_owned()
    } else {
        format!("\"{etag}\"")
    }
}

/// A new card's file name from its UID, keeping only what a path takes as is.
fn file_name(uid: &str) -> String {
    uid.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "-_.@".contains(c) {
                c
            } else {
                '-'
            }
        })
        .collect()
}

/// A random version 4 UUID, for a new card that has no UID.
fn new_uid() -> String {
    let bits = (u128::from(RandomState::new().hash_one(0u8)) << 64) | u128::from(RandomState::new().hash_one(1u8));
    let bits = (bits & !(0xf << 76) | (0x4 << 76)) & !(0x3 << 62) | (0x2 << 62);
    let hex = format!("{bits:032x}");
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    use pmail_core::{ContactChange, RemoteContact};

    use super::*;
    use crate::http::{Request, Response};
    use crate::{GOOGLE_SCOPE, google_book};

    const BOOK: &str = "https://dav.example.com/dav/book/";

    /// Answers each request with the next scripted reply and keeps the requests.
    struct Fake {
        replies: Mutex<VecDeque<Response>>,
        seen: Arc<Mutex<Vec<Request>>>,
    }

    impl Transport for Fake {
        fn send(&self, request: &Request) -> Result<Response, Error> {
            self.seen.lock().unwrap().push(request.clone());
            Ok(self
                .replies
                .lock()
                .unwrap()
                .pop_front()
                .expect("a request nobody scripted"))
        }
    }

    fn scripted_with(auth: Auth, replies: Vec<Response>) -> (Client, Arc<Mutex<Vec<Request>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let fake = Fake {
            replies: Mutex::new(replies.into()),
            seen: Arc::clone(&seen),
        };
        (Client::with_transport(auth, Box::new(fake)), seen)
    }

    fn scripted(replies: Vec<Response>) -> (Client, Arc<Mutex<Vec<Request>>>) {
        let auth = Auth::Basic {
            user: "ana".into(),
            password: "senha".into(),
        };
        scripted_with(auth, replies)
    }

    fn reply(status: u16, body: &str) -> Response {
        Response {
            status,
            headers: Vec::new(),
            body: body.into(),
        }
    }

    fn with_header(mut response: Response, name: &str, value: &str) -> Response {
        response.headers.push((name.into(), value.into()));
        response
    }

    fn multistatus(responses: &str) -> Response {
        reply(
            207,
            &format!(
                r#"<?xml version="1.0" encoding="utf-8"?>
<d:multistatus xmlns:d="DAV:" xmlns:card="urn:ietf:params:xml:ns:carddav">{responses}</d:multistatus>"#
            ),
        )
    }

    fn ok_props(href: &str, props: &str) -> String {
        format!(
            "<d:response><d:href>{href}</d:href><d:propstat><d:prop>{props}</d:prop>\
             <d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"
        )
    }

    fn card_props(href: &str, etag: &str, name: &str) -> String {
        let vcard = format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{name}\r\nFN:{name}\r\nEND:VCARD\r\n");
        ok_props(
            href,
            &format!("<d:getetag>{etag}</d:getetag><card:address-data>{vcard}</card:address-data>"),
        )
    }

    fn upsert(id: &str, etag: &str, name: &str) -> ContactChange {
        ContactChange::Upsert(RemoteContact {
            id: id.into(),
            etag: etag.into(),
            contact: Contact {
                uid: name.into(),
                name: name.into(),
                ..Contact::default()
            },
        })
    }

    fn requests(seen: &Arc<Mutex<Vec<Request>>>) -> Vec<Request> {
        seen.lock().unwrap().clone()
    }

    fn hrefs_in(body: &str) -> usize {
        body.matches("<d:href>").count()
    }

    #[test]
    fn discovery_follows_well_known_the_principal_and_the_home_set_to_the_books() {
        let (client, seen) = scripted(vec![
            with_header(reply(301, ""), "location", "/dav/"),
            multistatus(&ok_props(
                "/dav/",
                "<d:current-user-principal><d:href>/dav/principals/ana/</d:href></d:current-user-principal>",
            )),
            multistatus(&ok_props(
                "/dav/principals/ana/",
                "<card:addressbook-home-set><d:href>/dav/addressbooks/ana/</d:href></card:addressbook-home-set>",
            )),
            multistatus(
                &[
                    ok_props(
                        "/dav/addressbooks/ana/",
                        "<d:resourcetype><d:collection/></d:resourcetype>",
                    ),
                    ok_props(
                        "/dav/addressbooks/ana/contatos/",
                        "<d:resourcetype><d:collection/><card:addressbook/></d:resourcetype>\
                         <d:displayname>Contatos</d:displayname>",
                    ),
                    ok_props(
                        "trabalho/",
                        "<d:resourcetype><d:collection/><card:addressbook/></d:resourcetype>",
                    ),
                    ok_props(
                        "/dav/addressbooks/ana/agenda/",
                        "<d:resourcetype><d:collection/></d:resourcetype>",
                    ),
                ]
                .concat(),
            ),
        ]);
        let books = client.discover("https://dav.example.com").unwrap();
        assert_eq!(
            books,
            [
                BookInfo {
                    url: "https://dav.example.com/dav/addressbooks/ana/contatos/".into(),
                    name: "Contatos".into()
                },
                BookInfo {
                    url: "https://dav.example.com/dav/addressbooks/ana/trabalho/".into(),
                    name: "trabalho".into()
                },
            ]
        );
        let sent = requests(&seen);
        let summary: Vec<_> = sent
            .iter()
            .map(|r| (r.method, r.url.as_str(), r.header("Depth")))
            .collect();
        assert_eq!(
            summary,
            [
                ("PROPFIND", "https://dav.example.com/.well-known/carddav", Some("0")),
                ("PROPFIND", "https://dav.example.com/dav/", Some("0")),
                ("PROPFIND", "https://dav.example.com/dav/principals/ana/", Some("0")),
                ("PROPFIND", "https://dav.example.com/dav/addressbooks/ana/", Some("1")),
            ]
        );
        assert!(sent[2].body.contains("addressbook-home-set"));
        assert_eq!(sent[0].header("Authorization"), Some("Basic YW5hOnNlbmhh"));
    }

    #[test]
    fn discovery_of_an_address_book_url_answers_that_book() {
        let token = Auth::Bearer(Arc::new(|| Ok("tok".to_owned())));
        let book = google_book("ana@example.com");
        let (client, seen) = scripted_with(
            token,
            vec![multistatus(&ok_props(
                "/carddav/v1/principals/ana@example.com/lists/default/",
                "<d:resourcetype><d:collection/><card:addressbook/></d:resourcetype>\
                 <d:displayname>Address Book</d:displayname>",
            ))],
        );
        let books = client.discover(&book).unwrap();
        assert_eq!(
            books,
            [BookInfo {
                url: book.clone(),
                name: "Address Book".into()
            }]
        );
        let sent = requests(&seen);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].url, book);
        assert_eq!(sent[0].header("Authorization"), Some("Bearer tok"));
    }

    #[test]
    fn discovery_without_any_book_is_no_books() {
        let (client, _) = scripted(vec![reply(404, ""), reply(404, "")]);
        assert!(matches!(
            client.discover("https://dav.example.com/"),
            Err(Error::NoBooks)
        ));
    }

    #[test]
    fn a_refused_sign_in_during_discovery_is_an_auth_error() {
        let (client, _) = scripted(vec![reply(401, "")]);
        assert!(matches!(client.discover("https://dav.example.com/"), Err(Error::Auth)));
    }

    #[test]
    fn a_failing_token_callback_is_a_token_error() {
        let auth = Auth::Bearer(Arc::new(|| Err("sem rede".to_owned())));
        let (client, seen) = scripted_with(auth, vec![]);
        assert!(matches!(client.discover(BOOK), Err(Error::Token(e)) if e == "sem rede"));
        assert_eq!(requests(&seen).len(), 0);
    }

    #[test]
    fn a_sync_report_brings_changes_deletions_and_the_new_token() {
        let (client, seen) = scripted(vec![
            multistatus(
                &[
                    card_props("/dav/book/a.vcf", "\"2\"", "Ana"),
                    "<d:response><d:href>/dav/book/b.vcf</d:href><d:status>HTTP/1.1 404 Not Found</d:status></d:response>"
                        .to_owned(),
                    ok_props("c.vcf", "<d:getetag>\"7\"</d:getetag>"),
                    "<d:sync-token>http://example.com/ns/sync/43</d:sync-token>".to_owned(),
                ]
                .concat(),
            ),
            multistatus(&card_props("/dav/book/c.vcf", "\"7\"", "Caio")),
        ]);
        let batch = client.sync(BOOK, Some("http://example.com/ns/sync/42"), &[]).unwrap();
        assert_eq!(
            batch.changes,
            [
                upsert("https://dav.example.com/dav/book/a.vcf", "\"2\"", "Ana"),
                ContactChange::Remove("https://dav.example.com/dav/book/b.vcf".into()),
                upsert("https://dav.example.com/dav/book/c.vcf", "\"7\"", "Caio"),
            ]
        );
        assert_eq!(batch.state, "http://example.com/ns/sync/43");
        assert!(!batch.more);
        let sent = requests(&seen);
        assert_eq!(
            (sent[0].method, sent[0].url.as_str(), sent[0].header("Depth")),
            ("REPORT", BOOK, Some("0"))
        );
        assert!(
            sent[0]
                .body
                .contains("<d:sync-token>http://example.com/ns/sync/42</d:sync-token>")
        );
        assert_eq!(sent[1].method, "REPORT");
        assert!(sent[1].body.contains("addressbook-multiget"));
        assert!(sent[1].body.contains("<d:href>/dav/book/c.vcf</d:href>"));
    }

    #[test]
    fn a_truncated_sync_report_says_more_changes_wait() {
        let (client, _) = scripted(vec![multistatus(
            &[
                card_props("/dav/book/a.vcf", "\"2\"", "Ana"),
                "<d:response><d:href>/dav/book/</d:href><d:status>HTTP/1.1 507 Insufficient Storage</d:status>\
                 </d:response><d:sync-token>t2</d:sync-token>"
                    .to_owned(),
            ]
            .concat(),
        )]);
        let batch = client.sync(BOOK, Some("t1"), &[]).unwrap();
        assert_eq!(batch.changes.len(), 1);
        assert_eq!(batch.state, "t2");
        assert!(batch.more);
    }

    #[test]
    fn google_gets_its_sync_report_with_depth_1() {
        let book = google_book("ana@example.com");
        let (client, seen) = scripted(vec![multistatus("<d:sync-token>t2</d:sync-token>")]);
        client.sync(&book, Some("t1"), &[]).unwrap();
        assert_eq!(requests(&seen)[0].header("Depth"), Some("1"));
    }

    fn full_listing_replies(listing: &str) -> Vec<Response> {
        vec![
            multistatus(&ok_props(BOOK, "<d:sync-token>t-new</d:sync-token>")),
            multistatus(
                &[
                    ok_props(BOOK, "<d:resourcetype><d:collection/></d:resourcetype>"),
                    listing.to_owned(),
                ]
                .concat(),
            ),
        ]
    }

    #[test]
    fn a_rejected_sync_token_falls_back_to_a_full_listing() {
        let refusals = [
            reply(400, ""),
            reply(409, ""),
            reply(
                403,
                r#"<?xml version="1.0"?><d:error xmlns:d="DAV:"><d:valid-sync-token/></d:error>"#,
            ),
        ];
        for refusal in refusals {
            let status = refusal.status;
            let mut replies = vec![refusal];
            replies.extend(full_listing_replies(""));
            let (client, seen) = scripted(replies);
            let batch = client.sync(BOOK, Some("old"), &[]).unwrap();
            assert_eq!(batch.state, "t-new", "HTTP {status}");
            let sent = requests(&seen);
            assert_eq!(sent.len(), 3, "HTTP {status}");
            assert_eq!((sent[1].method, sent[1].header("Depth")), ("PROPFIND", Some("0")));
            assert_eq!((sent[2].method, sent[2].header("Depth")), ("PROPFIND", Some("1")));
            assert!(sent[2].body.contains("getetag"));
        }
    }

    #[test]
    fn a_full_listing_fetches_new_and_changed_cards_and_removes_the_missing_ones() {
        let listing = [
            ok_props("/dav/book/a.vcf", "<d:getetag>\"1\"</d:getetag>"),
            ok_props("b.vcf", "<d:getetag>\"5\"</d:getetag>"),
            ok_props("/dav/book/d.vcf", "<d:getetag>\"1\"</d:getetag>"),
        ]
        .concat();
        let mut replies = full_listing_replies(&listing);
        replies.push(multistatus(
            &[
                card_props("/dav/book/b.vcf", "\"5\"", "Bia"),
                card_props("/dav/book/d.vcf", "\"1\"", "Davi"),
            ]
            .concat(),
        ));
        let (client, seen) = scripted(replies);
        let known = [
            ("https://dav.example.com/dav/book/a.vcf".to_owned(), "\"1\"".to_owned()),
            ("https://dav.example.com/dav/book/b.vcf".to_owned(), "\"4\"".to_owned()),
            (
                "https://dav.example.com/dav/book/gone.vcf".to_owned(),
                "\"9\"".to_owned(),
            ),
        ];
        let batch = client.sync(BOOK, None, &known).unwrap();
        assert_eq!(
            batch.changes,
            [
                ContactChange::Remove("https://dav.example.com/dav/book/gone.vcf".into()),
                upsert("https://dav.example.com/dav/book/b.vcf", "\"5\"", "Bia"),
                upsert("https://dav.example.com/dav/book/d.vcf", "\"1\"", "Davi"),
            ]
        );
        assert_eq!(batch.state, "t-new");
        let multiget = &requests(&seen)[2].body;
        assert_eq!(hrefs_in(multiget), 2);
        assert!(!multiget.contains("a.vcf"));
    }

    #[test]
    fn cards_are_fetched_in_batches_of_500() {
        let listing: String = (0..1001)
            .map(|i| ok_props(&format!("/dav/book/{i}.vcf"), "<d:getetag>\"1\"</d:getetag>"))
            .collect();
        let mut replies = full_listing_replies(&listing);
        replies.extend([multistatus(""), multistatus(""), multistatus("")]);
        let (client, seen) = scripted(replies);
        client.sync(BOOK, None, &[]).unwrap();
        let sizes: Vec<_> = requests(&seen)[2..].iter().map(|r| hrefs_in(&r.body)).collect();
        assert_eq!(sizes, [500, 500, 1]);
    }

    #[test]
    fn a_refused_sign_in_during_sync_is_an_auth_error() {
        let (client, _) = scripted(vec![reply(401, "")]);
        assert!(matches!(client.sync(BOOK, Some("t"), &[]), Err(Error::Auth)));
    }

    #[test]
    fn googles_insufficient_scope_is_a_scope_error() {
        let body = r#"{"error": {"code": 403, "message": "Request had insufficient authentication scopes.",
            "status": "PERMISSION_DENIED", "details": [{"reason": "ACCESS_TOKEN_SCOPE_INSUFFICIENT"}]}}"#;
        let book = google_book("ana@example.com");
        for token in [Some("t"), None] {
            let (client, _) = scripted(vec![reply(403, body)]);
            assert!(matches!(client.sync(&book, token, &[]), Err(Error::Scope)), "{token:?}");
        }
        let (client, _) = scripted(vec![reply(403, body)]);
        assert!(matches!(client.discover(&book), Err(Error::Scope)));
        assert!(GOOGLE_SCOPE.ends_with("/auth/carddav"));
    }

    fn sample() -> Contact {
        Contact {
            uid: "uid-1".into(),
            name: "Ana Souza".into(),
            emails: vec!["ana@example.com".into()],
            ..Contact::default()
        }
    }

    #[test]
    fn a_new_card_is_put_with_if_none_match_and_found_where_the_server_moved_it() {
        let (client, seen) = scripted(vec![
            with_header(reply(201, ""), "etag", "\"e1\""),
            multistatus(&card_props("/dav/book/moved.vcf", "\"e2\"", "uid-1")),
        ]);
        let (href, etag) = client.put(BOOK, &sample(), None, None, Version::V3).unwrap();
        assert_eq!(href, "https://dav.example.com/dav/book/moved.vcf");
        assert_eq!(etag, "\"e2\"");
        let sent = requests(&seen);
        assert_eq!(
            (sent[0].method, sent[0].url.as_str()),
            ("PUT", "https://dav.example.com/dav/book/uid-1.vcf")
        );
        assert_eq!(sent[0].header("If-None-Match"), Some("*"));
        assert_eq!(sent[0].header("If-Match"), None);
        assert!(sent[0].header("Content-Type").unwrap().starts_with("text/vcard"));
        assert!(sent[0].body.starts_with("BEGIN:VCARD\r\nVERSION:3.0\r\n"));
        assert!(sent[1].body.contains("<d:href>/dav/book/uid-1.vcf</d:href>"));
    }

    #[test]
    fn a_new_card_without_a_uid_gets_one() {
        let (client, seen) = scripted(vec![reply(201, ""), multistatus("")]);
        let contact = Contact {
            uid: String::new(),
            ..sample()
        };
        let (href, etag) = client.put(BOOK, &contact, None, None, Version::V4).unwrap();
        let sent = requests(&seen);
        let uid = sent[0]
            .body
            .lines()
            .find_map(|l| l.strip_prefix("UID:"))
            .unwrap()
            .trim()
            .to_owned();
        assert_ne!(uid, "");
        assert_eq!(href, format!("{BOOK}{uid}.vcf"));
        assert_eq!(etag, "");
    }

    #[test]
    fn an_update_sends_if_match_and_answers_the_etag_header_when_the_card_is_not_found_again() {
        let (client, seen) = scripted(vec![with_header(reply(204, ""), "etag", "\"e3\""), multistatus("")]);
        let href = "https://dav.example.com/dav/book/a.vcf";
        let (got, etag) = client
            .put(BOOK, &sample(), Some(href), Some("\"e2\""), Version::V4)
            .unwrap();
        assert_eq!((got.as_str(), etag.as_str()), (href, "\"e3\""));
        let sent = requests(&seen);
        assert_eq!((sent[0].method, sent[0].url.as_str()), ("PUT", href));
        assert_eq!(sent[0].header("If-Match"), Some("\"e2\""));
        assert_eq!(sent[0].header("If-None-Match"), None);
    }

    #[test]
    fn a_card_changed_on_the_server_is_a_conflict() {
        let (client, _) = scripted(vec![reply(412, "")]);
        let put = client.put(BOOK, &sample(), Some("a.vcf"), Some("\"e2\""), Version::V4);
        assert!(matches!(put, Err(Error::Conflict)));
        let (client, _) = scripted(vec![reply(412, "")]);
        assert!(matches!(
            client.delete(&format!("{BOOK}a.vcf"), Some("\"e2\"")),
            Err(Error::Conflict)
        ));
    }

    #[test]
    fn a_read_only_book_refuses_writes_as_forbidden() {
        let (client, _) = scripted(vec![reply(403, "")]);
        let put = client.put(BOOK, &sample(), None, None, Version::V4);
        assert!(matches!(put, Err(Error::Forbidden)));
    }

    #[test]
    fn a_delete_sends_if_match_and_a_card_already_gone_is_no_error() {
        let (client, seen) = scripted(vec![reply(204, ""), reply(404, "")]);
        let href = format!("{BOOK}a.vcf");
        client.delete(&href, Some("\"e2\"")).unwrap();
        client.delete(&href, None).unwrap();
        let sent = requests(&seen);
        assert_eq!((sent[0].method, sent[0].url.as_str()), ("DELETE", href.as_str()));
        assert_eq!(sent[0].header("If-Match"), Some("\"e2\""));
        assert_eq!(sent[1].header("If-Match"), None);
    }
}
