//! The editor drawn as a vello scene: highlights, the selection, the text with its decorations, the marks beside
//! list items and quotations, and the caret.

use parley::{Affinity, BoundingBox, Cursor, PositionedLayoutItem, Selection};
use pmail_editor::{Block, Rgb};
use vello::Scene;
use vello::kurbo::{Affine, Circle, Line, Rect, Stroke};
use vello::peniko::{Color, Fill, ImageBrush, ImageData};

use crate::editing::Editor;
use crate::layout::{self, INDENT, Ink, LINK};

const SELECTION: Color = Color::from_rgba8(47, 107, 255, 56);
const CARET: Color = Color::from_rgb8(47, 107, 255);
const QUOTE_BAR: Color = Color::from_rgb8(203, 213, 225);
const MARKER: Color = Color::from_rgb8(layout::MARKER.0, layout::MARKER.1, layout::MARKER.2);

fn color(Rgb(r, g, b): Rgb) -> Color {
    Color::from_rgb8(r, g, b)
}

fn rect(area: BoundingBox) -> Rect {
    Rect::new(area.x0, area.y0, area.x1, area.y1)
}

/// The editor at `scale` device pixels per point, scrolled.
pub(crate) fn scene(editor: &Editor, scale: f64, caret_on: bool) -> Scene {
    let mut scene = Scene::new();
    let view = Affine::translate((0.0, -f64::from(editor.scroll))).then_scale(scale);
    let drawn = editor.drawn();
    let (anchor, focus) = editor.drawn_selection();

    for laid in &editor.text.paragraphs {
        let at = Affine::translate((f64::from(laid.left), f64::from(laid.top)));
        // Highlights, under everything else.
        for (part, style) in drawn.runs_in(laid.range.clone()) {
            let Some(background) = style.background else { continue };
            let local =
                |offset: usize| Cursor::from_byte_index(&laid.layout, offset - laid.range.start, Affinity::default());
            for (area, _) in Selection::new(local(part.start), local(part.end)).geometry(&laid.layout) {
                scene.fill(Fill::NonZero, view * at, color(background), None, &rect(area));
            }
        }
        marker(&mut scene, view, laid);
        let picture = |offset: u64| {
            let at = usize::try_from(offset).ok()?;
            let (_, style) = drawn.runs().find(|(range, _)| range.contains(&at))?;
            editor.pictures.get(&style.image.as_ref()?.source)
        };
        glyphs(&mut scene, view * at, &laid.layout, &picture);
    }
    if anchor != focus {
        for area in editor.text.selection(anchor, focus) {
            scene.fill(Fill::NonZero, view, SELECTION, None, &rect(area));
        }
    } else if caret_on && let Some(area) = editor.text.caret(focus) {
        let line = Line::new((area.x0, area.y0), (area.x0, area.y1));
        scene.stroke(&Stroke::new(1.5), view, CARET, None, &line);
    }
    scene
}

/// The bullet, number or bar beside a paragraph that is a list item or a quotation.
fn marker(scene: &mut Scene, view: Affine, laid: &crate::layout::Laid) {
    let Some(first) = laid.layout.lines().next() else {
        return;
    };
    let metrics = first.metrics();
    let baseline = f64::from(laid.top + metrics.baseline);
    let x = f64::from(laid.left - INDENT / 2.0);
    match laid.block {
        Block::Paragraph => {}
        Block::Bullet => {
            let middle = baseline - f64::from(metrics.ascent) * 0.35;
            scene.fill(Fill::NonZero, view, MARKER, None, &Circle::new((x, middle), 2.6));
        }
        Block::Ordered => {
            if let Some(number) = &laid.number {
                let left = f64::from(laid.left - 6.0 - number.width());
                let top = f64::from(laid.top + metrics.baseline) - f64::from(first_baseline(number));
                glyphs(scene, view * Affine::translate((left, top)), number, &|_| None);
            }
        }
        Block::Quote => {
            let top = f64::from(laid.top);
            let bar = Rect::new(x - 1.5, top, x + 1.5, top + f64::from(laid.layout.height()));
            scene.fill(Fill::NonZero, view, QUOTE_BAR, None, &bar);
        }
    }
}

/// The baseline of a layout's first line.
fn first_baseline(layout: &parley::Layout<Ink>) -> f32 {
    layout.lines().next().map_or(0.0, |line| line.metrics().baseline)
}

/// The glyph runs of `layout`, with their underlines and strikethroughs, and its inline boxes as the pictures
/// `picture` finds by the box's id (its document offset).
fn glyphs<'a>(
    scene: &mut Scene,
    transform: Affine,
    layout: &parley::Layout<Ink>,
    picture: &dyn Fn(u64) -> Option<&'a ImageData>,
) {
    for line in layout.lines() {
        for item in line.items() {
            let run = match item {
                PositionedLayoutItem::GlyphRun(run) => run,
                PositionedLayoutItem::InlineBox(area) => {
                    if let Some(pixels) = picture(area.id) {
                        let scale = (
                            f64::from(area.width) / f64::from(pixels.width.max(1)),
                            f64::from(area.height) / f64::from(pixels.height.max(1)),
                        );
                        let place = Affine::translate((f64::from(area.x), f64::from(area.y)))
                            * Affine::scale_non_uniform(scale.0, scale.1);
                        scene.draw_image(&ImageBrush::new(pixels.clone()), transform * place);
                    }
                    continue;
                }
            };
            let style = run.style();
            let ink = color(style.brush.0);
            let mut x = run.offset();
            let y = run.baseline();
            let font = run.run().font();
            // A family with no italic of its own (Rubik ships upright only) slants its upright glyphs.
            let slant = run
                .run()
                .synthesis()
                .skew()
                .map(|degrees| Affine::skew(f64::from(degrees).to_radians().tan(), 0.0));
            scene
                .draw_glyphs(font)
                .font_size(run.run().font_size())
                .normalized_coords(run.run().normalized_coords())
                .glyph_transform(slant)
                .brush(ink)
                .transform(transform)
                .draw(
                    Fill::NonZero,
                    run.glyphs().map(|glyph| {
                        let at = vello::Glyph {
                            id: glyph.id,
                            x: x + glyph.x,
                            y: y - glyph.y,
                        };
                        x += glyph.advance;
                        at
                    }),
                );
            let metrics = run.run().metrics();
            let (start, end) = (f64::from(run.offset()), f64::from(run.offset() + run.advance()));
            for (decoration, offset, size) in [
                (&style.underline, metrics.underline_offset, metrics.underline_size),
                (
                    &style.strikethrough,
                    metrics.strikethrough_offset,
                    metrics.strikethrough_size,
                ),
            ] {
                let Some(decoration) = decoration else { continue };
                let offset = decoration.offset.unwrap_or(offset);
                let size = decoration.size.unwrap_or(size).max(1.0);
                let at = f64::from(y - offset + size / 2.0);
                let ink = if decoration.brush.0 == LINK { color(LINK) } else { ink };
                scene.stroke(
                    &Stroke::new(f64::from(size)),
                    transform,
                    ink,
                    None,
                    &Line::new((start, at), (end, at)),
                );
            }
        }
    }
}
