//! Reading the objects Exchange's cmdlets write: over remoting they arrive deserialized, so an enumeration is an
//! object whose text is its name, a directory reference (`ADObjectId`) is text with the canonical name, and a
//! multi-valued property is an object holding a list.

use psrp_rs::PsValue;

/// A property of an object, when the value is one and has it.
#[must_use]
pub fn property<'a>(value: &'a PsValue, name: &str) -> Option<&'a PsValue> {
    value.properties()?.get(name)
}

/// A value as text: a string, a number, an enumeration's name or an object's own text; empty when null.
#[must_use]
pub fn text(value: Option<&PsValue>) -> String {
    match value {
        None | Some(PsValue::Null) => String::new(),
        Some(PsValue::String(s)) => s.clone(),
        Some(PsValue::Guid(g)) => g.to_string(),
        Some(PsValue::Object(object)) => {
            if let Some(shown) = &object.to_string {
                return shown.clone();
            }
            if let Some(inner) = object.properties.get("_value") {
                return text(Some(inner));
            }
            String::new()
        }
        Some(PsValue::List(items)) => items.iter().map(|i| text(Some(i))).collect::<Vec<_>>().join(", "),
        Some(other) => other.to_string(),
    }
}

/// A multi-valued property as its texts, in order; one value is one text, none is none.
#[must_use]
pub fn texts(value: Option<&PsValue>) -> Vec<String> {
    match value {
        None | Some(PsValue::Null) => Vec::new(),
        Some(PsValue::List(items)) => items.iter().map(|i| text(Some(i))).filter(|t| !t.is_empty()).collect(),
        Some(PsValue::Object(object)) => {
            if let Some(inner) = object.properties.get("_value") {
                return texts(Some(inner));
            }
            let shown = text(value);
            if shown.is_empty() { Vec::new() } else { vec![shown] }
        }
        Some(other) => {
            let shown = text(Some(other));
            if shown.is_empty() { Vec::new() } else { vec![shown] }
        }
    }
}

/// A boolean property; false when missing.
#[must_use]
pub fn flag(value: Option<&PsValue>) -> bool {
    match value {
        Some(PsValue::Bool(b)) => *b,
        Some(other) => text(Some(other)).eq_ignore_ascii_case("true"),
        None => false,
    }
}

/// A whole number, from any of the integer kinds or its text.
#[must_use]
pub fn number(value: Option<&PsValue>) -> Option<u64> {
    match value? {
        PsValue::I32(n) => u64::try_from(*n).ok(),
        PsValue::I64(n) => u64::try_from(*n).ok(),
        PsValue::U32(n) => Some(u64::from(*n)),
        PsValue::U64(n) => Some(*n),
        PsValue::I16(n) => u64::try_from(*n).ok(),
        PsValue::U16(n) => Some(u64::from(*n)),
        other => text(Some(other)).replace([',', '.'], "").trim().parse().ok(),
    }
}

/// The last part of a canonical name (`corp.example.com/Users/Ana Souza` is `Ana Souza`): how Exchange's references
/// read best.
#[must_use]
pub fn leaf(canonical: &str) -> String {
    canonical.rsplit('/').next().unwrap_or(canonical).to_owned()
}

/// The bytes in an Exchange size as remoting sends it: `1.234 GB (1,325,107,456 bytes)`; none for `Unlimited`.
#[must_use]
pub fn bytes(size: &str) -> Option<u64> {
    let inside = size.rsplit_once('(')?.1;
    let digits: String = inside
        .chars()
        .take_while(|c| *c != ' ')
        .filter(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

/// A string parameter's value; empty text leaves the parameter out.
#[must_use]
pub fn some(text: &str) -> PsValue {
    let text = text.trim();
    if text.is_empty() {
        PsValue::Null
    } else {
        PsValue::String(text.to_owned())
    }
}

/// A list parameter's value: each text, trimmed and not empty.
#[must_use]
pub fn list(items: &[String]) -> PsValue {
    PsValue::List(
        items
            .iter()
            .map(|i| i.trim())
            .filter(|i| !i.is_empty())
            .map(|i| PsValue::String(i.to_owned()))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use psrp_rs::PsObject;

    use super::*;

    fn object(shown: Option<&str>, properties: Vec<(&str, PsValue)>) -> PsValue {
        let mut object = PsObject::new();
        object.to_string = shown.map(str::to_owned);
        for (name, value) in properties {
            object.properties.insert(name.to_owned(), value);
        }
        PsValue::Object(object)
    }

    #[test]
    fn an_enumeration_reads_as_its_name() {
        assert_eq!(text(Some(&object(Some("Closed"), vec![]))), "Closed");
    }

    #[test]
    fn a_multi_valued_property_reads_as_its_items() {
        let value = object(
            None,
            vec![(
                "_value",
                PsValue::List(vec![
                    PsValue::String("a/b/Ana".into()),
                    PsValue::String("a/b/Bia".into()),
                ]),
            )],
        );
        assert_eq!(texts(Some(&value)), ["a/b/Ana", "a/b/Bia"]);
    }

    #[test]
    fn a_canonical_name_ends_in_the_object_s_name() {
        assert_eq!(leaf("corp.example.com/Users/Ana Souza"), "Ana Souza");
    }

    #[test]
    fn a_size_is_read_from_its_bytes() {
        assert_eq!(
            [bytes("1.234 GB (1,325,107,456 bytes)"), bytes("Unlimited")],
            [Some(1_325_107_456), None]
        );
    }

    #[test]
    fn empty_text_leaves_a_parameter_out() {
        assert_eq!(some("  "), PsValue::Null);
    }
}
