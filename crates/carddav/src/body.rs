//! The XML bodies of the requests, as Thunderbird sends them.

use pmail_core::html::escape;

/// Asked of each place discovery tries: is it an address book, or who is the signed-in principal.
pub(crate) const PROBE: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<d:propfind xmlns:d="DAV:">
  <d:prop>
    <d:resourcetype/>
    <d:displayname/>
    <d:current-user-principal/>
  </d:prop>
</d:propfind>"#;

/// Asked of the principal: where its address books live.
pub(crate) const HOME_SET: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<d:propfind xmlns:d="DAV:" xmlns:card="urn:ietf:params:xml:ns:carddav">
  <d:prop>
    <card:addressbook-home-set/>
  </d:prop>
</d:propfind>"#;

/// Asked of the home set with `Depth: 1`: its collections and their names.
pub(crate) const BOOKS: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<d:propfind xmlns:d="DAV:">
  <d:prop>
    <d:resourcetype/>
    <d:displayname/>
  </d:prop>
</d:propfind>"#;

/// Asked of the book with `Depth: 0` before a full listing, so no change made during it is missed.
pub(crate) const SYNC_TOKEN: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<d:propfind xmlns:d="DAV:">
  <d:prop>
    <d:sync-token/>
  </d:prop>
</d:propfind>"#;

/// Asked of the book with `Depth: 1`: every card and its etag.
pub(crate) const LISTING: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<d:propfind xmlns:d="DAV:">
  <d:prop>
    <d:resourcetype/>
    <d:getetag/>
  </d:prop>
</d:propfind>"#;

/// The changes since `token` (RFC 6578), with each changed card's etag and vCard.
pub(crate) fn sync_collection(token: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<d:sync-collection xmlns:d="DAV:" xmlns:card="urn:ietf:params:xml:ns:carddav">
  <d:sync-token>{}</d:sync-token>
  <d:sync-level>1</d:sync-level>
  <d:prop>
    <d:getetag/>
    <card:address-data/>
  </d:prop>
</d:sync-collection>"#,
        escape(token)
    )
}

/// The etag and vCard of each card at `paths` (RFC 6352, 8.7).
pub(crate) fn multiget<'a>(paths: impl IntoIterator<Item = &'a str>) -> String {
    let mut hrefs = String::new();
    for path in paths {
        hrefs.push_str("\n  <d:href>");
        hrefs.push_str(&escape(path));
        hrefs.push_str("</d:href>");
    }
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<card:addressbook-multiget xmlns:d="DAV:" xmlns:card="urn:ietf:params:xml:ns:carddav">
  <d:prop>
    <d:getetag/>
    <card:address-data/>
  </d:prop>{hrefs}
</card:addressbook-multiget>"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sync_token_is_escaped_into_the_report() {
        let body = sync_collection("http://example.com/sync/1?a=1&b=<2>");
        assert!(
            body.contains("<d:sync-token>http://example.com/sync/1?a=1&amp;b=&lt;2&gt;</d:sync-token>"),
            "{body}"
        );
        assert!(roxmltree::Document::parse(&body).is_ok());
    }

    #[test]
    fn a_multiget_names_each_path_once() {
        let body = multiget(["/book/a.vcf", "/book/b&c.vcf"]);
        assert!(body.contains("<d:href>/book/a.vcf</d:href>"), "{body}");
        assert!(body.contains("<d:href>/book/b&amp;c.vcf</d:href>"), "{body}");
        assert!(roxmltree::Document::parse(&body).is_ok());
    }
}
