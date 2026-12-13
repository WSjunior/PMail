//! The open message's body on screen: its laid-out [`Page`] drawn with GPUI's own quads, paths and text, so the words
//! are as sharp as the rest of the window at any scale and can be selected and copied.

use std::ops::Range;
use std::sync::Arc;

use gpui_kit::{
    App, Bounds, ClipboardItem, ContentMask, Context, CursorStyle, FontStyle, FontWeight, Hitbox, HitboxBehavior, Hsla,
    IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathBuilder, Pixels, Point, SharedString,
    Styled as _, TextAlign, TextRun, WeakEntity, Window, canvas, point, px, rgb, size,
};

use super::MailWindow;
use crate::body::{Item, Page, Rect, Rgba, Shape};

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
pub(super) fn view(page: Arc<Page>, selection: Option<Selection>, cx: &mut Context<MailWindow>) -> impl IntoElement {
    let height = page.height;
    let window_view = cx.weak_entity();
    let lit = selection.map(Selection::range).filter(|range| !range.is_empty());
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |bounds, hitbox, window, cx| {
            window.set_cursor_style(CursorStyle::IBeam, &hitbox);
            draw(&page, bounds.origin, lit.as_ref(), window, cx);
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
fn draw(page: &Page, origin: Point<Pixels>, lit: Option<&Range<usize>>, window: &mut Window, cx: &mut App) {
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
            Item::Text(i) => {
                let Some(text) = page.texts.get(*i) else { continue };
                let line = Bounds::new(
                    origin + point(px(text.x), px(text.top)),
                    size(shown.size.width + px(text.x.abs()), px(text.bottom - text.top)),
                );
                if line.bottom() < shown.top() || line.top() > shown.bottom() {
                    continue;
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
                    let run = TextRun {
                        len: words.len(),
                        font,
                        color: hsla(text.color),
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    let shaped = window.text_system().shape_line(
                        SharedString::from(words.into_owned()),
                        px(text.size),
                        &[run],
                        None,
                    );
                    let top = origin + point(px(text.x), px(text.baseline) - shaped.ascent);
                    let _ = shaped.paint(top, shaped.ascent + shaped.descent, TextAlign::Left, None, window, cx);
                });
            }
        }
    }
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

fn trace(path: &mut PathBuilder, lines: &[Vec<(f32, f32)>], origin: Point<Pixels>, close: bool) {
    for line in lines {
        let mut points = line.iter().map(|&(x, y)| origin + point(px(x), px(y)));
        let Some(first) = points.next() else { continue };
        path.move_to(first);
        for p in points {
            path.line_to(p);
        }
        if close {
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
