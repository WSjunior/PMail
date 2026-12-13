use pmail_editor::Document;

fn typed(text: &str) -> Document {
    let mut document = Document::default();
    document.insert(0, text);
    document
}

#[test]
fn each_line_becomes_a_div() {
    assert_eq!(typed("Olá\nmundo").to_html(), "<div>Olá</div><div>mundo</div>");
}

#[test]
fn an_empty_paragraph_keeps_its_line() {
    assert_eq!(typed("a\n\nb").to_html(), "<div>a</div><div><br></div><div>b</div>");
}

#[test]
fn markup_characters_are_escaped() {
    assert_eq!(
        typed("1 < 2 & \"x\"").to_html(),
        "<div>1 &lt; 2 &amp; &quot;x&quot;</div>"
    );
}
