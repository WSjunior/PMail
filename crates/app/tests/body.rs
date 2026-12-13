use pmail_app::body::{Item, Link, Page, Rgba, Shape, page};

const LINE: &str = "<p style=\"margin:0;font-size:16px;line-height:20px\">Olá</p>";
const BLACK: Rgba = Rgba {
    r: 0,
    g: 0,
    b: 0,
    a: 255,
};

/// The color of the last box painted over `(x, y)`, as the reader shows it.
fn color_at(page: &Page, x: f32, y: f32) -> Option<Rgba> {
    page.items.iter().rev().find_map(|item| match item {
        Item::Fill {
            shape: Shape::Rect(r),
            color,
            clip,
        } if r.contains(x, y) && clip.is_none_or(|c| c.contains(x, y)) => Some(*color),
        _ => None,
    })
}

#[test]
fn page_should_be_as_tall_as_its_content() {
    let page = page(&format!("<body style=\"margin:0\">{}</body>", LINE.repeat(3)), 400.);

    assert_eq!(page.height, 60.);
}

#[test]
fn page_should_keep_the_words_as_text() {
    let page = page(LINE, 400.);

    assert_eq!(page.text, "Olá");
}

#[test]
fn a_link_inside_a_line_should_keep_each_word_once() {
    let page = page(
        "<p style=\"margin:0\">Caso não veja, clique <a href=\"https://x.com\">aqui</a> para ver.</p>",
        600.,
    );

    assert_eq!(page.text, "Caso não veja, clique aqui para ver.");
}

#[test]
fn text_should_sit_where_the_layout_put_it_at_its_size() {
    let page = page(&format!("<body style=\"margin:0\">{LINE}</body>"), 400.);

    let text = &page.texts[0];
    assert_eq!(
        (text.x, text.size, text.baseline > 0. && text.baseline < 20.),
        (0., 16., true)
    );
}

#[test]
fn text_should_name_the_font_it_was_laid_out_in() {
    let html = "<body style=\"margin:0\"><p style=\"font-family:Rubik;font-weight:700\">Olá</p></body>";

    let page = page(html, 400.);

    assert_eq!((page.texts[0].family.as_str(), page.texts[0].weight), ("Rubik", 700.));
}

#[test]
fn a_background_should_be_a_rectangle_of_its_color() {
    let page = page(
        "<body style=\"margin:0\"><div style=\"height:10px;width:10px;background:#ff0000\"></div></body>",
        10.,
    );

    assert_eq!(
        color_at(&page, 5., 5.),
        Some(Rgba {
            r: 255,
            g: 0,
            b: 0,
            a: 255
        })
    );
}

#[test]
fn an_empty_body_should_paint_nothing() {
    let page = page("<body style=\"margin:0;height:20px\"></body>", 40.);

    assert!(page.items.is_empty(), "{:?}", page.items);
}

#[test]
fn from_text_should_escape_markup_in_the_text() {
    let html = pmail_app::body::from_text("1 < 2 & <b>");

    assert!(html.contains("1 &lt; 2 &amp; &lt;b&gt;"), "{html}");
}

#[test]
fn a_body_wider_than_the_pane_should_shrink_to_show_its_right_edge() {
    // A 900px-wide newsletter whose last 20px are black, in a 600px pane.
    let html = "<body style=\"margin:0\"><div style=\"width:900px;height:10px\">\
                <div style=\"margin-left:880px;width:20px;height:10px;background:#000\"></div></div></body>";

    let page = page(html, 600.);

    assert_eq!(color_at(&page, 599., 2.), Some(BLACK));
}

#[test]
fn a_body_that_fits_should_keep_its_size() {
    let html = "<body style=\"margin:0\"><div style=\"width:100px;height:10px;background:#000\"></div></body>";

    let page = page(html, 600.);

    assert_eq!(
        (color_at(&page, 99., 2.), color_at(&page, 101., 2.)),
        (Some(BLACK), None)
    );
}

#[test]
fn a_narrow_pane_should_keep_the_desktop_layout_of_a_responsive_mail() {
    // Responsive mail turns its table cells into blocks below 640px; the reader shows the desktop layout instead.
    let html = "<style>@media only screen and (max-width: 640px) { th.small-12 { display: inline-block !important } }\
                </style><body style=\"margin:0\"><table cellspacing=\"0\" cellpadding=\"0\"><tr><th class=\"small-12\">\
                <div style=\"width:40px;height:40px;background:#000\"></div></th></tr></table></body>";

    let page = page(html, 600.);

    assert_eq!(color_at(&page, 20., 20.), Some(BLACK));
}

#[test]
fn a_table_overflowing_a_full_width_table_should_shrink_to_show_its_right_edge() {
    // A 900px-wide table whose last 20px are black, inside a full-width one, in a 600px pane: mail centers its
    // fixed-width content that way.
    let html = "<body style=\"margin:0\"><table cellspacing=\"0\" cellpadding=\"0\" style=\"width:100%\"><tr><td>\
                <table cellspacing=\"0\" cellpadding=\"0\" style=\"width:900px\"><tr><td style=\"height:10px\"></td>\
                <td style=\"width:20px;background:#000\"></td></tr></table></td></tr></table></body>";

    let page = page(html, 600.);

    assert_eq!(color_at(&page, 599., 2.), Some(BLACK));
}

#[test]
fn a_shrunk_body_should_shrink_its_text_too() {
    let html = "<body style=\"margin:0\"><div style=\"width:1200px;font-size:20px\">Olá</div></body>";

    let page = page(html, 600.);

    assert_eq!(page.texts[0].size, 10.);
}

#[test]
fn page_should_list_a_link_with_its_area() {
    let html = "<body style=\"margin:0\"><a href=\"https://exemplo.com/fatura\" \
                style=\"display:block;width:120px;height:30px\">Veja a fatura</a></body>";

    let page = page(html, 600.);

    assert_eq!(
        page.links,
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
fn page_should_place_a_link_where_the_shrunk_body_shows_it() {
    // A 1200px-wide body in a 600px pane shows at half size.
    let html = "<body style=\"margin:0\"><div style=\"width:1200px\"><a href=\"https://exemplo.com\" \
                style=\"display:block;margin-left:600px;width:100px;height:20px\">x</a></div></body>";

    let page = page(html, 600.);

    let link = &page.links[0];
    assert_eq!((link.x, link.y, link.width, link.height), (300., 0., 50., 10.));
}

#[test]
fn page_should_leave_out_a_link_that_runs_script() {
    let html = "<a href=\"javascript:alert(1)\">x</a><a href=\"mailto:alguem@exemplo.com\">y</a>";

    let page = page(html, 600.);

    let hrefs: Vec<_> = page.links.iter().map(|l| l.href.as_str()).collect();
    assert_eq!(hrefs, ["mailto:alguem@exemplo.com"]);
}

#[test]
fn a_very_wide_body_should_shrink_no_further_than_half() {
    // A 4000px spacer would leave the text a pixel tall: the body stops at half size and its excess is cut.
    let html = "<body style=\"margin:0\"><div style=\"width:4000px;height:1px\"></div>\
                <div style=\"width:40px;height:20px;background:#000\"></div></body>";

    let page = page(html, 600.);

    assert_eq!(
        (color_at(&page, 19., 5.), color_at(&page, 21., 5.)),
        (Some(BLACK), None)
    );
}

#[test]
fn media_named_in_the_text_should_leave_the_text_alone() {
    // "@media" with "max-width" in a message's words, and a brace much later, is not CSS.
    let html = "<body style=\"margin:0\"><p>Use @media e max-width no seu CSS:</p>\
                <div style=\"width:40px;height:40px;background:#000\"></div><p>{ fim }</p></body>";

    let page = page(html, 600.);

    assert!(page.text.contains("{ fim }"), "{}", page.text);
}

const TWO: &str = "<body style=\"margin:0;font-size:16px;line-height:20px\"><p style=\"margin:0\">Bom dia</p>\
                   <p style=\"margin:0\">mundo</p></body>";

#[test]
fn dragging_from_the_first_word_to_past_the_last_should_select_every_line() {
    let page = page(TWO, 400.);

    let (from, to) = (page.index_at(0., 10.), page.index_at(390., 30.));

    assert_eq!(&page.text[from..to], "Bom dia\nmundo");
}

#[test]
fn a_point_below_the_text_should_select_up_to_its_end() {
    let page = page(TWO, 400.);

    assert_eq!(page.index_at(0., 500.), page.text.len());
}

#[test]
fn a_double_click_should_take_the_whole_word() {
    let page = page(TWO, 400.);
    let inside_dia = page.text.find("dia").unwrap() + 1;

    let word = page.word_at(inside_dia);

    assert_eq!(&page.text[word], "dia");
}

#[test]
fn a_selection_should_be_lit_where_its_words_are() {
    let page = page(TWO, 400.);

    let lit = page.highlights(0..3);

    let first = &page.texts[0];
    assert_eq!(
        (lit.len(), lit[0].x, lit[0].y < first.baseline, lit[0].width > 0.),
        (1, first.x, true, true)
    );
}

#[test]
fn a_triple_click_should_take_the_paragraph_across_its_lines() {
    let page = page(
        "<body style=\"margin:0;font-size:16px\"><p>Antes</p><p style=\"width:120px\">um dois três quatro cinco seis</p>\
         <p>Depois</p></body>",
        400.,
    );
    let inside_tres = page.text.find("três").unwrap() + 1;

    let paragraph = page.paragraph_at(inside_tres);

    assert_eq!(&page.text[paragraph], "um dois três quatro cinco seis");
}

#[test]
fn a_line_break_should_copy_as_a_new_line() {
    let page = page("<p style=\"margin:0\">Linha um<br>Linha dois</p>", 400.);

    assert_eq!(page.text, "Linha um\nLinha dois");
}

#[test]
fn a_run_should_be_drawn_without_the_line_break_it_ends_in() {
    let page = page("<p style=\"margin:0\">Linha um<br>Linha dois</p>", 400.);

    let drawn: Vec<_> = page.texts.iter().map(|t| page.drawn(t).into_owned()).collect();

    assert!(drawn.iter().all(|d| !d.contains('\n')), "{drawn:?}");
}

#[test]
fn a_runs_highlight_should_cover_only_its_own_words() {
    let page = page(
        "<p style=\"margin:0\">Bom <a href=\"https://x.com\">dia</a> mundo</p>",
        400.,
    );
    let first = &page.texts[0];

    let lit = page.highlight(first, 0..page.text.len());

    let end = first.edges.last().unwrap().1;
    assert_eq!(lit.map(|r| (r.x, r.x + r.width)), Some((first.x, end)));
}

#[test]
fn the_same_word_at_two_sizes_in_a_shrunk_body_should_keep_each_ones_width() {
    let page = page(
        "<body style=\"margin:0;min-width:800px\"><p style=\"margin:0;font-size:40px\">Olá</p>\
         <p style=\"margin:0;font-size:10px\">Olá</p></body>",
        400.,
    );
    let width = |t: &pmail_app::body::Text| t.edges.last().unwrap().1 - t.x;

    let (big, small) = (width(&page.texts[0]), width(&page.texts[1]));

    assert!((big / small - 4.).abs() < 0.2, "{big} {small}");
}

#[test]
fn a_raised_part_of_a_line_should_copy_on_the_same_line() {
    let page = page("<p style=\"margin:0\">R$ 10<sup>00</sup> por mês</p>", 400.);

    assert_eq!(page.text, "R$ 1000 por mês");
}

#[test]
fn the_first_letters_of_a_right_to_left_word_should_be_lit_at_its_right() {
    let page = page("<p dir=\"rtl\" style=\"margin:0;font-size:16px\">שלום</p>", 400.);
    let word = &page.texts[0];
    let two_letters = "של".len();

    let lit = page
        .highlight(word, word.range.start..word.range.start + two_letters)
        .unwrap();

    let right = word.edges.iter().map(|e| e.1).fold(f32::MIN, f32::max);
    assert!(
        (lit.x + lit.width - right).abs() < 0.5 && lit.x > word.x,
        "{lit:?} {:?}",
        word.edges
    );
}
