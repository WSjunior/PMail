use pmail_app::body::{Painted, paint};

const LINE: &str = "<p style=\"margin:0;font-size:16px;line-height:20px\">Olá</p>";

/// Counts the pixels that are not the page's white background.
fn inked(painted: &Painted) -> usize {
    painted
        .bgra
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|[blue, green, red, _]| [*blue, *green, *red] != [255, 255, 255])
        .count()
}

#[test]
fn paint_should_fill_the_requested_width_in_device_pixels() {
    let painted = paint(LINE, 400., 1.5);

    assert_eq!(painted.width, 600);
}

#[test]
fn paint_should_be_as_tall_as_its_content() {
    let painted = paint(&format!("<body style=\"margin:0\">{}</body>", LINE.repeat(3)), 400., 1.);

    assert_eq!(painted.height, 60);
}

#[test]
fn paint_should_draw_the_text() {
    let painted = paint(LINE, 400., 1.);

    assert!(inked(&painted) > 0, "the body painted blank");
}

#[test]
fn paint_should_hand_gpui_blue_and_red_swapped() {
    let painted = paint(
        "<body style=\"margin:0\"><div style=\"height:10px;background:#ff0000\"></div></body>",
        10.,
        1.,
    );

    assert_eq!(painted.bgra[..4], [0, 0, 255, 255]);
}

#[test]
fn paint_should_lay_an_empty_body_on_white() {
    let painted = paint("<body style=\"margin:0;height:20px\"></body>", 40., 1.);

    assert_eq!(inked(&painted), 0);
}

#[test]
fn from_text_should_escape_markup_in_the_text() {
    let html = pmail_app::body::from_text("1 < 2 & <b>");

    assert!(html.contains("1 &lt; 2 &amp; &lt;b&gt;"), "{html}");
}
