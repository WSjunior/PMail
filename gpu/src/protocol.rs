//! The messages the app posts to the compose surface (`postMessage(text, "compose")`), one command each, and the
//! state the surface publishes back.
//!
//! A message is `<verb>:<argument>`:
//!
//! - `insert:<text>` types text at the caret, replacing the selection; `preedit:<text>` shows text an input method
//!   is still composing, and `preedit:` alone clears it.
//! - `key:<modifiers>:<key>` is a key the hidden text field heard, `<modifiers>` any of `c` (Control or Command),
//!   `s` (Shift) and `a` (Alt), and `<key>` the web's `KeyboardEvent.key`.
//! - `mark:bold|italic|underline|strike` toggles a mark; `color:`, `background:` take `#rrggbb` or nothing to
//!   clear, `size:` points or nothing, `family:` and `link:` a name or address or nothing.
//! - `block:bullet|ordered|quote` toggles a paragraph kind; `align:start|center|end|justify` aligns.
//! - `image:<data URL>` puts a PNG or JPEG in at the caret.
//! - `cut` deletes the selection (the app has copied it); `all` selects everything.

use std::fmt::Write as _;

use pmail_editor::{Align, Block, Change, Mark, Rgb};

/// A key with the modifiers held.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Key {
    /// The web's `KeyboardEvent.key`.
    pub(crate) name: String,
    pub(crate) control: bool,
    pub(crate) shift: bool,
    pub(crate) alt: bool,
}

/// What a message asks of the editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Command {
    Insert(String),
    Preedit(String),
    Key(Key),
    Style(Change),
    Block(Block),
    Align(Align),
    Cut,
    SelectAll,
    /// A picture to put in at the caret, as a `data:` URL.
    Image(String),
    /// A paste, with its plain text; the surface reads the clipboard's HTML for the formatting where it can.
    Paste(String),
}

/// The command `message` names, or none for one the surface does not know.
pub(crate) fn parse(message: &str) -> Option<Command> {
    let (verb, argument) = message.split_once(':').unwrap_or((message, ""));
    let optional = |value: &str| (!value.is_empty()).then(|| value.to_owned());
    Some(match verb {
        "insert" => Command::Insert(argument.to_owned()),
        "preedit" => Command::Preedit(argument.to_owned()),
        "key" => {
            let (modifiers, key) = argument.split_once(':')?;
            Command::Key(Key {
                name: key.to_owned(),
                control: modifiers.contains('c'),
                shift: modifiers.contains('s'),
                alt: modifiers.contains('a'),
            })
        }
        "mark" => Command::Style(Change::Toggle(match argument {
            "bold" => Mark::Bold,
            "italic" => Mark::Italic,
            "underline" => Mark::Underline,
            "strike" => Mark::Strike,
            _ => return None,
        })),
        "color" => Command::Style(Change::Color(if argument.is_empty() {
            None
        } else {
            Some(hex(argument)?)
        })),
        "background" => Command::Style(Change::Background(if argument.is_empty() {
            None
        } else {
            Some(hex(argument)?)
        })),
        "size" => Command::Style(Change::Size(if argument.is_empty() {
            None
        } else {
            Some(argument.parse().ok()?)
        })),
        "family" => Command::Style(Change::Family(optional(argument))),
        "link" => Command::Style(Change::Link(optional(argument))),
        "block" => Command::Block(match argument {
            "bullet" => Block::Bullet,
            "ordered" => Block::Ordered,
            "quote" => Block::Quote,
            _ => return None,
        }),
        "align" => Command::Align(match argument {
            "start" => Align::Start,
            "center" => Align::Center,
            "end" => Align::End,
            "justify" => Align::Justify,
            _ => return None,
        }),
        "image" => Command::Image(argument.to_owned()),
        "paste" => Command::Paste(argument.to_owned()),
        "cut" => Command::Cut,
        "all" => Command::SelectAll,
        _ => return None,
    })
}

/// `#rrggbb` as a color.
fn hex(text: &str) -> Option<Rgb> {
    let hex = text.strip_prefix('#').filter(|hex| hex.len() == 6)?;
    let channel = |at: usize| u8::from_str_radix(hex.get(at..at + 2)?, 16).ok();
    Some(Rgb(channel(0)?, channel(2)?, channel(4)?))
}

/// Appends `text` as a JSON string, quotes included.
pub(crate) fn json_string(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if u32::from(c) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insert_keeps_its_text_whole() {
        assert_eq!(parse("insert:a:b"), Some(Command::Insert("a:b".into())));
    }

    #[test]
    fn a_key_carries_its_modifiers() {
        let key = Key {
            name: "ArrowLeft".into(),
            control: true,
            shift: true,
            alt: false,
        };
        assert_eq!(parse("key:cs:ArrowLeft"), Some(Command::Key(key)));
    }

    #[test]
    fn a_key_named_colon_survives() {
        let key = Key {
            name: ":".into(),
            control: false,
            shift: true,
            alt: false,
        };
        assert_eq!(parse("key:s::"), Some(Command::Key(key)));
    }

    #[test]
    fn a_color_reads_hex() {
        assert_eq!(
            parse("color:#d03030"),
            Some(Command::Style(Change::Color(Some(Rgb(0xd0, 0x30, 0x30)))))
        );
    }

    #[test]
    fn an_empty_color_clears_it() {
        assert_eq!(parse("background:"), Some(Command::Style(Change::Background(None))));
    }

    #[test]
    fn a_malformed_color_is_no_command() {
        assert_eq!(parse("color:red"), None);
    }

    #[test]
    fn an_unknown_verb_is_no_command() {
        assert_eq!(parse("explode:now"), None);
    }

    #[test]
    fn json_strings_escape_quotes_and_controls() {
        let mut out = String::new();
        json_string(&mut out, "a\"b\\c\nd\u{1}");
        assert_eq!(out, r#""a\"b\\c\nd\u0001""#);
    }
}
