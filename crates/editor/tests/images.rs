use pmail_editor::{Document, Image};

fn image() -> Image {
    Image {
        source: "data:image/png;base64,AAAA".into(),
        width: 40,
        height: 20,
    }
}

#[test]
fn an_image_becomes_an_img_with_its_size() {
    let mut document = Document::default();
    document.insert(0, "ab");
    document.insert_image(1, image());
    assert_eq!(
        document.to_html(),
        r#"<div>a<img src="data:image/png;base64,AAAA" width="40" height="20" alt="">b</div>"#
    );
}

#[test]
fn text_typed_after_an_image_is_text() {
    let mut document = Document::default();
    document.insert_image(0, image());
    document.insert(document.text().len(), "x");
    assert!(document.to_html().ends_with(r#"alt="">x</div>"#));
}

#[test]
fn an_image_stands_for_one_character_of_the_text() {
    let mut document = Document::default();
    document.insert_image(0, image());
    assert_eq!(document.text(), "\u{fffc}");
}

#[test]
fn deleting_an_image_removes_it() {
    let mut document = Document::default();
    document.insert(0, "ab");
    document.insert_image(1, image());
    document.delete(1..4);
    assert_eq!(document.to_html(), "<div>ab</div>");
}
