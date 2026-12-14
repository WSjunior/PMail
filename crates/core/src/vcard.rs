//! vCard 3.0 and 4.0 (RFC 2426, RFC 6350) to and from a [`Contact`], with the fields Thunderbird's card edits.

use crate::Contact;

/// The vCard version a card is written in: Google's `CardDAV` takes 3.0 only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Version {
    V3,
    V4,
}

/// The year a birthday without one is stored with, as Apple's devices and Thunderbird write it.
const NO_YEAR: &str = "1604";

/// Reads the first card in `text`, or `None` when it holds no `BEGIN:VCARD`.
#[must_use]
pub fn parse(text: &str) -> Option<Contact> {
    let lines = unfold(text);
    let begin = lines
        .iter()
        .position(|l| l.trim().eq_ignore_ascii_case("BEGIN:VCARD"))?;
    let mut contact = Contact::default();
    let mut n: Vec<String> = Vec::new();
    let mut emails: Vec<(u32, String)> = Vec::new();
    let mut phones: Vec<(u32, String)> = Vec::new();
    let mut address: Option<(u32, String)> = None;
    for raw in &lines[begin + 1..] {
        let Some(line) = Line::read(raw) else { continue };
        match line.name.as_str() {
            "END" if line.value.trim().eq_ignore_ascii_case("VCARD") => break,
            "UID" => contact.uid = unescape(line.value.trim()),
            "FN" => contact.name = unescape(line.value.trim()),
            "N" => n = components(&line.value),
            "NICKNAME" => {
                contact.nickname = split_unescaped(&line.value, ',')
                    .first()
                    .map_or(String::new(), |v| unescape(v.trim()));
            }
            "EMAIL" => push_ranked(&mut emails, line.pref(), unescape(line.value.trim())),
            "TEL" => {
                let value = unescape(line.value.trim());
                let number = strip_prefix_ignore_case(&value, "tel:").unwrap_or(&value).to_owned();
                push_ranked(&mut phones, line.pref(), number);
            }
            "ORG" => contact.organization = components(&line.value).into_iter().next().unwrap_or_default(),
            "TITLE" => contact.title = unescape(line.value.trim()),
            "ADR" => {
                let one = components(&line.value)
                    .into_iter()
                    .filter(|c| !c.is_empty())
                    .collect::<Vec<_>>()
                    .join(", ");
                let pref = line.pref();
                if !one.is_empty() && address.as_ref().is_none_or(|(best, _)| pref < *best) {
                    address = Some((pref, one));
                }
            }
            "BDAY" => contact.birthday = birthday(line.value.trim(), line.param("X-APPLE-OMIT-YEAR").next()),
            "NOTE" => contact.notes = unescape(&line.value),
            _ => {}
        }
    }
    let part = |i: usize| n.get(i).cloned().unwrap_or_default();
    contact.last = part(0);
    contact.first = part(1);
    if contact.name.is_empty() {
        contact.name = [part(3), part(1), part(2), part(0), part(4)]
            .into_iter()
            .filter(|p| !p.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
    }
    contact.emails = ranked(emails);
    contact.phones = ranked(phones);
    contact.address = address.map_or_else(String::new, |(_, a)| a);
    Some(contact)
}

/// Writes `contact` as one card, its lines folded at 75 octets and ended with CRLF.
#[must_use]
pub fn render(contact: &Contact, version: Version) -> String {
    let v3 = version == Version::V3;
    let mut out = String::new();
    let mut put = |line: String| fold_into(&mut out, &line);
    put("BEGIN:VCARD".into());
    put(if v3 { "VERSION:3.0" } else { "VERSION:4.0" }.into());
    if !contact.uid.is_empty() {
        put(format!("UID:{}", contact.uid.replace(['\r', '\n'], "")));
    }
    put(format!("FN:{}", escape(&contact.shown_name())));
    put(format!("N:{};{};;;", escape(&contact.last), escape(&contact.first)));
    if !contact.nickname.is_empty() {
        put(format!("NICKNAME:{}", escape(&contact.nickname)));
    }
    for (i, email) in contact.emails.iter().enumerate() {
        let params = match (v3, i) {
            (true, 0) => ";TYPE=INTERNET,PREF",
            (true, _) => ";TYPE=INTERNET",
            (false, 0) => ";PREF=1",
            (false, _) => "",
        };
        put(format!("EMAIL{params}:{}", escape(email)));
    }
    for (i, phone) in contact.phones.iter().enumerate() {
        let params = match (v3, i) {
            (true, 0) => ";TYPE=PREF",
            (false, 0) => ";PREF=1",
            _ => "",
        };
        put(format!("TEL{params}:{}", escape(phone)));
    }
    for (property, value) in [("ORG", &contact.organization), ("TITLE", &contact.title)] {
        if !value.is_empty() {
            put(format!("{property}:{}", escape(value)));
        }
    }
    if !contact.address.is_empty() {
        put(format!("ADR:;;{};;;;", escape(&contact.address)));
    }
    if let Some((year, month, day)) = iso_date(&contact.birthday) {
        put(match (v3, year == NO_YEAR) {
            (true, true) => format!("BDAY;X-APPLE-OMIT-YEAR={NO_YEAR}:{year}-{month}-{day}"),
            (true, false) => format!("BDAY:{year}-{month}-{day}"),
            (false, true) => format!("BDAY:--{month}{day}"),
            (false, false) => format!("BDAY:{year}{month}{day}"),
        });
    }
    if !contact.notes.is_empty() {
        put(format!("NOTE:{}", escape(&contact.notes)));
    }
    put("END:VCARD".into());
    out
}

/// One content line: its name without the group, its parameters and its value, quoted-printable decoded.
struct Line {
    name: String,
    /// Upper-cased names, each with its values, unquoted.
    params: Vec<(String, Vec<String>)>,
    value: String,
}

impl Line {
    fn read(raw: &str) -> Option<Self> {
        let (head, value) = split_value(raw)?;
        let mut parts = split_outside_quotes(head, ';').into_iter();
        let name = parts.next()?;
        let name = name.rsplit('.').next().unwrap_or(name).trim().to_ascii_uppercase();
        let params = parts
            .map(|p| {
                if let Some((k, v)) = p.split_once('=') {
                    let values = split_outside_quotes(v, ',');
                    let values = values
                        .into_iter()
                        .map(|v| v.trim().trim_matches('"').to_owned())
                        .collect();
                    (k.trim().to_ascii_uppercase(), values)
                } else {
                    // vCard 2.1's bare parameters: `TEL;CELL;PREF`, `NOTE;QUOTED-PRINTABLE`.
                    let bare = p.trim().to_owned();
                    let key = if is_encoding(&bare) { "ENCODING" } else { "TYPE" };
                    (key.to_owned(), vec![bare])
                }
            })
            .collect();
        let mut line = Self {
            name,
            params,
            value: value.to_owned(),
        };
        if line
            .param("ENCODING")
            .any(|e| e.eq_ignore_ascii_case("QUOTED-PRINTABLE"))
        {
            let charset = line.param("CHARSET").next().unwrap_or("UTF-8").to_owned();
            line.value = decode_charset(&quoted_printable(value), &charset);
        }
        Some(line)
    }

    fn param(&self, name: &str) -> impl Iterator<Item = &str> {
        self.params
            .iter()
            .filter(move |(k, _)| k == name)
            .flat_map(|(_, v)| v.iter().map(String::as_str))
    }

    /// The rank among its kind: `PREF=n` (vCard 4), 1 for a `pref` type (vCard 3 and 2.1), last without either.
    fn pref(&self) -> u32 {
        if let Some(n) = self.param("PREF").find_map(|p| p.parse().ok()) {
            return n;
        }
        if self.param("TYPE").any(|t| t.eq_ignore_ascii_case("PREF")) {
            1
        } else {
            101
        }
    }
}

fn is_encoding(token: &str) -> bool {
    ["QUOTED-PRINTABLE", "BASE64", "B", "8BIT", "7BIT"]
        .iter()
        .any(|e| token.eq_ignore_ascii_case(e))
}

/// The logical lines: folds (a line starting with a space or a tab) joined, and quoted-printable soft breaks too.
fn unfold(text: &str) -> Vec<String> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines: Vec<String> = Vec::new();
    let mut soft_break = false;
    for raw in text.split('\n') {
        match lines.last_mut() {
            Some(last) if soft_break => {
                last.pop();
                last.push_str(raw);
            }
            Some(last) if raw.starts_with([' ', '\t']) => last.push_str(&raw[1..]),
            _ => lines.push(raw.to_owned()),
        }
        soft_break = lines.last().is_some_and(|l| l.ends_with('=') && is_quoted_printable(l));
    }
    lines
}

fn is_quoted_printable(line: &str) -> bool {
    split_value(line).is_some_and(|(head, _)| head.to_ascii_uppercase().contains("QUOTED-PRINTABLE"))
}

/// Splits at the first colon outside a quoted parameter value.
fn split_value(line: &str) -> Option<(&str, &str)> {
    let mut quoted = false;
    for (i, c) in line.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ':' if !quoted => return Some((&line[..i], &line[i + 1..])),
            _ => {}
        }
    }
    None
}

fn split_outside_quotes(text: &str, separator: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut quoted = false;
    let mut start = 0;
    for (i, c) in text.char_indices() {
        if c == '"' {
            quoted = !quoted;
        } else if c == separator && !quoted {
            parts.push(&text[start..i]);
            start = i + 1;
        }
    }
    parts.push(&text[start..]);
    parts
}

/// Splits at each `separator` not escaped with a backslash, leaving the escapes for [`unescape`].
fn split_unescaped(text: &str, separator: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut escaped = false;
    let mut start = 0;
    for (i, c) in text.char_indices() {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == separator {
            parts.push(&text[start..i]);
            start = i + 1;
        }
    }
    parts.push(&text[start..]);
    parts
}

/// A structured value's components (`N`, `ORG`, `ADR`), unescaped and trimmed.
fn components(value: &str) -> Vec<String> {
    split_unescaped(value, ';')
        .into_iter()
        .map(|c| unescape(c.trim()))
        .collect()
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n' | 'N') => out.push('\n'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.replace("\r\n", "\n").chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            ',' => out.push_str("\\,"),
            ';' => out.push_str("\\;"),
            '\r' => {}
            _ => out.push(c),
        }
    }
    out
}

fn quoted_printable(value: &str) -> Vec<u8> {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match (bytes[i], hex) {
            (b'=', Some(byte)) => {
                out.push(byte);
                i += 3;
            }
            (byte, _) => {
                out.push(byte);
                i += 1;
            }
        }
    }
    out
}

/// Bytes in the card's charset: UTF-8, or Latin-1 for the single-byte Western ones old phones wrote.
fn decode_charset(bytes: &[u8], charset: &str) -> String {
    let single_byte = ["ISO-8859-1", "LATIN1", "ISO-8859-15", "WINDOWS-1252", "CP1252"];
    if single_byte.iter().any(|c| charset.eq_ignore_ascii_case(c)) {
        bytes.iter().map(|&b| char::from(b)).collect()
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

fn strip_prefix_ignore_case<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix).then(|| &text[prefix.len()..])
}

fn push_ranked(list: &mut Vec<(u32, String)>, pref: u32, value: String) {
    if !value.is_empty() {
        list.push((pref, value));
    }
}

/// The values by rank, the earlier first among equals.
fn ranked(mut list: Vec<(u32, String)>) -> Vec<String> {
    list.sort_by_key(|(pref, _)| *pref);
    list.into_iter().map(|(_, value)| value).collect()
}

/// A `BDAY` as `YYYY-MM-DD`, the missing year as [`NO_YEAR`]; empty when it is not a date.
fn birthday(value: &str, omit_year: Option<&str>) -> String {
    let date = value.split('T').next().unwrap_or_default();
    let digits = |s: &str| s.len() == 8 && s.bytes().all(|b| b.is_ascii_digit());
    let full = if let Some(month_day) = date.strip_prefix("--") {
        format!("{NO_YEAR}{}", month_day.replace('-', ""))
    } else {
        date.replace('-', "")
    };
    if !digits(&full) {
        return String::new();
    }
    let (mut year, month, day) = (&full[..4], &full[4..6], &full[6..]);
    if omit_year == Some(year) {
        year = NO_YEAR;
    }
    let iso = format!("{year}-{month}-{day}");
    if iso_date(&iso).is_some() { iso } else { String::new() }
}

/// A stored `YYYY-MM-DD` split into its parts, when it is one.
fn iso_date(date: &str) -> Option<(&str, &str, &str)> {
    let mut parts = date.split('-');
    let (year, month, day) = (parts.next()?, parts.next()?, parts.next()?);
    let number = |s: &str, len: usize| s.len() == len && s.bytes().all(|b| b.is_ascii_digit());
    if parts.next().is_some() || !number(year, 4) || !number(month, 2) || !number(day, 2) {
        return None;
    }
    let valid = matches!(month.parse::<u8>(), Ok(1..=12)) && matches!(day.parse::<u8>(), Ok(1..=31));
    valid.then_some((year, month, day))
}

/// Appends `line` folded at 75 octets, never inside a character, each piece ended with CRLF.
fn fold_into(out: &mut String, line: &str) {
    let mut room = 75;
    let mut used = 0;
    for c in line.chars() {
        if used + c.len_utf8() > room {
            out.push_str("\r\n ");
            room = 74;
            used = 0;
        }
        out.push(c);
        used += c.len_utf8();
    }
    out.push_str("\r\n");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(lines: &[&str]) -> String {
        let mut text = String::from("BEGIN:VCARD\r\n");
        for line in lines {
            text.push_str(line);
            text.push_str("\r\n");
        }
        text.push_str("END:VCARD\r\n");
        text
    }

    #[test]
    fn text_without_a_card_is_none() {
        assert_eq!(parse("hello"), None);
    }

    #[test]
    fn reads_the_names_and_the_simple_fields() {
        let contact = parse(&card(&[
            "VERSION:3.0",
            "UID:abc-1",
            "FN:Ana Souza",
            "N:Souza;Ana;Maria;Dra.;",
            "NICKNAME:Aninha,Ana",
            "ORG:Clínica Boa Vista;Cardiologia",
            "TITLE:Diretora",
            "NOTE:primeira linha\\nsegunda\\, com vírgula\\; e ponto e vírgula \\\\ fim",
        ]))
        .unwrap();
        assert_eq!(contact.uid, "abc-1");
        assert_eq!(contact.name, "Ana Souza");
        assert_eq!(contact.first, "Ana");
        assert_eq!(contact.last, "Souza");
        assert_eq!(contact.nickname, "Aninha");
        assert_eq!(contact.organization, "Clínica Boa Vista");
        assert_eq!(contact.title, "Diretora");
        assert_eq!(
            contact.notes,
            "primeira linha\nsegunda, com vírgula; e ponto e vírgula \\ fim"
        );
    }

    #[test]
    fn a_missing_fn_is_built_from_n() {
        let contact = parse(&card(&["VERSION:4.0", "N:Souza;Ana;Maria;Dra.;Jr."])).unwrap();
        assert_eq!(contact.name, "Dra. Ana Maria Souza Jr.");
    }

    #[test]
    fn folded_lines_are_joined() {
        let contact =
            parse("BEGIN:VCARD\r\nVERSION:4.0\r\nNOTE:uma nota que\r\n  continua\r\n\tna outra\r\nEND:VCARD").unwrap();
        assert_eq!(contact.notes, "uma nota que continuana outra");
    }

    #[test]
    fn bare_newlines_are_accepted() {
        let contact = parse("BEGIN:VCARD\nVERSION:3.0\nFN:Ana\nEND:VCARD\n").unwrap();
        assert_eq!(contact.name, "Ana");
    }

    #[test]
    fn emails_are_ordered_by_pref_with_the_primary_first() {
        let contact = parse(&card(&[
            "VERSION:4.0",
            "EMAIL;TYPE=work:trabalho@example.com",
            "EMAIL;PREF=2:segundo@example.com",
            "EMAIL;TYPE=home;PREF=1:primeiro@example.com",
        ]))
        .unwrap();
        assert_eq!(
            contact.emails,
            ["primeiro@example.com", "segundo@example.com", "trabalho@example.com"]
        );
    }

    #[test]
    fn a_vcard3_pref_type_marks_the_primary_email() {
        let contact = parse(&card(&[
            "VERSION:3.0",
            "item1.EMAIL;TYPE=INTERNET:outro@example.com",
            "EMAIL;TYPE=INTERNET,HOME,pref:principal@example.com",
        ]))
        .unwrap();
        assert_eq!(contact.emails, ["principal@example.com", "outro@example.com"]);
    }

    #[test]
    fn phones_keep_their_numbers_and_drop_the_tel_scheme() {
        let contact = parse(&card(&[
            "VERSION:4.0",
            "TEL;TYPE=cell:+55 62 99999-0000",
            "TEL;VALUE=uri;TYPE=\"voice,home\";PREF=1:tel:+55-62-3333-0000",
        ]))
        .unwrap();
        assert_eq!(contact.phones, ["+55-62-3333-0000", "+55 62 99999-0000"]);
    }

    #[test]
    fn the_address_becomes_one_line_without_empty_parts() {
        let contact = parse(&card(&[
            "VERSION:3.0",
            "ADR;TYPE=HOME:;;Rua 1\\, 200;Goiânia;GO;74000-000;Brasil",
        ]))
        .unwrap();
        assert_eq!(contact.address, "Rua 1, 200, Goiânia, GO, 74000-000, Brasil");
    }

    #[test]
    fn birthdays_in_every_form_become_iso_dates() {
        for (value, expected) in [
            ("BDAY:1990-05-17", "1990-05-17"),
            ("BDAY:19900517", "1990-05-17"),
            ("BDAY;VALUE=DATE:1990-05-17T00:00:00Z", "1990-05-17"),
            ("BDAY:--0517", "1604-05-17"),
            ("BDAY:--05-17", "1604-05-17"),
            ("BDAY;X-APPLE-OMIT-YEAR=1604:1604-05-17", "1604-05-17"),
            ("BDAY;VALUE=text:em maio", ""),
        ] {
            let contact = parse(&card(&["VERSION:4.0", value])).unwrap();
            assert_eq!(contact.birthday, expected, "{value}");
        }
    }

    #[test]
    fn quoted_printable_values_from_old_cards_are_decoded() {
        let contact = parse(
            "BEGIN:VCARD\r\nVERSION:2.1\r\nN;ENCODING=QUOTED-PRINTABLE;CHARSET=UTF-8:Concei=C3=A7=C3=A3o;Jo=C3=A3o;;;\r\n\
             NOTE;QUOTED-PRINTABLE;CHARSET=UTF-8:linha um que se=\r\n estende=0D=0Alinha dois\r\n\
             TEL;CELL;PREF:62999990000\r\nEND:VCARD\r\n",
        )
        .unwrap();
        assert_eq!(contact.last, "Conceição");
        assert_eq!(contact.first, "João");
        assert_eq!(contact.name, "João Conceição");
        assert_eq!(contact.notes, "linha um que se estende\r\nlinha dois");
        assert_eq!(contact.phones, ["62999990000"]);
    }

    #[test]
    fn latin1_quoted_printable_is_decoded() {
        let contact = parse(&card(&[
            "VERSION:2.1",
            "FN;ENCODING=QUOTED-PRINTABLE;CHARSET=ISO-8859-1:Jo=E3o",
        ]))
        .unwrap();
        assert_eq!(contact.name, "João");
    }

    fn sample() -> Contact {
        Contact {
            uid: "4f1d-77".into(),
            name: "Ana Souza".into(),
            first: "Ana".into(),
            last: "Souza".into(),
            nickname: "Aninha".into(),
            emails: vec!["ana@example.com".into(), "ana@trabalho.example.com".into()],
            phones: vec!["+55 62 99999-0000".into()],
            organization: "Clínica; Boa Vista".into(),
            title: "Diretora".into(),
            address: "Rua 1, 200, Goiânia".into(),
            birthday: "1990-05-17".into(),
            notes: "linha um\nlinha dois".into(),
        }
    }

    #[test]
    fn a_rendered_card_reads_back_the_same() {
        for version in [Version::V3, Version::V4] {
            assert_eq!(parse(&render(&sample(), version)), Some(sample()), "{version:?}");
        }
    }

    #[test]
    fn vcard3_marks_the_primary_email_with_a_pref_type() {
        let text = render(&sample(), Version::V3);
        assert!(text.starts_with("BEGIN:VCARD\r\nVERSION:3.0\r\n"), "{text}");
        assert!(
            text.contains("\r\nEMAIL;TYPE=INTERNET,PREF:ana@example.com\r\n"),
            "{text}"
        );
        assert!(
            text.contains("\r\nEMAIL;TYPE=INTERNET:ana@trabalho.example.com\r\n"),
            "{text}"
        );
        assert!(text.contains("\r\nN:Souza;Ana;;;\r\n"), "{text}");
        assert!(text.contains("\r\nORG:Clínica\\; Boa Vista\r\n"), "{text}");
        assert!(text.contains("\r\nNOTE:linha um\\nlinha dois\r\n"), "{text}");
        assert!(text.contains("\r\nBDAY:1990-05-17\r\n"), "{text}");
        assert!(text.ends_with("END:VCARD\r\n"), "{text}");
    }

    #[test]
    fn vcard4_marks_the_primary_email_with_pref_1() {
        let text = render(&sample(), Version::V4);
        assert!(text.starts_with("BEGIN:VCARD\r\nVERSION:4.0\r\n"), "{text}");
        assert!(text.contains("\r\nEMAIL;PREF=1:ana@example.com\r\n"), "{text}");
        assert!(text.contains("\r\nEMAIL:ana@trabalho.example.com\r\n"), "{text}");
        assert!(text.contains("\r\nBDAY:19900517\r\n"), "{text}");
    }

    #[test]
    fn a_birthday_without_a_year_is_written_as_each_version_expects() {
        let contact = Contact {
            birthday: "1604-05-17".into(),
            ..sample()
        };
        assert!(render(&contact, Version::V4).contains("\r\nBDAY:--0517\r\n"));
        let v3 = render(&contact, Version::V3);
        assert!(v3.contains("\r\nBDAY;X-APPLE-OMIT-YEAR=1604:1604-05-17\r\n"), "{v3}");
        for version in [Version::V3, Version::V4] {
            assert_eq!(parse(&render(&contact, version)).unwrap().birthday, "1604-05-17");
        }
    }

    #[test]
    fn long_lines_are_folded_at_75_octets_without_splitting_a_character() {
        let contact = Contact {
            notes: "ã".repeat(100),
            ..sample()
        };
        let text = render(&contact, Version::V4);
        for line in text.split("\r\n") {
            assert!(line.len() <= 75, "{} octets: {line}", line.len());
        }
        assert_eq!(parse(&text).unwrap().notes, contact.notes);
    }

    #[test]
    fn an_empty_name_is_written_from_first_and_last() {
        let contact = Contact {
            uid: "u".into(),
            first: "Ana".into(),
            last: "Souza".into(),
            ..Contact::default()
        };
        let text = render(&contact, Version::V3);
        assert!(text.contains("\r\nFN:Ana Souza\r\n"), "{text}");
        assert!(!text.contains("EMAIL"), "{text}");
        assert!(!text.contains("BDAY"), "{text}");
    }
}
