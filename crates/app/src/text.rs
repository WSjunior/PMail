//! Text as PMail writes it: a message's HTML as plain words for the search index (no tags, no scripts or styles,
//! entities decoded), and counts in words.

/// `n` with its noun, singular for one: "1 não lida", "3 não lidas".
#[must_use]
pub fn plural<N: Copy + std::fmt::Display + PartialEq + From<u8>>(n: N, one: &str, many: &str) -> String {
    if n == N::from(1) {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

/// The visible text of `html`, words separated by single spaces.
#[must_use]
pub fn plain(html: &str) -> String {
    let mut out = String::with_capacity(html.len() / 2);
    let mut rest = html;
    while let Some(at) = rest.find('<') {
        out.push_str(&rest[..at]);
        out.push(' ');
        rest = &rest[at..];
        let lower = rest.get(..8).unwrap_or(rest).to_ascii_lowercase();
        // What a script or a style holds is not text.
        let skip_to = ["<script", "<style"]
            .iter()
            .find(|tag| lower.starts_with(**tag))
            .map(|tag| format!("</{}", &tag[1..]));
        rest = match skip_to {
            Some(end) => rest
                .to_ascii_lowercase()
                .find(&end)
                .and_then(|i| rest[i..].find('>').map(|j| &rest[i + j + 1..]))
                .unwrap_or(""),
            None => rest.find('>').map_or("", |j| &rest[j + 1..]),
        };
    }
    out.push_str(rest);
    decode(&out).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The common named entities and every numeric one.
/// The visible text of `html` for reading: each paragraph, line break, list item or table row on a line of its own.
#[must_use]
pub fn readable(html: &str) -> String {
    const BLOCKS: [&str; 16] = [
        "br",
        "p",
        "div",
        "tr",
        "li",
        "h1",
        "h2",
        "h3",
        "h4",
        "h5",
        "h6",
        "table",
        "blockquote",
        "ul",
        "ol",
        "hr",
    ];
    // A mark before every block tag that `plain` keeps as a letter, and that becomes the line break afterwards.
    const BREAK: char = '\u{1}';
    let mut marked = String::with_capacity(html.len() + 64);
    let mut rest = html;
    while let Some(at) = rest.find('<') {
        marked.push_str(&rest[..at]);
        let tag = rest[at + 1..].trim_start_matches('/');
        let name: String = tag.chars().take_while(char::is_ascii_alphanumeric).collect();
        if BLOCKS.contains(&name.to_ascii_lowercase().as_str()) {
            marked.push(BREAK);
        }
        marked.push('<');
        rest = &rest[at + 1..];
    }
    marked.push_str(rest);
    plain(&marked)
        .split(BREAK)
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn decode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        // A byte search: the cut at 12 may fall inside a character, and `;` never does.
        let Some(end) = rest.as_bytes()[..rest.len().min(12)].iter().position(|&b| b == b';') else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let name = &rest[1..end];
        let ch = match name {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            _ => name
                .strip_prefix("#x")
                .or_else(|| name.strip_prefix("#X"))
                .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                .or_else(|| name.strip_prefix('#').and_then(|dec| dec.parse().ok()))
                .and_then(char::from_u32),
        };
        if let Some(ch) = ch {
            out.push(ch);
            rest = &rest[end + 1..];
        } else {
            out.push('&');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::{plain, readable};

    #[test]
    fn readable_text_keeps_paragraphs_and_line_breaks_apart() {
        assert_eq!(readable("<p>Olá</p><p>mundo<br>tudo</p>"), "Olá\nmundo\ntudo");
    }

    #[test]
    fn tags_go_and_words_stay_apart() {
        assert_eq!(plain("<p>Olá</p><p>mundo</p>"), "Olá mundo");
    }

    #[test]
    fn a_style_holds_no_text() {
        assert_eq!(plain("<style>p { color: red }</style><p>oi</p>"), "oi");
    }

    #[test]
    fn entities_are_decoded() {
        assert_eq!(plain("Caf&eacute; &amp; p&#227;o"), "Caf&eacute; & pão");
    }

    #[test]
    fn an_ampersand_before_wide_characters_is_kept() {
        assert_eq!(plain("A & B “citação” ❤️ fim"), "A & B “citação” ❤️ fim");
    }
}
