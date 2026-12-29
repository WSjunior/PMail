//! The inbox rules, against replies shaped as Exchange writes them.

use pmail_core::{NewFilter, Terms};
use pmail_ews::Error;
use pmail_ews::client::Client;
use pmail_ews::rules;

fn reply(name: &str, class: &str, inside: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?><s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"><s:Body><{name} ResponseClass="{class}" xmlns="http://schemas.microsoft.com/exchange/services/2006/messages">{inside}</{name}></s:Body></s:Envelope>"#
    )
}

fn listed(rules: &str) -> String {
    reply(
        "GetInboxRulesResponse",
        "Success",
        &format!(
            "<ResponseCode>NoError</ResponseCode><OutlookRuleBlobExists>false</OutlookRuleBlobExists><InboxRules>{rules}</InboxRules>"
        ),
    )
}

fn rule(id: &str, name: &str, priority: u32, inside: &str) -> String {
    format!(
        r#"<Rule xmlns="http://schemas.microsoft.com/exchange/services/2006/types"><RuleId>{id}</RuleId><DisplayName>{name}</DisplayName><Priority>{priority}</Priority><IsEnabled>true</IsEnabled>{inside}</Rule>"#
    )
}

fn words(words: &[&str]) -> Vec<String> {
    words.iter().map(|&w| w.to_owned()).collect()
}

fn help() -> NewFilter {
    NewFilter {
        name: "Help & avisos".into(),
        when: Terms {
            from: words(&["help@exemplo.com"]),
            to: Vec::new(),
            subject: words(&["PM-", "<alerta>"]),
        },
        unless: Terms {
            subject: words(&["atribuída a você"]),
            ..Terms::default()
        },
        folder: "AQMk-help".into(),
        ..NewFilter::default()
    }
}

#[test]
fn a_new_rule_is_written_in_the_schemas_order() {
    let xml = rules::create(&help(), 3);

    assert!(
        xml.contains(
            r#"<t:Rule><t:DisplayName>Help &amp; avisos</t:DisplayName><t:Priority>3</t:Priority><t:IsEnabled>true</t:IsEnabled><t:Conditions><t:ContainsSenderStrings><t:String>help@exemplo.com</t:String></t:ContainsSenderStrings><t:ContainsSubjectStrings><t:String>PM-</t:String><t:String>&lt;alerta&gt;</t:String></t:ContainsSubjectStrings></t:Conditions><t:Exceptions><t:ContainsSubjectStrings><t:String>atribuída a você</t:String></t:ContainsSubjectStrings></t:Exceptions><t:Actions><t:MoveToFolder><t:FolderId Id="AQMk-help"/></t:MoveToFolder><t:StopProcessingRules>true</t:StopProcessingRules></t:Actions></t:Rule>"#
        ),
        "{xml}"
    );
    // Outlook's own rules are dropped only when asked.
    assert!(xml.contains("<m:RemoveOutlookRuleBlob>false</m:RemoveOutlookRuleBlob>"));
}

#[test]
fn rules_are_read_in_the_order_they_run_with_what_pmail_does_not_write_in_words() {
    let xml = listed(
        &(rule(
            "R2",
            "Cópia",
            2,
            r#"<Conditions><Importance>High</Importance><FromAddresses><Address><Name>Bia</Name><EmailAddress>bia@exemplo.com</EmailAddress></Address></FromAddresses></Conditions><Actions><CopyToFolder><FolderId Id="F2"/></CopyToFolder><MarkAsRead>true</MarkAsRead></Actions>"#,
        ) + &rule(
            "R1",
            "Builds",
            1,
            r#"<Conditions><ContainsSubjectStrings><String>build</String></ContainsSubjectStrings></Conditions><Exceptions><ContainsSenderStrings><String>chefe</String></ContainsSenderStrings></Exceptions><Actions><MoveToFolder><FolderId Id="F1"/></MoveToFolder><StopProcessingRules>true</StopProcessingRules></Actions>"#,
        )),
    );

    let rules = rules::parse(&xml).unwrap();

    let [builds, copy] = rules.as_slice() else {
        panic!("two rules: {rules:?}");
    };
    assert_eq!(
        (builds.id.as_str(), builds.folder.as_str(), builds.keep),
        ("R1", "F1", false)
    );
    assert_eq!(
        (&builds.when.subject, &builds.unless.from),
        (&words(&["build"]), &words(&["chefe"]))
    );
    assert_eq!(builds.also, Vec::<String>::new());
    assert_eq!((copy.folder.as_str(), copy.keep), ("F2", true));
    assert_eq!(copy.when.from, ["bia@exemplo.com"]);
    assert_eq!(copy.also, ["Importance=High", "MarkAsRead=true"]);
}

#[test]
fn a_new_rule_runs_after_the_others_and_answers_its_id() {
    let old = rule("R1", "Help &amp; avisos", 1, "");
    let created = std::sync::atomic::AtomicBool::new(false);
    let client = Client::with_transport(move |soap: &str| {
        if soap.contains("<m:UpdateInboxRules>") {
            assert!(soap.contains("<t:Priority>2</t:Priority>"), "{soap}");
            created.store(true, std::sync::atomic::Ordering::Relaxed);
            return Ok(reply(
                "UpdateInboxRulesResponse",
                "Success",
                "<ResponseCode>NoError</ResponseCode>",
            ));
        }
        let new = if created.load(std::sync::atomic::Ordering::Relaxed) {
            rule("R2", "Help &amp; avisos", 2, "")
        } else {
            String::new()
        };
        Ok(listed(&format!("{old}{new}")))
    });

    assert_eq!(client.rule_new(&help()).unwrap(), "R2");
}

#[test]
fn a_refused_change_says_what_to_do_or_what_is_wrong() {
    let outlook = reply(
        "UpdateInboxRulesResponse",
        "Error",
        "<MessageText>Outlook rule blob exists.</MessageText><ResponseCode>ErrorOutlookRuleBlobExists</ResponseCode>",
    );
    let invalid = reply(
        "UpdateInboxRulesResponse",
        "Error",
        r#"<MessageText>Validation failed.</MessageText><ResponseCode>ErrorInboxRulesValidationError</ResponseCode><RuleOperationErrors><RuleOperationError xmlns="http://schemas.microsoft.com/exchange/services/2006/types"><OperationIndex>0</OperationIndex><ValidationErrors><Error><FieldURI>Action:MoveToFolder</FieldURI><ErrorCode>FolderDoesNotExist</ErrorCode><ErrorMessage>The folder does not exist.</ErrorMessage></Error></ValidationErrors></RuleOperationError></RuleOperationErrors>"#,
    );

    let why = |xml: &str| match rules::parse_updated(xml) {
        Err(Error::Server(why)) => why,
        other => panic!("expected a refusal: {other:?}"),
    };
    assert!(why(&outlook).contains("--descartar-regras-do-outlook"));
    assert_eq!(why(&invalid), "The folder does not exist.");
}
