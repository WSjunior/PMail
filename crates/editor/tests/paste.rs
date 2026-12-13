//! Formatted text pasted from another app: its HTML read into a document, and that document pasted into the draft.

use pmail_editor::{Align, Block, Document, Image, Rgb};

fn read(html: &str) -> Document {
    Document::from_html(html, |_| None)
}

fn blocks(document: &Document) -> Vec<Block> {
    document.paragraphs().map(|(_, p)| p.block).collect()
}

#[test]
fn plain_text_reads_as_one_paragraph() {
    assert_eq!(read("Olá mundo").to_html(), "<div>Olá mundo</div>");
}

#[test]
fn bold_and_italic_tags_read_as_marks() {
    let document = read("<b>a</b><i>b</i><strong>c</strong><em>d</em><u>e</u><del>f</del>");
    assert_eq!(
        document.to_html(),
        "<div><b>a</b><i>b</i><b>c</b><i>d</i><u>e</u><s>f</s></div>"
    );
}

#[test]
fn inline_css_reads_as_style() {
    let document = read(r#"<span style="font-weight: 700; color: rgb(255, 0, 0)">x</span>"#);
    assert_eq!(
        document.to_html(),
        r#"<div><span style="color:#ff0000"><b>x</b></span></div>"#
    );
}

#[test]
fn css_sizes_in_points_read_as_pixels() {
    let document = read(r#"<span style="font-size:12pt">x</span>"#);
    let (_, style) = document.runs().next().unwrap();
    assert_eq!(style.size, Some(16));
}

#[test]
fn the_first_font_family_is_kept() {
    let document = read(r#"<span style="font-family: 'Times New Roman', serif">x</span>"#);
    let (_, style) = document.runs().next().unwrap();
    assert_eq!(style.family.as_deref(), Some("Times New Roman"));
}

#[test]
fn highlight_and_short_hex_colors_are_read() {
    let document = read(r#"<span style="background-color:#ff0;color:#123456">x</span>"#);
    let (_, style) = document.runs().next().unwrap();
    assert_eq!(
        (style.color, style.background),
        (Some(Rgb(0x12, 0x34, 0x56)), Some(Rgb(255, 255, 0)))
    );
}

#[test]
fn links_keep_their_address() {
    let document = read(r#"<a href="https://exact.dev/a?b=1&amp;c=2">site</a>"#);
    let (_, style) = document.runs().next().unwrap();
    assert_eq!(style.link.as_deref(), Some("https://exact.dev/a?b=1&c=2"));
}

#[test]
fn divs_are_lines_and_paragraphs_are_set_apart_by_a_blank_line() {
    assert_eq!(read("<div>um</div><div>dois</div>").text(), "um\ndois");
    assert_eq!(read("<p>um</p><p>dois</p>").text(), "um\n\ndois");
}

#[test]
fn a_line_break_tag_breaks_the_line() {
    assert_eq!(read("a<br>b<br/>c").text(), "a\nb\nc");
}

#[test]
fn whitespace_collapses_as_a_browser_shows_it() {
    assert_eq!(
        read("<div>\n  um   dois\n</div>\n<div> três</div>").text(),
        "um dois\ntrês"
    );
}

#[test]
fn entities_are_decoded() {
    assert_eq!(
        read("&amp; &lt;b&gt; &#233; &#xe7; &atilde;o&nbsp;x").text(),
        "& <b> é ç ão\u{a0}x"
    );
}

#[test]
fn list_items_read_as_list_paragraphs() {
    let document = read("<ul><li>a</li><li>b</li></ul><ol><li>c</li></ol>");
    assert_eq!(document.text(), "a\nb\nc");
    assert_eq!(blocks(&document), [Block::Bullet, Block::Bullet, Block::Ordered]);
}

#[test]
fn a_blockquote_reads_as_quoted_paragraphs() {
    let document = read("<blockquote><div>a</div><div>b</div></blockquote><div>c</div>");
    assert_eq!(blocks(&document), [Block::Quote, Block::Quote, Block::Paragraph]);
}

#[test]
fn text_align_reads_as_paragraph_alignment() {
    let document = read(r#"<p style="text-align:center">c</p>"#);
    let aligns: Vec<Align> = document.paragraphs().map(|(_, p)| p.align).collect();
    assert_eq!(aligns, [Align::Center]);
}

#[test]
fn only_the_copied_fragment_is_read() {
    let html = "<html><body>\n<!--StartFragment--><b>x</b><!--EndFragment-->\n</body></html>";
    assert_eq!(read(html).to_html(), "<div><b>x</b></div>");
}

#[test]
fn head_styles_and_scripts_are_not_text() {
    let html =
        "<html><head><style>p{color:red}</style><title>t</title></head><body><script>1<2</script>oi</body></html>";
    assert_eq!(read(html).text(), "oi");
}

#[test]
fn images_take_the_size_the_caller_gives() {
    let document = Document::from_html(r#"a<img src="data:image/png;base64,AAAA" width="10">b"#, |source| {
        (source == "data:image/png;base64,AAAA").then_some((2, 1))
    });
    let image = document.runs().find_map(|(_, style)| style.image.clone());
    assert_eq!(
        image,
        Some(Image {
            source: "data:image/png;base64,AAAA".into(),
            width: 2,
            height: 1
        })
    );
}

#[test]
fn images_the_caller_cannot_show_are_left_out() {
    assert_eq!(read(r#"a<img src="https://example.com/x.png">b"#).text(), "ab");
}

#[test]
fn a_pasted_document_splits_the_paragraph_it_lands_in() {
    let mut document = Document::default();
    document.insert(0, "ab");
    document.paste(1, &read("<b>x</b><ul><li>y</li></ul>"));
    assert_eq!(document.to_html(), "<div>a<b>x</b></div><ul><li>yb</li></ul>");
}

#[test]
fn a_pasted_list_keeps_its_first_item_in_an_empty_paragraph() {
    let mut document = Document::default();
    document.paste(0, &read("<ol><li>a</li><li>b</li></ol>"));
    assert_eq!(blocks(&document), [Block::Ordered, Block::Ordered]);
}
