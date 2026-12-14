use pmail_editor::{Change, Document, Mark};

fn typed(text: &str) -> Document {
    let mut document = Document::default();
    document.insert(0, text);
    document
}

#[test]
fn bold_wraps_the_selected_words() {
    let mut document = typed("um dois");
    document.apply(3..7, &Change::Toggle(Mark::Bold));
    assert_eq!(document.to_html(), "<div>um <b>dois</b></div>");
}

#[test]
fn bold_on_bold_text_removes_it() {
    let mut document = typed("um dois");
    document.apply(0..7, &Change::Toggle(Mark::Bold));
    document.apply(3..7, &Change::Toggle(Mark::Bold));
    assert_eq!(document.to_html(), "<div><b>um </b>dois</div>");
}

#[test]
fn bold_over_partly_bold_text_makes_all_of_it_bold() {
    let mut document = typed("um dois");
    document.apply(3..7, &Change::Toggle(Mark::Bold));
    document.apply(0..7, &Change::Toggle(Mark::Bold));
    assert_eq!(document.to_html(), "<div><b>um dois</b></div>");
}

#[test]
fn typing_after_bold_text_continues_it() {
    let mut document = typed("um");
    document.apply(0..2, &Change::Toggle(Mark::Bold));
    document.insert(2, "a");
    assert_eq!(document.to_html(), "<div><b>uma</b></div>");
}

#[test]
fn typing_at_a_paragraph_start_takes_the_style_after_it() {
    let mut document = typed("um");
    document.apply(0..2, &Change::Toggle(Mark::Italic));
    document.insert(0, "x");
    assert_eq!(document.to_html(), "<div><i>xum</i></div>");
}

#[test]
fn deleting_across_styles_keeps_what_remains() {
    let mut document = typed("abcdef");
    document.apply(0..3, &Change::Toggle(Mark::Bold));
    document.delete(2..4);
    assert_eq!(document.to_html(), "<div><b>ab</b>ef</div>");
}

#[test]
fn marks_nest_in_a_fixed_order() {
    let mut document = typed("x");
    for mark in [Mark::Strike, Mark::Underline, Mark::Italic, Mark::Bold] {
        document.apply(0..1, &Change::Toggle(mark));
    }
    assert_eq!(document.to_html(), "<div><b><i><u><s>x</s></u></i></b></div>");
}
