use pmail_editor::{Align, Block, Document};

fn typed(text: &str) -> Document {
    let mut document = Document::default();
    document.insert(0, text);
    document
}

#[test]
fn bulleted_paragraphs_become_one_list() {
    let mut document = typed("a\nb\nc");
    document.toggle_block(0..3, Block::Bullet);
    assert_eq!(document.to_html(), "<ul><li>a</li><li>b</li></ul><div>c</div>");
}

#[test]
fn a_numbered_list_after_a_bulleted_one_is_its_own_list() {
    let mut document = typed("a\nb");
    document.toggle_block(0..0, Block::Bullet);
    document.toggle_block(2..2, Block::Ordered);
    assert_eq!(document.to_html(), "<ul><li>a</li></ul><ol><li>b</li></ol>");
}

#[test]
fn bullets_on_a_bulleted_list_turn_it_back_into_paragraphs() {
    let mut document = typed("a\nb");
    document.toggle_block(0..3, Block::Bullet);
    document.toggle_block(0..3, Block::Bullet);
    assert_eq!(document.to_html(), "<div>a</div><div>b</div>");
}

#[test]
fn quoted_paragraphs_share_one_blockquote() {
    let mut document = typed("a\nb");
    document.toggle_block(0..3, Block::Quote);
    assert_eq!(
        document.to_html(),
        r#"<blockquote style="margin:0 0 0 0.8ex;border-left:1px solid #ccc;padding-left:1ex"><div>a</div><div>b</div></blockquote>"#
    );
}

#[test]
fn an_alignment_styles_its_paragraph() {
    let mut document = typed("a\nb");
    document.set_align(2..3, Align::Center);
    assert_eq!(
        document.to_html(),
        r#"<div>a</div><div style="text-align:center">b</div>"#
    );
}

#[test]
fn a_line_break_in_a_list_item_starts_another_item() {
    let mut document = typed("ab");
    document.toggle_block(0..0, Block::Bullet);
    document.insert(1, "\n");
    assert_eq!(document.to_html(), "<ul><li>a</li><li>b</li></ul>");
}

#[test]
fn joining_two_paragraphs_keeps_the_first_ones_kind() {
    let mut document = typed("a\nb");
    document.toggle_block(2..2, Block::Bullet);
    document.delete(1..2);
    assert_eq!(document.to_html(), "<div>ab</div>");
}

#[test]
fn an_empty_list_item_keeps_its_line() {
    let mut document = typed("");
    document.toggle_block(0..0, Block::Bullet);
    assert_eq!(document.to_html(), "<ul><li><br></li></ul>");
}
