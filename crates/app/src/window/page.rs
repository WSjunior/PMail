//! The open message's body on screen: its laid-out [`Page`] drawn with GPUI's own quads, paths and text, so the words
//! are as sharp as the rest of the window at any scale and can be selected and copied.

use std::ops::Range;
use std::sync::Arc;

use gpui_kit::{
    Bounds, ClipboardItem, ContentMask, Context, Corners, CursorStyle, FontStyle, FontWeight, Hitbox, HitboxBehavior,
    Hsla, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathBuilder, Pixels, Point,
    RenderImage, ShapedLine, SharedString, Styled as _, TextRun, WeakEntity, Window, canvas, point, px, rgb, rgba,
    size,
};
use smallvec::smallvec;

use super::MailWindow;
use crate::body::{Item, Page, Rect, Rgba, Shape, Text};

/// The selection's color: the system's light blue, as browsers paint it.
const HIGHLIGHT: u32 = 0xb4d5fe;

/// What of the open body is selected: where the press started and where the pointer is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Selection {
    anchor: usize,
    head: usize,
    dragging: bool,
}

impl Selection {
    pub(super) fn range(self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }
}

impl MailWindow {
    /// The selected words of the open body; nothing when the selection is empty.
    pub(super) fn selected_text(&self) -> Option<&str> {
        let range = self.selection?.range();
        let body = self.body.as_ref()?;
        body.page.text.get(range).filter(|text| !text.is_empty())
    }

    /// Selects every word of the open body.
    pub(super) fn select_all(&mut self, cx: &mut Context<Self>) {
        let Some(body) = &self.body else { return };
        self.selection = Some(Selection {
            anchor: 0,
            head: body.page.text.len(),
            dragging: false,
        });
        cx.notify();
    }

    pub(super) fn copy_selection(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.selected_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
        }
    }

    /// A press on the body: a single click starts a selection there, a double click takes the word, a triple click
    /// its paragraph, and Shift extends the current one.
    fn press(&mut self, at: usize, clicks: usize, extend: bool, cx: &mut Context<Self>) {
        let Some(body) = &self.body else { return };
        let page = &body.page;
        self.selection = Some(match (clicks, self.selection) {
            (1, Some(current)) if extend => Selection {
                head: at,
                dragging: true,
                ..current
            },
            (2.., _) => {
                let taken = if clicks == 2 {
                    page.word_at(at)
                } else {
                    page.paragraph_at(at)
                };
                Selection {
                    anchor: taken.start,
                    head: taken.end,
                    dragging: false,
                }
            }
            _ => Selection {
                anchor: at,
                head: at,
                dragging: true,
            },
        });
        cx.notify();
    }

    fn drag(&mut self, at: usize, cx: &mut Context<Self>) {
        if let Some(selection) = &mut self.selection
            && selection.dragging
            && selection.head != at
        {
            selection.head = at;
            cx.notify();
        }
    }

    fn release(&mut self) {
        if let Some(selection) = &mut self.selection {
            selection.dragging = false;
        }
    }
}

/// The body as one element as tall as its page.
pub(super) fn view(
    page: Arc<Page>,
    images: Arc<Vec<Arc<RenderImage>>>,
    selection: Option<Selection>,
    cx: &mut Context<MailWindow>,
) -> impl IntoElement {
    let height = page.height;
    let window_view = cx.weak_entity();
    let lit = selection.map(Selection::range).filter(|range| !range.is_empty());
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |bounds, hitbox, window, _| {
            window.set_cursor_style(CursorStyle::IBeam, &hitbox);
            draw(&page, &images, bounds.origin, lit.as_ref(), window);
            listen(&page, bounds.origin, &hitbox, &window_view, window);
        },
    )
    .w_full()
    .h(px(height))
}

/// Selecting follows the pointer while the button is down, even outside the body.
fn listen(
    page: &Arc<Page>,
    origin: Point<Pixels>,
    hitbox: &Hitbox,
    view: &WeakEntity<MailWindow>,
    window: &mut Window,
) {
    let index = {
        let page = page.clone();
        move |position: Point<Pixels>| page.index_at(f32::from(position.x - origin.x), f32::from(position.y - origin.y))
    };
    window.on_mouse_event({
        let (view, hitbox, index) = (view.clone(), hitbox.clone(), index.clone());
        move |event: &MouseDownEvent, phase, window, cx| {
            if phase.bubble() && event.button == MouseButton::Left && hitbox.is_hovered(window) {
                let at = index(event.position);
                let _ = view.update(cx, |this, cx| {
                    this.press(at, event.click_count, event.modifiers.shift, cx);
                });
            }
        }
    });
    window.on_mouse_event({
        let (view, index) = (view.clone(), index.clone());
        move |event: &MouseMoveEvent, phase, _, cx| {
            if phase.bubble() && event.pressed_button == Some(MouseButton::Left) {
                let at = index(event.position);
                let _ = view.update(cx, |this, cx| this.drag(at, cx));
            }
        }
    });
    window.on_mouse_event({
        let view = view.clone();
        move |event: &MouseUpEvent, phase, _, cx| {
            if phase.bubble() && event.button == MouseButton::Left {
                let _ = view.update(cx, |this, _| this.release());
            }
        }
    });
}

/// Paints what of `page` shows in the window, in the page's order, the selection behind its words.
fn draw(
    page: &Page,
    images: &[Arc<RenderImage>],
    origin: Point<Pixels>,
    lit: Option<&Range<usize>>,
    window: &mut Window,
) {
    let shown = window.content_mask().bounds;
    let place = |r: &Rect| Bounds::new(origin + point(px(r.x), px(r.y)), size(px(r.width), px(r.height)));
    for item in &page.items {
        match item {
            Item::Fill { shape, color, clip } => {
                let color = hsla(*color);
                clipped(clip.as_ref().map(place), window, |window| match shape {
                    Shape::Rect(r) => {
                        let bounds = place(r);
                        if bounds.intersects(&shown) {
                            window.paint_quad(gpui_kit::fill(bounds, color));
                        }
                    }
                    Shape::Polygons(polygons) if reach(polygons, 0., origin).intersects(&shown) => {
                        let mut path = PathBuilder::fill();
                        trace(&mut path, polygons, origin, true);
                        if let Ok(path) = path.build() {
                            window.paint_path(path, color);
                        }
                    }
                    Shape::Polygons(_) => {}
                });
            }
            Item::Stroke {
                lines,
                width,
                color,
                clip,
            } => {
                if !reach(lines, *width, origin).intersects(&shown) {
                    continue;
                }
                let color = hsla(*color);
                clipped(clip.as_ref().map(place), window, |window| {
                    let mut path = PathBuilder::stroke(px(*width));
                    trace(&mut path, lines, origin, false);
                    if let Ok(path) = path.build() {
                        window.paint_path(path, color);
                    }
                });
            }
            Item::Picture { index, place: at, clip } => {
                let (Some(image), image_bounds) = (images.get(*index), place(at)) else {
                    continue;
                };
                let bounds = clip.as_ref().map_or(image_bounds, place);
                if bounds.intersects(&shown) {
                    let _ = window.paint_image(bounds, image_bounds, Corners::default(), image.clone(), 0, false);
                }
            }
            Item::Echo(e) => {
                let Some((echo, text)) = page.echoes.get(*e).and_then(|e| Some((e, page.texts.get(e.text)?))) else {
                    continue;
                };
                let mut moved = text.clone();
                moved.x += echo.dx;
                moved.baseline += echo.dy;
                moved.top += echo.dy;
                moved.bottom += echo.dy;
                for edge in &mut moved.edges {
                    edge.1 += echo.dx;
                }
                moved.color = echo.color;
                moved.clip = echo.clip;
                words(page, &moved, None, origin, window);
            }
            Item::Text(i) => {
                let Some(text) = page.texts.get(*i) else { continue };
                words(page, text, lit, origin, window);
            }
        }
    }
    // Words painted into a picture (inside a filtered layer) are lit over it.
    if let Some(range) = lit {
        for text in page.texts.iter().filter(|t| !t.painted) {
            if let Some(bounds) = page.highlight(text, range.clone()).map(|r| place(&r))
                && bounds.intersects(&shown)
            {
                window.paint_quad(gpui_kit::fill(bounds, rgba(HIGHLIGHT << 8 | 0x80)));
            }
        }
    }
}

/// Paints `text`'s words, over the highlight of the part of `lit` it holds.
fn words(page: &Page, text: &Text, lit: Option<&Range<usize>>, origin: Point<Pixels>, window: &mut Window) {
    let shown = window.content_mask().bounds;
    let place = |r: &Rect| Bounds::new(origin + point(px(r.x), px(r.y)), size(px(r.width), px(r.height)));
    let line = Bounds::new(
        origin + point(px(text.x), px(text.top)),
        size(shown.size.width + px(text.x.abs()), px(text.bottom - text.top)),
    );
    if line.bottom() < shown.top() || line.top() > shown.bottom() {
        return;
    }
    clipped(text.clip.as_ref().map(place), window, |window| {
        if let Some(r) = lit.and_then(|range| page.highlight(text, range.clone())) {
            window.paint_quad(gpui_kit::fill(place(&r), rgb(HIGHLIGHT)));
        }
        let words = page.drawn(text);
        let mut font = gpui_kit::font(SharedString::from(text.family.clone()));
        font.weight = FontWeight(text.weight);
        font.style = if text.italic {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        };
        let color = hsla(text.color);
        let run = TextRun {
            len: words.len(),
            font,
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped =
            window
                .text_system()
                .shape_line(SharedString::from(words.into_owned()), px(text.size), &[run], None);
        glyphs(text, &shaped, origin, color, window);
    });
}

/// Paints the glyphs GPUI shaped for `text` where the body's layout put each cluster, so letter and word spacing,
/// justified lines and the layout's own kerning show as laid out, and the selection lines up with the letters.
fn glyphs(text: &Text, shaped: &ShapedLine, origin: Point<Pixels>, color: Hsla, window: &mut Window) {
    let clusters = text.clusters();
    // The cluster holding each byte of the run's words.
    let mut owner = vec![None; text.range.len()];
    for (c, (range, _)) in clusters.iter().enumerate() {
        if let Some(bytes) = owner.get_mut(range.clone()) {
            bytes.fill(Some(c));
        }
    }
    let cluster_of = |index: usize| owner.get(index).copied().flatten();
    // Where GPUI starts each cluster, to keep each glyph's place inside its cluster.
    let mut shaped_left = vec![f32::MAX; clusters.len()];
    for run in &shaped.runs {
        for glyph in &run.glyphs {
            if let Some(c) = cluster_of(glyph.index) {
                shaped_left[c] = shaped_left[c].min(f32::from(glyph.position.x));
            }
        }
    }
    let size = px(text.size);
    for run in &shaped.runs {
        for glyph in &run.glyphs {
            let x = match cluster_of(glyph.index) {
                Some(c) => clusters[c].1 + f32::from(glyph.position.x) - shaped_left[c],
                None => text.x + f32::from(glyph.position.x),
            };
            let at = origin + point(px(x), px(text.baseline) + glyph.position.y);
            let _ = if glyph.is_emoji {
                window.paint_emoji(at, run.font_id, glyph.id, size)
            } else {
                window.paint_glyph(at, run.font_id, glyph.id, size, color)
            };
        }
    }
}

/// The page's pictures, taken out of it, as images the window draws.
pub(super) fn images(page: &mut Page) -> Vec<Arc<RenderImage>> {
    std::mem::take(&mut page.pictures)
        .into_iter()
        .filter_map(|picture| {
            let frame = image::RgbaImage::from_raw(picture.width, picture.height, picture.bgra)?;
            Some(Arc::new(RenderImage::new(smallvec![image::Frame::new(frame)])))
        })
        .collect()
}

/// Runs `paint` inside `clip` when there is one.
fn clipped(clip: Option<Bounds<Pixels>>, window: &mut Window, paint: impl FnOnce(&mut Window)) {
    match clip {
        Some(bounds) => window.with_content_mask(Some(ContentMask { bounds }), paint),
        None => paint(window),
    }
}

/// The box around `lines`, widened by `width`, where the page sits at `origin`.
fn reach(lines: &[Vec<(f32, f32)>], width: f32, origin: Point<Pixels>) -> Bounds<Pixels> {
    let (mut left, mut top, mut right, mut bottom) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for &(x, y) in lines.iter().flatten() {
        (left, top, right, bottom) = (left.min(x), top.min(y), right.max(x), bottom.max(y));
    }
    if left > right {
        return Bounds::default();
    }
    let half = width / 2.;
    Bounds::from_corners(
        origin + point(px(left - half), px(top - half)),
        origin + point(px(right + half), px(bottom + half)),
    )
}

/// Traces `lines` into `path`: a filled one is always closed, a stroked one when it ends where it starts.
fn trace(path: &mut PathBuilder, lines: &[Vec<(f32, f32)>], origin: Point<Pixels>, fill: bool) {
    for line in lines {
        let closed = fill || (line.len() > 2 && line.first() == line.last());
        let open = if closed && !fill {
            &line[..line.len() - 1]
        } else {
            &line[..]
        };
        let mut points = open.iter().map(|&(x, y)| origin + point(px(x), px(y)));
        let Some(first) = points.next() else { continue };
        path.move_to(first);
        for p in points {
            path.line_to(p);
        }
        if closed {
            path.close();
        }
    }
}

fn hsla(color: Rgba) -> Hsla {
    gpui_kit::Rgba {
        r: f32::from(color.r) / 255.,
        g: f32::from(color.g) / 255.,
        b: f32::from(color.b) / 255.,
        a: f32::from(color.a) / 255.,
    }
    .into()
}
