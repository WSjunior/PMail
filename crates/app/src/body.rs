//! A message's HTML body, laid out with its own CSS by Blitz and handed to the window as a [`Page`]: the boxes,
//! borders and lines Blitz would paint, and its text as runs the window draws with its own text system, so the words
//! are sharp at any scale and can be selected.
//!
//! Mail HTML needs a browser's layout (tables, inline styles, fixed widths); gpui-kit's `TextView` drops the CSS, and
//! a child webview embeds only under X11 on Linux. Laying out off the UI thread keeps the window responsive on long
//! newsletters.
//!
//! Blitz paints into a recorded scene; the runs of glyphs it draws are matched back to the layout's text by their
//! glyphs, so each keeps the place, color and clip Blitz gave it.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::ops::Range;
use std::sync::Arc;

use anyrender::Paint;
use anyrender::recording::{GlyphRunCommand, RenderCommand, Scene};
use blitz_dom::node::{ListItemLayoutPosition, Marker, TextBrush};
use blitz_dom::{BaseDocument, DocumentConfig, FontContext, local_name};
use blitz_html::HtmlDocument;
use blitz_traits::shell::{ColorScheme, Viewport};
use kurbo::{Affine, BezPath, PathEl, Shape as _};
use parley::fontique::Blob;
use parley::{Cluster, Layout, PositionedLayoutItem};

use crate::look;

/// How far a wide body shrinks to fit the pane: below this its text is too small to read, so what is still wider is
/// cut at the pane's edge.
const MIN_FIT: f32 = 0.5;

/// A laid-out body, in logical pixels from its top left: what to paint, in order, and its words for selecting.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Page {
    pub width: f32,
    pub height: f32,
    /// Boxes, lines and text, in the order they are painted.
    pub items: Vec<Item>,
    /// The body's text runs, in the order they are painted; [`Item::Text`] points here.
    pub texts: Vec<Text>,
    /// What the reader can follow, one area per line a link covers.
    pub links: Vec<Link>,
    /// Every run's words, a line break between lines: what a selection copies from.
    pub text: String,
}

/// One thing to paint.
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Fill {
        shape: Shape,
        color: Rgba,
        clip: Option<Rect>,
    },
    Stroke {
        lines: Vec<Vec<(f32, f32)>>,
        width: f32,
        color: Rgba,
        clip: Option<Rect>,
    },
    Text(usize),
}

/// A filled area: a rectangle (most of a mail's boxes), else polygons (rounded corners, slanted borders).
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Rect(Rect),
    Polygons(Vec<Vec<(f32, f32)>>),
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    #[must_use]
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.width && y >= self.y && y < self.y + self.height
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

/// A run of text on one line, in one font: drawn by the window's own text system where the layout put it.
#[derive(Debug, Clone, PartialEq)]
pub struct Text {
    /// Where its first glyph starts.
    pub x: f32,
    pub baseline: f32,
    /// The line box it sits in, for hit testing and highlighting.
    pub top: f32,
    pub bottom: f32,
    pub size: f32,
    pub family: String,
    pub weight: f32,
    pub italic: bool,
    pub color: Rgba,
    pub clip: Option<Rect>,
    /// Its words in [`Page::text`].
    pub range: std::ops::Range<usize>,
    /// Each cluster's edge, from the first glyph's start to the last one's end: an offset in [`Page::text`] and
    /// where it falls.
    pub edges: Vec<(usize, f32)>,
    /// The paragraph it belongs to: runs of one paragraph share it.
    pub block: u64,
}

/// Where a link sits in a laid-out body, in logical pixels from its top left, and where it goes.
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub href: String,
}

/// Lays `html` out `width` logical pixels wide.
///
/// The page is as tall as the laid-out document, so the reader scrolls it like a page. A body wider than `width`
/// (a newsletter's fixed 700px table) is laid out at its own width and shrunk to fit, as Apple Mail and Thunderbird
/// show it, instead of losing its right edge. Rules a mail keeps for phones never apply: see [`desktop_only`].
#[must_use]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "pixel sizes are small and positive"
)]
pub fn page(html: &str, width: f32) -> Page {
    let html = &desktop_only(html);
    let view_width = width.round().max(1.) as u32;
    let mut document = lay_out(html, view_width, 1.);
    let wide = content_width(document.as_ref());
    // Logical pixels per CSS pixel. Half a pixel of slack: rounding alone must not shrink a body that fits.
    let fit = if wide > width + 0.5 {
        (width / wide).max(MIN_FIT)
    } else {
        1.
    };
    if fit < 1. {
        document = lay_out(html, view_width, fit);
    }
    let links = links(document.as_ref(), fit);
    let height = document.as_ref().root_element().final_layout().size.height * fit;
    let runs = Runs::of(document.as_ref(), fit);
    let mut scene = Scene::new();
    blitz_paint::paint_scene(
        &mut scene,
        document.as_mut(),
        f64::from(fit),
        view_width,
        height.round().max(1.) as u32,
        0,
        0,
    );
    let mut page = Page {
        width,
        height,
        links,
        ..Page::default()
    };
    Recorded::new(&runs).replay(scene.commands, &mut page);
    page
}

impl Page {
    /// The offset in [`Page::text`] nearest to `(x, y)`: on a line, the cluster edge closest to `x`; above or below
    /// the text of the nearest line, its start or its end.
    #[must_use]
    pub fn index_at(&self, x: f32, y: f32) -> usize {
        let away = |t: &Text| {
            let up = (t.top - y).max(0.);
            let down = (y - t.bottom).max(0.);
            let first = t.edges.first().map_or(t.x, |e| e.1);
            let last = t.edges.last().map_or(t.x, |e| e.1);
            (up.max(down), (first - x).max(x - last).max(0.))
        };
        let Some(nearest) = self
            .texts
            .iter()
            .min_by(|a, b| away(a).partial_cmp(&away(b)).unwrap_or(std::cmp::Ordering::Equal))
        else {
            return 0;
        };
        if y < nearest.top {
            return nearest.range.start;
        }
        if y >= nearest.bottom {
            return nearest.range.end;
        }
        nearest
            .edges
            .iter()
            .min_by(|a, b| (a.1 - x).abs().total_cmp(&(b.1 - x).abs()))
            .map_or(nearest.range.start, |e| e.0)
    }

    /// The word around `index`: letters and digits on both sides; a character that is neither stands alone.
    #[must_use]
    pub fn word_at(&self, index: usize) -> Range<usize> {
        let text = &self.text;
        let index = (0..=index.min(text.len()))
            .rev()
            .find(|&i| text.is_char_boundary(i))
            .unwrap_or(0);
        let wordy = |c: char| c.is_alphanumeric() || c == '_';
        let start = text[..index]
            .char_indices()
            .rev()
            .take_while(|&(_, c)| wordy(c))
            .last()
            .map_or(index, |(i, _)| i);
        let end = text[index..]
            .char_indices()
            .find(|&(_, c)| !wordy(c))
            .map_or(text.len(), |(i, _)| index + i);
        if start == end {
            let next = text[index..].chars().next().map_or(0, char::len_utf8);
            return index..index + next;
        }
        start..end
    }

    /// A run's words as the window draws them on its one line: a line break or other control character the run
    /// ends or holds shows as a space.
    #[must_use]
    pub fn drawn(&self, text: &Text) -> Cow<'_, str> {
        let words = &self.text[text.range.clone()];
        if words.contains(char::is_control) {
            Cow::Owned(words.replace(char::is_control, " "))
        } else {
            Cow::Borrowed(words)
        }
    }

    /// The paragraph around `index`: the runs laid out together with the one holding it, across their lines.
    #[must_use]
    pub fn paragraph_at(&self, index: usize) -> Range<usize> {
        let Some(at) = self.texts.iter().rposition(|t| t.range.start <= index) else {
            return index..index;
        };
        let block = self.texts[at].block;
        let first = self.texts[..at]
            .iter()
            .rposition(|t| t.block != block)
            .map_or(0, |i| i + 1);
        let last = self.texts[at..]
            .iter()
            .position(|t| t.block != block)
            .map_or(self.texts.len(), |i| at + i);
        self.texts[first].range.start..self.texts[last - 1].range.end
    }

    /// Where `range` of [`Page::text`] lies in `text`'s run, from its leftmost cluster edge to its rightmost:
    /// nothing when it does not reach the run.
    #[must_use]
    pub fn highlight(&self, text: &Text, range: Range<usize>) -> Option<Rect> {
        let (from, to) = (range.start.max(text.range.start), range.end.min(text.range.end));
        if from >= to {
            return None;
        }
        let (left, right) = text
            .edges
            .iter()
            .filter(|e| (from..=to).contains(&e.0))
            .fold((f32::INFINITY, f32::NEG_INFINITY), |(l, r), e| (l.min(e.1), r.max(e.1)));
        (right > left).then_some(Rect {
            x: left,
            y: text.top,
            width: right - left,
            height: text.bottom - text.top,
        })
    }

    /// Where `range` of [`Page::text`] lies, one rectangle per run it covers.
    #[must_use]
    pub fn highlights(&self, range: Range<usize>) -> Vec<Rect> {
        self.texts
            .iter()
            .filter_map(|t| self.highlight(t, range.clone()))
            .collect()
    }
}

/// A run of glyphs the layout made, known by its font and glyphs: what Blitz draws as one glyph run.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct RunKey {
    font: u64,
    index: u32,
    glyphs: Vec<u32>,
}

/// What a run of glyphs says and how its clusters advance, from the layout.
#[derive(Debug, Clone)]
struct RunText {
    text: String,
    /// Each cluster's length in `text` and its advance, in layout units, in visual order.
    clusters: Vec<(usize, f32)>,
    family: String,
    weight: f32,
    italic: bool,
    /// The line box around the baseline, in layout units.
    above: f32,
    below: f32,
    /// The node whose layout holds it: its paragraph.
    block: u64,
    /// Its clusters run right to left: the first one shown is its last in the text.
    rtl: bool,
    /// Where its first glyph sits in the document, in layout units: tells apart runs with the same glyphs.
    at: (f32, f32),
}

/// Every run of glyphs in a laid-out document, by its glyphs; runs with the same glyphs in the order laid out.
struct Runs(HashMap<RunKey, Vec<RunText>>);

impl Runs {
    /// `scale` is the one the document was laid out at: the layout's runs are in its pixels, its boxes in CSS ones.
    fn of(document: &BaseDocument, scale: f32) -> Self {
        let mut runs = Self(HashMap::new());
        let mut families = HashMap::new();
        for (_, node) in document.tree().iter() {
            let Some(element) = node.element_data() else {
                continue;
            };
            let corner = node.absolute_position(0., 0.);
            if let Some(inline) = &element.inline_layout_data {
                let frame = node.final_layout();
                let origin = (
                    (corner.x + frame.padding.left + frame.border.left) * scale,
                    (corner.y + frame.padding.top + frame.border.top + inline.block_offset) * scale,
                );
                runs.add(&inline.layout, &inline.text, (node.id.as_u64(), origin), &mut families);
            }
            if let Some(item) = &element.list_item_data
                && let ListItemLayoutPosition::Outside(layout) = &item.position
            {
                let marker = match &item.marker {
                    Marker::Char(c) => c.to_string(),
                    Marker::String(s) => s.clone(),
                };
                runs.add(
                    layout,
                    &marker,
                    (node.id.as_u64(), (corner.x * scale, corner.y * scale)),
                    &mut families,
                );
            }
        }
        runs
    }

    /// Parley splits a line's run into one glyph run per style; Blitz draws each. The glyph runs of a run take
    /// its clusters in visual order, each up to its last glyph and the glyphless clusters after it.
    fn add(
        &mut self,
        layout: &Layout<TextBrush>,
        text: &str,
        (block, origin): (u64, (f32, f32)),
        families: &mut HashMap<(u64, u32), String>,
    ) {
        for line in layout.lines() {
            let metrics = line.metrics();
            let mut taken: Option<(usize, Vec<Cluster<'_, TextBrush>>, usize)> = None;
            for item in line.items() {
                let PositionedLayoutItem::GlyphRun(glyph_run) = item else {
                    continue;
                };
                let run = glyph_run.run();
                let font = run.font();
                let key_font = (font.data.id(), font.index);
                let glyphs: Vec<u32> = glyph_run.glyphs().map(|g| g.id).collect();
                let (_, all, at) = match &mut taken {
                    Some(t) if t.0 == run.index() => t,
                    t => t.insert((run.index(), run.visual_clusters().collect(), 0)),
                };
                let mut count = 0;
                let from = *at;
                while let Some(cluster) = all.get(*at) {
                    let own = cluster.glyphs().count();
                    if count >= glyphs.len() && own > 0 {
                        break;
                    }
                    count += own;
                    *at += 1;
                }
                let clusters = &all[from..*at];
                let lo = clusters.iter().map(|c| c.text_range().start).min().unwrap_or(0);
                let hi = clusters.iter().map(|c| c.text_range().end).max().unwrap_or(lo);
                let Some(words) = text.get(lo..hi) else { continue };
                let family = families
                    .entry(key_font)
                    .or_insert_with(|| family_name(font.data.data(), font.index).unwrap_or_default())
                    .clone();
                let attributes = run.font_attrs();
                let synthesis = run.synthesis();
                let weight = attributes.weight.value();
                self.0
                    .entry(RunKey {
                        font: key_font.0,
                        index: key_font.1,
                        glyphs,
                    })
                    .or_default()
                    .push(RunText {
                        text: words.to_owned(),
                        clusters: clusters.iter().map(|c| (c.text_range().len(), c.advance())).collect(),
                        family,
                        weight: if synthesis.embolden() { weight.max(700.) } else { weight },
                        italic: attributes.style != parley::fontique::FontStyle::Normal || synthesis.skew().is_some(),
                        above: metrics.baseline - metrics.block_min_coord,
                        below: metrics.block_max_coord - metrics.baseline,
                        block,
                        rtl: run.is_rtl(),
                        at: (origin.0 + glyph_run.offset(), origin.1 + glyph_run.baseline()),
                    });
            }
        }
    }
}

/// A font's family name, as the window's text system knows it.
fn family_name(data: &[u8], index: u32) -> Option<String> {
    use skrifa::{MetadataProvider as _, string::StringId};
    let font = skrifa::FontRef::from_index(data, index).ok()?;
    let read = |id| font.localized_strings(id).english_or_first().map(|s| s.to_string());
    read(StringId::TYPOGRAPHIC_FAMILY_NAME).or_else(|| read(StringId::FAMILY_NAME))
}

/// Turns Blitz's recorded scene into a page: layers into clips and alpha, shapes into rectangles and polygons,
/// glyph runs into text.
struct Recorded<'r> {
    runs: &'r Runs,
    /// The open layers: each one's clip, already met with its parent's, and its opacity.
    layers: Vec<(Option<Rect>, f32)>,
}

/// How finely curves become lines: a tenth of a pixel.
const TOLERANCE: f64 = 0.1;

impl<'r> Recorded<'r> {
    fn new(runs: &'r Runs) -> Self {
        Self {
            runs,
            layers: Vec::new(),
        }
    }

    fn clip(&self) -> Option<Rect> {
        self.layers.last().and_then(|l| l.0)
    }

    fn alpha(&self) -> f32 {
        self.layers.last().map_or(1., |l| l.1)
    }

    fn push(&mut self, transform: Affine, clip: &BezPath, alpha: f32) {
        let bounds = to_rect((transform * clip.clone()).bounding_box());
        let clip = match self.clip() {
            Some(outer) => Some(intersect(outer, bounds)),
            None => Some(bounds),
        };
        let alpha = self.alpha() * alpha;
        self.layers.push((clip, alpha));
    }

    fn replay(mut self, commands: Vec<RenderCommand>, page: &mut Page) {
        for command in commands {
            match command {
                RenderCommand::PushLayer(layer) => self.push(layer.transform, &layer.clip, layer.alpha),
                RenderCommand::PushClipLayer(layer) => self.push(layer.transform, &layer.clip, 1.),
                RenderCommand::PushMaskLayer(layer) => self.push(layer.transform, &layer.clip, 1.),
                RenderCommand::PopLayer => {
                    self.layers.pop();
                }
                RenderCommand::Fill(fill) => {
                    let Some(color) = color_of(&fill.brush, self.alpha()) else {
                        continue;
                    };
                    let path = fill.transform * fill.shape;
                    let shape = match as_rect(&path) {
                        Some(rect) => Shape::Rect(rect),
                        None => Shape::Polygons(polylines(&path)),
                    };
                    page.items.push(Item::Fill {
                        shape,
                        color,
                        clip: self.clip(),
                    });
                }
                RenderCommand::Stroke(stroke) => {
                    let Some(color) = color_of(&stroke.brush, self.alpha()) else {
                        continue;
                    };
                    #[expect(clippy::cast_possible_truncation, reason = "a line's width fits an f32")]
                    let width = (stroke.style.width * stroke.transform.as_coeffs()[0].abs()) as f32;
                    page.items.push(Item::Stroke {
                        lines: polylines(&(stroke.transform * stroke.shape)),
                        width,
                        color,
                        clip: self.clip(),
                    });
                }
                RenderCommand::GlyphRun(run) => self.text(&run, page),
                RenderCommand::BoxShadow(_) => {}
            }
        }
    }

    #[expect(clippy::cast_possible_truncation, reason = "a body's coordinates fit an f32")]
    fn text(&self, run: &GlyphRunCommand, page: &mut Page) {
        let key = RunKey {
            font: run.font_data.data.id(),
            index: run.font_data.index,
            glyphs: run.glyphs.iter().map(|g| g.id).collect(),
        };
        let (Some(candidates), Some(first)) = (self.runs.0.get(&key), run.glyphs.first()) else {
            return;
        };
        let Some(color) = color_of(&run.brush, self.alpha() * run.brush_alpha) else {
            return;
        };
        let origin = run.transform * kurbo::Point::new(f64::from(first.x), f64::from(first.y));
        let [scale, ..] = run.transform.as_coeffs();
        let scale = scale as f32;
        let (x, baseline) = (origin.x as f32, origin.y as f32);
        let away = |r: &RunText| (r.at.0 - x).abs() + (r.at.1 - baseline).abs();
        let Some(found) = candidates.iter().min_by(|a, b| away(a).total_cmp(&away(b))) else {
            return;
        };
        let (top, bottom) = (baseline - found.above * scale, baseline + found.below * scale);
        if let Some(last) = page.texts.last() {
            let end = last.edges.iter().map(|e| e.1).fold(last.x, f32::max);
            let wrapped = last.block == found.block && page.text.ends_with(char::is_whitespace);
            // A raised or lowered part of a line shares the line's box with the rest of its paragraph's line.
            let same_line = (last.baseline - baseline).abs() <= 0.5
                || (last.block == found.block && top < last.bottom - 0.5 && last.top < bottom - 0.5);
            if !same_line {
                // A line the paragraph wrapped on its own copies as the space it broke at, like a browser's.
                if !wrapped {
                    page.text.push('\n');
                }
            } else if x - end > run.font_size * scale * 0.25 {
                page.text.push(' ');
            }
        }
        let start = page.text.len();
        page.text.push_str(&found.text);
        let mut edges = Vec::with_capacity(found.clusters.len() + 1);
        let (mut offset, mut at) = (if found.rtl { page.text.len() } else { start }, x);
        edges.push((offset, at));
        for &(len, advance) in &found.clusters {
            offset = if found.rtl { offset - len } else { offset + len };
            at += advance * scale;
            edges.push((offset, at));
        }
        page.texts.push(Text {
            x,
            baseline,
            top,
            bottom,
            size: run.font_size * scale,
            family: found.family.clone(),
            weight: found.weight,
            italic: found.italic,
            color,
            clip: self.clip(),
            range: start..page.text.len(),
            edges,
            block: found.block,
        });
        page.items.push(Item::Text(page.texts.len() - 1));
    }
}

/// A brush's color at `alpha`: a gradient shows as its first stop, an image as nothing.
fn color_of(brush: &Paint, alpha: f32) -> Option<Rgba> {
    let color = match brush {
        Paint::Solid(color) => *color,
        Paint::Gradient(gradient) => gradient.stops.first()?.color.to_alpha_color(),
        _ => return None,
    };
    let rgba = color.multiply_alpha(alpha).to_rgba8();
    (rgba.a > 0).then_some(Rgba {
        r: rgba.r,
        g: rgba.g,
        b: rgba.b,
        a: rgba.a,
    })
}

/// The rectangle `path` traces when it is one, its sides along the axes.
fn as_rect(path: &BezPath) -> Option<Rect> {
    let mut corners = Vec::with_capacity(5);
    for element in path.elements() {
        match *element {
            PathEl::MoveTo(p) if corners.is_empty() => corners.push(p),
            PathEl::LineTo(p) => corners.push(p),
            PathEl::ClosePath => {}
            _ => return None,
        }
    }
    if corners.len() == 5 && corners[4] == corners[0] {
        corners.pop();
    }
    if corners.len() != 4 {
        return None;
    }
    let along = |a: kurbo::Point, b: kurbo::Point| (a.x - b.x).abs() < 1e-6 || (a.y - b.y).abs() < 1e-6;
    let closed = corners
        .iter()
        .zip(corners.iter().cycle().skip(1))
        .all(|(a, b)| along(*a, *b));
    closed.then(|| to_rect(path.bounding_box()))
}

/// `path` as straight lines, one list per subpath.
#[expect(clippy::cast_possible_truncation, reason = "a body's coordinates fit an f32")]
fn polylines(path: &BezPath) -> Vec<Vec<(f32, f32)>> {
    let mut lines: Vec<Vec<(f32, f32)>> = Vec::new();
    kurbo::flatten(path, TOLERANCE, |element| match element {
        PathEl::MoveTo(p) => lines.push(vec![(p.x as f32, p.y as f32)]),
        PathEl::LineTo(p) => {
            if let Some(line) = lines.last_mut() {
                line.push((p.x as f32, p.y as f32));
            }
        }
        _ => {}
    });
    lines.retain(|line| line.len() > 1);
    lines
}

#[expect(clippy::cast_possible_truncation, reason = "a body's coordinates fit an f32")]
fn to_rect(r: kurbo::Rect) -> Rect {
    Rect {
        x: r.x0 as f32,
        y: r.y0 as f32,
        width: r.width() as f32,
        height: r.height() as f32,
    }
}

fn intersect(a: Rect, b: Rect) -> Rect {
    let x = a.x.max(b.x);
    let y = a.y.max(b.y);
    Rect {
        x,
        y,
        width: ((a.x + a.width).min(b.x + b.width) - x).max(0.),
        height: ((a.y + a.height).min(b.y + b.height) - y).max(0.),
    }
}

/// The links in `document` a reader may follow, one area per line box, at `ratio` logical pixels per CSS pixel.
///
/// Only the web and mail are followed: a `javascript:` or `file:` link in a message is not the reader's to run.
fn links(document: &BaseDocument, ratio: f32) -> Vec<Link> {
    let mut links = Vec::new();
    let mut pending = vec![document.root_element().id];
    while let Some(id) = pending.pop() {
        let Some(node) = document.get_node(id) else {
            continue;
        };
        if node.primary_styles().is_none() {
            continue;
        }
        pending.extend(node.children.iter().copied());
        let Some(element) = node.element_data() else {
            continue;
        };
        if element.name.local != local_name!("a") {
            continue;
        }
        let Some(href) = element
            .attr(local_name!("href"))
            .map(str::trim)
            .filter(|href| followable(href))
        else {
            continue;
        };
        #[expect(clippy::cast_possible_truncation, reason = "a body's coordinates fit an f32")]
        links.extend(document.node_client_rects(id).into_iter().map(|rect| Link {
            x: rect.x as f32 * ratio,
            y: rect.y as f32 * ratio,
            width: rect.width as f32 * ratio,
            height: rect.height as f32 * ratio,
            href: href.to_owned(),
        }));
    }
    links
}

fn followable(href: &str) -> bool {
    let href = href.to_ascii_lowercase();
    ["http://", "https://", "mailto:"]
        .iter()
        .any(|scheme| href.starts_with(scheme))
}

/// How far right the laid-out boxes reach, in CSS pixels.
///
/// The root's scroll width misses a table that overflows the full-width table around it, which is how mail centers
/// its fixed-width content. A box that clips its overflow (`overflow: hidden`) counts, but what it hides does not.
fn content_width(document: &BaseDocument) -> f32 {
    let mut right = 0_f32;
    let mut pending = vec![document.root_element().id];
    while let Some(id) = pending.pop() {
        let Some(node) = document.get_node(id) else {
            continue;
        };
        // Text lies inside its element's box, and an element without styles sits under `display: none`.
        if !node.is_element() || node.primary_styles().is_none() {
            continue;
        }
        right = right.max(node.absolute_position(0., 0.).x + node.final_layout().size.width);
        if taffy::CoreStyle::overflow(&node.layout_style()).x == taffy::Overflow::Visible {
            pending.extend(node.children.iter().copied());
        }
    }
    right
}

/// `html` with every `max-width` media query turned off, so a narrow reader pane gets the mail's desktop layout.
///
/// Responsive mail turns table cells into blocks for phones, and Blitz drops a table cell whose display is no longer
/// a cell, which left those bodies nearly blank. Desktop clients show the desktop layout and shrink it, as
/// [`paint`] does.
fn desktop_only(html: &str) -> Cow<'_, str> {
    // ASCII lowercasing keeps every byte where it was, so offsets found in `lower` cut `html` too.
    let lower = html.to_ascii_lowercase();
    let mut out = String::new();
    let mut copied = 0;
    let mut from = 0;
    while let Some(found) = lower[from..].find("@media") {
        let at = from + found;
        from = at + "@media".len();
        // A query runs to its block's brace; one that crosses markup or another rule is words about CSS.
        let Some(open) = lower[at..]
            .find(['{', '}', ';', '<', '>'])
            .filter(|&o| lower.as_bytes()[at + o] == b'{')
        else {
            continue;
        };
        let query = &lower[at..at + open];
        if query.contains("max-width") || query.contains("max-device-width") {
            out.push_str(&html[copied..at]);
            out.push_str("@media not all ");
            copied = at + open;
            from = copied;
        }
    }
    if copied == 0 {
        return Cow::Borrowed(html);
    }
    out.push_str(&html[copied..]);
    Cow::Owned(out)
}

/// `html` laid out in a page `width` logical pixels wide at `scale` logical pixels per CSS pixel.
fn lay_out(html: &str, width: u32, scale: f32) -> HtmlDocument {
    // The height only seeds the viewport: the document's own layout decides how tall the image is.
    let viewport = Viewport::new(width, 1, scale, ColorScheme::Light);
    let config = DocumentConfig {
        viewport: Some(viewport),
        font_ctx: Some(fonts()),
        ..Default::default()
    };
    let mut document = HtmlDocument::from_html(html, config);
    document.as_mut().resolve_at_time_origin();
    document
}

/// A plain-text body as the page [`paint`] lays out: one paragraph per blank-line-separated block, in the app's font.
#[must_use]
pub fn from_text(text: &str) -> String {
    let mut html = format!(
        "<body style=\"margin:0;font-family:{};font-size:14.5px;line-height:1.65;color:#253042;overflow-wrap:anywhere\">",
        look::TEXT
    );
    for block in text.split("\n\n") {
        html.push_str("<p style=\"margin:0 0 1em\">");
        for (i, line) in block.lines().enumerate() {
            if i > 0 {
                html.push_str("<br>");
            }
            escape_into(&mut html, line);
        }
        html.push_str("</p>");
    }
    html.push_str("</body>");
    html
}

fn escape_into(html: &mut String, text: &str) {
    for c in text.chars() {
        match c {
            '&' => html.push_str("&amp;"),
            '<' => html.push_str("&lt;"),
            '>' => html.push_str("&gt;"),
            '"' => html.push_str("&quot;"),
            c => {
                let _ = html.write_char(c);
            }
        }
    }
}

/// The system's fonts plus the app's own, so a body that asks for Rubik gets it without it being installed. Blitz
/// registers its list-bullet font only in the context it builds itself, so this one carries it too.
fn fonts() -> FontContext {
    let mut fonts = FontContext::new();
    for font in std::iter::once(blitz_dom::BULLET_FONT).chain(look::FONTS) {
        fonts.collection.register_fonts(Blob::new(Arc::new(font)), None);
    }
    fonts
}
