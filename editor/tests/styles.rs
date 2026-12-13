use pmail_editor::{Change, Document, Mark, Rgb, Style};

fn typed(text: &str) -> Document {
    let mut document = Document::default();
    document.insert(0, text);
    document
}

#[test]
fn a_color_becomes_a_span() {
    let mut document = typed("x");
    document.apply(0..1, &Change::Color(Some(Rgb(0xd0, 0x30, 0x30))));
    assert_eq!(document.to_html(), r#"<div><span style="color:#d03030">x</span></div>"#);
}

#[test]
fn clearing_a_color_leaves_plain_text() {
    let mut document = typed("x");
    document.apply(0..1, &Change::Color(Some(Rgb(0xd0, 0x30, 0x30))));
    document.apply(0..1, &Change::Color(None));
    assert_eq!(document.to_html(), "<div>x</div>");
}

#[test]
fn valued_styles_share_one_span() {
    let mut document = typed("x");
    document.apply(0..1, &Change::Family(Some("Times New Roman".into())));
    document.apply(0..1, &Change::Size(Some(18)));
    document.apply(0..1, &Change::Background(Some(Rgb(0xff, 0xee, 0x00))));
    document.apply(0..1, &Change::Color(Some(Rgb(0, 0, 0))));
    assert_eq!(
        document.to_html(),
        r#"<div><span style="color:#000000;background-color:#ffee00;font-size:18px;font-family:'Times New Roman'">x</span></div>"#
    );
}

#[test]
fn a_link_wraps_the_styled_text() {
    let mut document = typed("x");
    document.apply(0..1, &Change::Toggle(Mark::Bold));
    document.apply(0..1, &Change::Link(Some("https://a.b/?x=1&y=\"2\"".into())));
    assert_eq!(
        document.to_html(),
        r#"<div><a href="https://a.b/?x=1&amp;y=&quot;2&quot;"><b>x</b></a></div>"#
    );
}

#[test]
fn a_family_name_cannot_close_its_quotes() {
    let mut document = typed("x");
    document.apply(0..1, &Change::Family(Some("A'\";B".into())));
    assert_eq!(
        document.to_html(),
        r#"<div><span style="font-family:'AB'">x</span></div>"#
    );
}

#[test]
fn a_style_toggles_a_mark_on_itself() {
    let mut style = Style::default();
    style.apply(&Change::Toggle(Mark::Italic));
    assert!(style.italic);
}

#[test]
fn a_style_takes_a_valued_change() {
    let mut style = Style::default();
    style.apply(&Change::Size(Some(20)));
    assert_eq!(style.size, Some(20));
}
