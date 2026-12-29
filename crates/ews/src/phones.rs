//! The contacts' phone numbers by label, and taking out the ones a contact has twice. Only the label's field is
//! deleted, so the server keeps everything else of the contact as it is.

use pmail_core::phone::key;
use pmail_core::{ContactPhones, Phone, Repeat};
use roxmltree::Node;

use crate::Error;
use crate::contacts::contact;
use crate::soap::{self, MESSAGES, TYPES, child, escape, is, text};

/// The labels of a number that rings the person, the one to keep first: what says most about the number, then the
/// second slots and the catch-alls. A fax, a pager or the assistant's number is another thing under the same digits,
/// so the labels left out here never count as repeated.
const LABELS: [&str; 12] = [
    "MobilePhone",
    "BusinessPhone",
    "HomePhone",
    "CompanyMainPhone",
    "BusinessPhone2",
    "HomePhone2",
    "CarPhone",
    "OtherTelephone",
    "PrimaryPhone",
    "Callback",
    "RadioPhone",
    "Isdn",
];

/// What changes in a contact by itself when one of its numbers goes.
const MOVING: [&str; 6] = [
    "ItemId",
    "PhoneNumbers",
    "Size",
    "LastModifiedTime",
    "LastModifiedName",
    "InstanceKey",
];

/// A contact as a cleaning reads it before and after.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub phones: ContactPhones,
    pub change_key: String,
    /// Every other field, by name, as the server wrote it.
    pub rest: Vec<(String, String)>,
}

/// The contacts in a reply to [`crate::contacts::get_contacts`].
///
/// # Errors
/// [`Error::Server`] for a fault, [`Error::Xml`] for a reply that is no EWS.
pub fn parse(xml: &str) -> Result<Vec<Card>, Error> {
    let doc = soap::parse(xml)?;
    soap::fault(&doc)?;
    Ok(doc
        .descendants()
        .filter(|n| is(n, MESSAGES, "GetItemResponseMessage") && n.attribute("ResponseClass") == Some("Success"))
        .flat_map(|m| m.descendants().filter(|n| is(n, TYPES, "Contact")))
        .filter_map(|n| card(&n))
        .collect())
}

fn card(node: &Node) -> Option<Card> {
    let read = contact(node)?;
    let phones: Vec<Phone> = child(node, "PhoneNumbers").map_or_default(|list| {
        list.children()
            .filter(|n| is(n, TYPES, "Entry"))
            .map(|n| Phone {
                label: n.attribute("Key").unwrap_or_default().to_owned(),
                number: text(&n).trim().to_owned(),
            })
            .filter(|p| !p.number.is_empty())
            .collect()
    });
    let rest = node
        .children()
        .filter(|n| n.is_element() && !MOVING.contains(&n.tag_name().name()))
        .map(|n| (n.tag_name().name().to_owned(), written(&n)))
        .collect();
    Some(Card {
        phones: ContactPhones {
            id: read.id,
            name: read.contact.name,
            repeats: repeats(&phones),
            phones,
        },
        change_key: read.etag,
        rest,
    })
}

/// A field's content: its elements, attributes and text.
fn written(node: &Node) -> String {
    node.document().input_text()[node.range()].to_owned()
}

/// The numbers written more than once, in the order they first come.
#[must_use]
pub fn repeats(phones: &[Phone]) -> Vec<Repeat> {
    let mut groups: Vec<(String, Vec<(usize, &Phone)>)> = Vec::new();
    for phone in phones {
        let Some(rank) = LABELS.iter().position(|l| *l == phone.label) else {
            continue;
        };
        let Some(key) = key(&phone.number) else {
            continue;
        };
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, group)) => group.push((rank, phone)),
            None => groups.push((key, vec![(rank, phone)])),
        }
    }
    groups
        .into_iter()
        .filter(|(_, group)| group.len() > 1)
        .map(|(_, mut group)| {
            group.sort_by_key(|(rank, _)| *rank);
            let mut group = group.into_iter().map(|(_, phone)| phone.clone());
            Repeat {
                kept: group.next().unwrap_or_default(),
                gone: group.collect(),
            }
        })
        .collect()
}

/// Deletes the contact's numbers under `labels`; a contact changed since `change_key` is refused.
#[must_use]
pub fn delete(id: &str, change_key: &str, labels: &[&str]) -> String {
    let updates = labels
        .iter()
        .map(|label| {
            format!(
                r#"<t:DeleteItemField><t:IndexedFieldURI FieldURI="contacts:PhoneNumber" FieldIndex="{}"/></t:DeleteItemField>"#,
                escape(label)
            )
        })
        .collect::<Vec<_>>()
        .concat();
    soap::envelope(&format!(
        r#"<m:UpdateItem MessageDisposition="SaveOnly" ConflictResolution="NeverOverwrite"><m:ItemChanges><t:ItemChange><t:ItemId Id="{}" ChangeKey="{}"/><t:Updates>{updates}</t:Updates></t:ItemChange></m:ItemChanges></m:UpdateItem>"#,
        escape(id),
        escape(change_key)
    ))
}

/// Whether `after` is `before` without its repeated numbers and with nothing else changed.
///
/// # Errors
/// [`Error::Server`] naming what differs.
pub fn verify(before: &Card, after: &Card) -> Result<(), Error> {
    let gone: Vec<&Phone> = before.phones.repeats.iter().flat_map(|r| &r.gone).collect();
    let mut expected: Vec<&Phone> = before.phones.phones.iter().filter(|p| !gone.contains(p)).collect();
    let mut found: Vec<&Phone> = after.phones.phones.iter().collect();
    expected.sort();
    found.sort();
    let mut differ: Vec<&str> = Vec::new();
    if expected != found {
        differ.push("PhoneNumbers");
    }
    differ.extend(
        before
            .rest
            .iter()
            .filter(|f| !after.rest.contains(f))
            .chain(after.rest.iter().filter(|f| !before.rest.contains(f)))
            .map(|(name, _)| name.as_str()),
    );
    differ.dedup();
    if differ.is_empty() {
        Ok(())
    } else {
        Err(Error::Server(format!(
            "o contato foi gravado, mas ficou diferente do esperado em: {}",
            differ.join(", ")
        )))
    }
}
