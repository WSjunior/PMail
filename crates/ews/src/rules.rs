//! The mailbox's inbox rules: `GetInboxRules` to list them and `UpdateInboxRules` to create and remove. The server
//! runs them as mail arrives.

use std::fmt::Write as _;

use pmail_core::{Filter, NewFilter, Terms};
use roxmltree::Node;

use crate::Error;
use crate::soap::{self, MESSAGES, Place, TYPES, child, envelope, escape, is, text};

#[must_use]
pub fn list() -> String {
    envelope("<m:GetInboxRules/>")
}

/// A rule at `priority` (1 runs first). It ends the rules' run on what it files: a second rule filing the same
/// message would leave two copies.
#[must_use]
pub fn create(new: &NewFilter, priority: usize) -> String {
    let exceptions = if new.unless.is_empty() {
        String::new()
    } else {
        format!("<t:Exceptions>{}</t:Exceptions>", predicates(&new.unless))
    };
    let to = soap::folder_id(&Place::Id(&new.folder));
    let file = if new.keep {
        format!("<t:CopyToFolder>{to}</t:CopyToFolder>")
    } else {
        format!("<t:MoveToFolder>{to}</t:MoveToFolder>")
    };
    update(
        new.drop_outlook,
        &format!(
            "<t:CreateRuleOperation><t:Rule><t:DisplayName>{}</t:DisplayName><t:Priority>{priority}</t:Priority><t:IsEnabled>true</t:IsEnabled><t:Conditions>{}</t:Conditions>{exceptions}<t:Actions>{file}<t:StopProcessingRules>true</t:StopProcessingRules></t:Actions></t:Rule></t:CreateRuleOperation>",
            escape(&new.name),
            predicates(&new.when),
        ),
    )
}

#[must_use]
pub fn delete(id: &str, drop_outlook: bool) -> String {
    update(
        drop_outlook,
        &format!(
            "<t:DeleteRuleOperation><t:RuleId>{}</t:RuleId></t:DeleteRuleOperation>",
            escape(id)
        ),
    )
}

fn update(drop_outlook: bool, operation: &str) -> String {
    envelope(&format!(
        "<m:UpdateInboxRules><m:RemoveOutlookRuleBlob>{drop_outlook}</m:RemoveOutlookRuleBlob><m:Operations>{operation}</m:Operations></m:UpdateInboxRules>"
    ))
}

/// The fields as `RulePredicatesType` holds them, in the schema's order.
fn predicates(terms: &Terms) -> String {
    [
        ("ContainsRecipientStrings", &terms.to),
        ("ContainsSenderStrings", &terms.from),
        ("ContainsSubjectStrings", &terms.subject),
    ]
    .into_iter()
    .filter(|(_, words)| !words.is_empty())
    .fold(String::new(), |mut xml, (name, words)| {
        let _ = write!(xml, "<t:{name}>");
        for word in words {
            let _ = write!(xml, "<t:String>{}</t:String>", escape(word));
        }
        let _ = write!(xml, "</t:{name}>");
        xml
    })
}

/// The rules in a `GetInboxRules` reply, first to run first.
///
/// # Errors
/// [`Error::Server`] with the reason the server refused, [`Error::Xml`] for a reply that is no EWS.
pub fn parse(xml: &str) -> Result<Vec<Filter>, Error> {
    let doc = soap::parse(xml)?;
    let reply = soap::single(&doc, "GetInboxRulesResponse")?;
    let mut rules: Vec<(u32, Filter)> = reply
        .descendants()
        .filter(|n| is(n, TYPES, "Rule"))
        .map(|n| {
            let priority = child(&n, "Priority").and_then(|p| text(&p).trim().parse().ok());
            (priority.unwrap_or(u32::MAX), rule(&n))
        })
        .collect();
    rules.sort_by_key(|(priority, _)| *priority);
    Ok(rules.into_iter().map(|(_, rule)| rule).collect())
}

/// The folders the rules in a `GetInboxRules` reply name, in any action or condition, each with the rule's name.
///
/// # Errors
/// As [`parse`].
pub fn parse_folders(xml: &str) -> Result<Vec<(String, String)>, Error> {
    let doc = soap::parse(xml)?;
    let reply = soap::single(&doc, "GetInboxRulesResponse")?;
    Ok(reply
        .descendants()
        .filter(|n| is(n, TYPES, "Rule"))
        .flat_map(|rule| {
            let name = child(&rule, "DisplayName").map_or_default(|n| text(&n));
            rule.descendants()
                .filter(|n| is(n, TYPES, "FolderId"))
                .filter_map(|n| n.attribute("Id"))
                .map(|id| (id.to_owned(), name.clone()))
                .collect::<Vec<_>>()
        })
        .collect())
}

fn rule(node: &Node) -> Filter {
    let word = |name| child(node, name).map_or_default(|n| text(&n));
    let mut filter = Filter {
        id: word("RuleId"),
        name: word("DisplayName"),
        enabled: word("IsEnabled") == "true",
        keep: true,
        ..Filter::default()
    };
    if word("IsInError") == "true" {
        filter.also.push("com erro no servidor".into());
    }
    if let Some(conditions) = child(node, "Conditions") {
        filter.when = terms(&conditions, "", &mut filter.also);
    }
    if let Some(exceptions) = child(node, "Exceptions") {
        filter.unless = terms(&exceptions, "exceto ", &mut filter.also);
    }
    for action in child(node, "Actions")
        .iter()
        .flat_map(Node::children)
        .filter(Node::is_element)
    {
        match action.tag_name().name() {
            name @ ("MoveToFolder" | "CopyToFolder") if filter.folder.is_empty() => {
                filter.keep = name == "CopyToFolder";
                action
                    .children()
                    .find_map(|n| n.attribute("Id"))
                    .unwrap_or_default()
                    .clone_into(&mut filter.folder);
            }
            "StopProcessingRules" => {}
            _ => filter.also.push(said(&action)),
        }
    }
    filter
}

/// The fields PMail writes too; the other predicates go to `also`, after `prefix`.
fn terms(node: &Node, prefix: &str, also: &mut Vec<String>) -> Terms {
    let mut terms = Terms::default();
    for predicate in node.children().filter(Node::is_element) {
        let into = match predicate.tag_name().name() {
            "ContainsSenderStrings" | "FromAddresses" => &mut terms.from,
            "ContainsRecipientStrings" | "SentToAddresses" => &mut terms.to,
            "ContainsSubjectStrings" => &mut terms.subject,
            _ => {
                also.push(format!("{prefix}{}", said(&predicate)));
                continue;
            }
        };
        into.extend(
            predicate
                .descendants()
                .filter(|n| is(n, TYPES, "String") || is(n, TYPES, "EmailAddress"))
                .map(|n| text(&n)),
        );
    }
    terms
}

/// An element PMail does not write, as `Name=value, value`.
fn said(node: &Node) -> String {
    let values: Vec<&str> = node
        .descendants()
        .filter(Node::is_text)
        .filter_map(|n| n.text())
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .collect();
    format!("{}={}", node.tag_name().name(), values.join(", "))
}

/// Whether the server took an `UpdateInboxRules`.
///
/// # Errors
/// [`Error::Server`] with the reason it refused, [`Error::Xml`] for a reply that is no EWS.
pub fn parse_updated(xml: &str) -> Result<(), Error> {
    let doc = soap::parse(xml)?;
    let Err(refused) = soap::single(&doc, "UpdateInboxRulesResponse") else {
        return Ok(());
    };
    let find = |namespace, name| doc.descendants().find(|n| is(n, namespace, name)).map(|n| text(&n));
    if find(MESSAGES, "ResponseCode").as_deref() == Some("ErrorOutlookRuleBlobExists") {
        return Err(Error::Server(
            "o Outlook guarda regras só dele nesta caixa, e mudar as do servidor as descarta; se puder perdê-las, repita com --descartar-regras-do-outlook"
                .into(),
        ));
    }
    // The message says only that a rule is invalid; the operation's error says which part.
    match find(TYPES, "ErrorMessage").filter(|why| !why.is_empty()) {
        Some(why) => Err(Error::Server(why)),
        None => Err(refused),
    }
}
