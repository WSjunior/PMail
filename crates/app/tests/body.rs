use pmail_app::body::{Link, Painted, paint};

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

/// The pixel at `(x, y)`, as GPUI's blue, green and red.
fn pixel(painted: &Painted, x: u32, y: u32) -> [u8; 3] {
    let at = ((y * painted.width + x) * 4) as usize;
    [painted.bgra[at], painted.bgra[at + 1], painted.bgra[at + 2]]
}

#[test]
fn a_body_wider_than_the_pane_should_shrink_to_show_its_right_edge() {
    // A 900px-wide newsletter whose last 20px are black, in a 600px pane.
    let html = "<body style=\"margin:0\"><div style=\"width:900px;height:10px\">\
                <div style=\"margin-left:880px;width:20px;height:10px;background:#000\"></div></div></body>";

    let painted = paint(html, 600., 1.);

    assert_eq!(pixel(&painted, 599, 2), [0, 0, 0]);
}

#[test]
fn a_body_that_fits_should_keep_its_size() {
    let html = "<body style=\"margin:0\"><div style=\"width:100px;height:10px;background:#000\"></div></body>";

    let painted = paint(html, 600., 1.);

    assert_eq!(
        (pixel(&painted, 99, 2), pixel(&painted, 101, 2)),
        ([0, 0, 0], [255, 255, 255])
    );
}

#[test]
fn a_narrow_pane_should_keep_the_desktop_layout_of_a_responsive_mail() {
    // Responsive mail turns its table cells into blocks below 640px; the reader shows the desktop layout instead.
    let html = "<style>@media only screen and (max-width: 640px) { th.small-12 { display: inline-block !important } }\
                </style><body style=\"margin:0\"><table cellspacing=\"0\" cellpadding=\"0\"><tr><th class=\"small-12\">\
                <div style=\"width:40px;height:40px;background:#000\"></div></th></tr></table></body>";

    let painted = paint(html, 600., 1.);

    assert_eq!(pixel(&painted, 20, 20), [0, 0, 0]);
}

#[test]
fn a_table_overflowing_a_full_width_table_should_shrink_to_show_its_right_edge() {
    // A 900px-wide table whose last 20px are black, inside a full-width one, in a 600px pane: mail centers its
    // fixed-width content that way.
    let html = "<body style=\"margin:0\"><table cellspacing=\"0\" cellpadding=\"0\" style=\"width:100%\"><tr><td>\
                <table cellspacing=\"0\" cellpadding=\"0\" style=\"width:900px\"><tr><td style=\"height:10px\"></td>\
                <td style=\"width:20px;background:#000\"></td></tr></table></td></tr></table></body>";

    let painted = paint(html, 600., 1.);

    assert_eq!(pixel(&painted, 599, 2), [0, 0, 0]);
}

#[test]
fn paint_should_list_a_link_with_its_area() {
    let html = "<body style=\"margin:0\"><a href=\"https://exemplo.com/fatura\" \
                style=\"display:block;width:120px;height:30px\">Veja a fatura</a></body>";

    let painted = paint(html, 600., 2.);

    assert_eq!(
        painted.links,
        [Link {
            x: 0.,
            y: 0.,
            width: 120.,
            height: 30.,
            href: "https://exemplo.com/fatura".to_owned(),
        }]
    );
}

#[test]
fn paint_should_place_a_link_where_the_shrunk_body_shows_it() {
    // A 1200px-wide body in a 600px pane shows at half size.
    let html = "<body style=\"margin:0\"><div style=\"width:1200px\"><a href=\"https://exemplo.com\" \
                style=\"display:block;margin-left:600px;width:100px;height:20px\">x</a></div></body>";

    let painted = paint(html, 600., 1.);

    let link = &painted.links[0];
    assert_eq!((link.x, link.y, link.width, link.height), (300., 0., 50., 10.));
}

#[test]
fn paint_should_leave_out_a_link_that_runs_script() {
    let html = "<a href=\"javascript:alert(1)\">x</a><a href=\"mailto:alguem@exemplo.com\">y</a>";

    let painted = paint(html, 600., 1.);

    let hrefs: Vec<_> = painted.links.iter().map(|l| l.href.as_str()).collect();
    assert_eq!(hrefs, ["mailto:alguem@exemplo.com"]);
}

#[test]
fn a_very_wide_body_should_shrink_no_further_than_half() {
    // A 4000px spacer would leave the text a pixel tall: the body stops at half size and its excess is cut.
    let html = "<body style=\"margin:0\"><div style=\"width:4000px;height:1px\"></div>\
                <div style=\"width:40px;height:20px;background:#000\"></div></body>";

    let painted = paint(html, 600., 1.);

    assert_eq!(
        (pixel(&painted, 19, 5), pixel(&painted, 21, 5)),
        ([0, 0, 0], [255, 255, 255])
    );
}

#[test]
fn media_named_in_the_text_should_leave_the_text_alone() {
    // "@media" with "max-width" in a message's words, and a brace much later, is not CSS.
    let html = "<body style=\"margin:0\"><p>Use @media e max-width no seu CSS:</p>\
                <div style=\"width:40px;height:40px;background:#000\"></div><p>{ fim }</p></body>";

    let painted = paint(html, 600., 1.);

    assert!(
        painted
            .bgra
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[..3] == [0, 0, 0])
            .count()
            >= 1600
    );
}
