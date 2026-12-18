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
use std::sync::{Arc, LazyLock};

use anyrender::Paint;
use anyrender::recording::{GlyphRunCommand, RenderCommand, Scene};
use blitz_dom::node::{ListItemLayoutPosition, Marker, TextBrush};
use blitz_dom::{BaseDocument, DocumentConfig, FontContext, UserAgentStylesheet, local_name};
use blitz_html::HtmlDocument;
use blitz_traits::shell::{ColorScheme, Viewport};
use kurbo::{Affine, BezPath, PathEl, Shape as _};
use parley::fontique::Blob;
use parley::{Cluster, Layout, PositionedLayoutItem};

use crate::look;

mod markup;
mod raster;
mod web;

use web::Watch;
pub use web::Web;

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
    /// The shadows [`Item::Echo`] points to.
    pub echoes: Vec<Echo>,
    /// The pictures [`Item::Picture`] points to.
    pub pictures: Vec<Picture>,
    /// The addresses of what it loads that were still being fetched: laying it out again once [`Web::settle`] on
    /// them shows them.
    pub waiting: Vec<String>,
}

/// A text's words drawn again, moved and in another color: its `text-shadow`. Only the text itself is selected.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Echo {
    /// The text in [`Page::texts`].
    pub text: usize,
    pub dx: f32,
    pub dy: f32,
    pub color: Rgba,
    pub clip: Option<Rect>,
}

/// A picture to draw, as straight-alpha BGRA rows.
#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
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
    /// A shadow of a text: [`Page::echoes`] says which and where.
    Echo(usize),
    /// Picture `index`, stretched over `place`, of which only `clip` shows.
    Picture {
        index: usize,
        place: Rect,
        clip: Option<Rect>,
    },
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
    /// Whether the window draws it: a run inside a filtered layer is painted into that layer's picture, and kept
    /// here only to be selected.
    pub painted: bool,
}

impl Text {
    /// Its clusters: the bytes of the run's words each holds, from the run's start, and where it starts on the
    /// left.
    #[must_use]
    pub fn clusters(&self) -> Vec<(Range<usize>, f32)> {
        self.edges
            .windows(2)
            .map(|w| {
                let (from, to) = (w[0].0.min(w[1].0), w[0].0.max(w[1].0));
                (from - self.range.start..to - self.range.start, w[0].1.min(w[1].1))
            })
            .collect()
    }

    /// Where the cluster holding byte `offset` of the run's words starts, on its left.
    #[must_use]
    pub fn cluster_left(&self, offset: usize) -> Option<f32> {
        self.clusters()
            .into_iter()
            .find(|(range, _)| range.contains(&offset))
            .map(|(_, left)| left)
    }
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
pub fn page(html: &str, width: f32) -> Page {
    render(html, width, 1., &Web::offline())
}

/// As [`page`], drawn for a screen of `scale` device pixels per logical pixel, with what it loads from `web`.
#[must_use]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "pixel sizes are small and positive"
)]
pub fn render(html: &str, width: f32, scale: f32, web: &Web) -> Page {
    let html = &with_legacy_rules(&desktop_only(html));
    let view_width = width.round().max(1.) as u32;
    let watch = Arc::new(Watch::default());
    let mut document = lay_out(html, view_width, 1., scale, web, &watch);
    let (wide, _) = content_extent(document.as_ref());
    // Logical pixels per CSS pixel. Half a pixel of slack: rounding alone must not shrink a body that fits.
    let fit = if wide > width + 0.5 {
        (width / wide).max(MIN_FIT)
    } else {
        1.
    };
    if fit < 1. {
        document = lay_out(html, view_width, fit, scale * fit, web, &watch);
    }
    let links = links(document.as_ref(), fit);
    let height = content_extent(document.as_ref()).1 * fit;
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
        waiting: watch.missed(),
        ..Page::default()
    };
    Recorded::new(&runs, scale).replay(scene.commands, &mut page);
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
    /// Where it comes in its paragraph's text, in reading order: a list marker first, then the words by offset.
    order: usize,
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
                runs.add(
                    &inline.layout,
                    &inline.text,
                    (node.id.as_u64(), origin, 1),
                    &mut families,
                );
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
                    (node.id.as_u64(), (corner.x * scale, corner.y * scale), 0),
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
        (block, origin, first): (u64, (f32, f32), usize),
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
                        order: first + lo,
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

/// Turns Blitz's recorded scene into a page. What the window draws well itself (boxes and lines of one color,
/// text, pictures) stays as it is; the rest (gradients, shadows, dashed lines, filtered or blended layers, and
/// shapes and pictures inside a rounded clip) is painted into pictures.
struct Recorded<'r> {
    runs: &'r Runs,
    /// Device pixels per logical pixel: what the painted parts are painted at.
    scale: f32,
    layers: Vec<Layer>,
    /// The layer being painted as one picture, while it is open.
    group: Option<Group>,
    /// The pictures already in the page, by the image they came from.
    seen: HashMap<u64, usize>,
    /// What is still to paint into the next picture, and over where: painted parts next to each other in the
    /// page's order share one picture (the four sides of a dashed border, say).
    batch: Option<(Vec<RenderCommand>, Rect)>,
    /// For each of the page's texts, the line of a paragraph it is on (texts are drawn left to right, which on a
    /// right-to-left line is against reading order) and where it comes in its paragraph's text.
    lines: Vec<(usize, usize)>,
    /// The page's text of each run of the layout drawn so far: a run drawn again is its words over their shadows.
    taken: HashMap<*const RunText, usize>,
}

/// Where a run of text is drawn: its first glyph's start, its baseline and its line box.
#[derive(Clone, Copy)]
struct Place {
    x: f32,
    baseline: f32,
    top: f32,
    bottom: f32,
}

/// An open layer.
struct Layer {
    /// The command that opened it, for painting what is inside it.
    opened: RenderCommand,
    /// Its clip's bounds, met with its parent's.
    clip: Option<Rect>,
    /// Whether every clip so far is a rectangle along the axes, so the window clips exactly.
    exact: bool,
    alpha: f32,
}

/// A layer painted as one picture: a filter or a blend mode acts on everything inside it at once.
struct Group {
    /// How many layers were open around it.
    depth: usize,
    commands: Vec<RenderCommand>,
}

/// Empty room a picture may take in for sharing it with a neighbour, in square pixels: a 64-pixel square.
const SLACK: f32 = 4096.;

/// How finely curves become lines: a tenth of a pixel.
const TOLERANCE: f64 = 0.1;

impl<'r> Recorded<'r> {
    fn new(runs: &'r Runs, scale: f32) -> Self {
        Self {
            runs,
            scale,
            layers: Vec::new(),
            group: None,
            seen: HashMap::new(),
            batch: None,
            lines: Vec::new(),
            taken: HashMap::new(),
        }
    }

    fn clip(&self) -> Option<Rect> {
        self.layers.last().and_then(|l| l.clip)
    }

    fn alpha(&self) -> f32 {
        self.layers.last().map_or(1., |l| l.alpha)
    }

    fn exact(&self) -> bool {
        self.layers.last().is_none_or(|l| l.exact)
    }

    fn push(&mut self, opened: RenderCommand) {
        let (transform, path, alpha) = match &opened {
            RenderCommand::PushLayer(l) => (l.transform, &l.clip, l.alpha),
            RenderCommand::PushClipLayer(l) => (l.transform, &l.clip, 1.),
            RenderCommand::PushMaskLayer(l) => (l.transform, &l.clip, 1.),
            _ => return,
        };
        let shape = transform * path.clone();
        let bounds = to_rect(shape.bounding_box());
        let clip = Some(self.clip().map_or(bounds, |outer| intersect(outer, bounds)));
        let exact = self.exact() && as_rect(&shape).is_some();
        let alpha = self.alpha() * alpha;
        self.layers.push(Layer {
            opened,
            clip,
            exact,
            alpha,
        });
    }

    fn replay(mut self, commands: Vec<RenderCommand>, page: &mut Page) {
        for command in commands {
            if self.group.is_some() {
                self.grouped(command, page);
                continue;
            }
            match command {
                // A filter, a blend mode or a mask acts on all the layer holds at once: it is painted whole.
                RenderCommand::PushLayer(_) | RenderCommand::PushMaskLayer(_) if isolates(&command) => {
                    self.group = Some(Group {
                        depth: self.layers.len(),
                        commands: vec![command.clone()],
                    });
                    self.push(command);
                }
                RenderCommand::PushLayer(_) | RenderCommand::PushClipLayer(_) | RenderCommand::PushMaskLayer(_) => {
                    self.push(command);
                }
                RenderCommand::PopLayer => {
                    self.layers.pop();
                }
                RenderCommand::Fill(fill) => self.fill(fill, page),
                RenderCommand::Stroke(stroke) => self.stroke(stroke, page),
                RenderCommand::GlyphRun(run) => {
                    let solid = matches!(run.brush, Paint::Solid(_));
                    self.text(&run, page, solid);
                    if !solid {
                        let area = run_area(&run);
                        self.paint(RenderCommand::GlyphRun(run), area, page);
                    }
                }
                RenderCommand::BoxShadow(shadow) => {
                    let area = shadow_area(&shadow);
                    self.paint(RenderCommand::BoxShadow(shadow), area, page);
                }
            }
        }
        self.flush(page);
        self.reorder(page);
    }

    /// Puts the words of each line of a paragraph in reading order in the page's text, so a right-to-left line
    /// (or a left-to-right one inside it) copies as it reads; the texts keep their places on screen.
    fn reorder(&self, page: &mut Page) {
        let mut end = page.texts.len();
        while end > 0 {
            let line = self.lines[end - 1].0;
            let start = self.lines[..end].iter().rposition(|l| l.0 != line).map_or(0, |i| i + 1);
            if !self.lines[start..end].is_sorted_by_key(|l| l.1) {
                reorder_line(page, start..end, &self.lines[start..end]);
            }
            end = start;
        }
    }

    /// Adds `item` over what is in the page so far, painted parts included.
    fn add(&mut self, item: Item, page: &mut Page) {
        self.flush(page);
        page.items.push(item);
    }

    /// Paints what is batched into a picture.
    fn flush(&mut self, page: &mut Page) {
        let Some((commands, area)) = self.batch.take() else {
            return;
        };
        if let Some((picture, place)) = raster::paint(commands, area, self.scale) {
            page.pictures.push(picture);
            page.items.push(Item::Picture {
                index: page.pictures.len() - 1,
                place,
                clip: None,
            });
        }
    }

    /// Takes `command` into the open group; its closing paints the group.
    fn grouped(&mut self, command: RenderCommand, page: &mut Page) {
        match &command {
            RenderCommand::PushLayer(_) | RenderCommand::PushClipLayer(_) | RenderCommand::PushMaskLayer(_) => {
                if let Some(group) = &mut self.group {
                    group.commands.push(command.clone());
                }
                self.push(command);
                return;
            }
            RenderCommand::PopLayer => {
                let closing = self.group.as_ref().is_some_and(|g| g.depth + 1 == self.layers.len());
                let area = self.clip();
                self.layers.pop();
                if let Some(group) = &mut self.group {
                    group.commands.push(command);
                }
                if closing && let Some(group) = self.group.take() {
                    let mut commands = self.opened();
                    commands.extend(group.commands);
                    commands.extend((0..self.layers.len()).map(|_| RenderCommand::PopLayer));
                    let area = area.unwrap_or(Rect {
                        x: 0.,
                        y: 0.,
                        width: page.width,
                        height: page.height,
                    });
                    self.picture(commands, area, page);
                }
                return;
            }
            RenderCommand::GlyphRun(run) => self.text(run, page, false),
            _ => {}
        }
        if let Some(group) = &mut self.group {
            group.commands.push(command);
        }
    }

    /// The commands that open the layers open now, for painting something inside them.
    fn opened(&self) -> Vec<RenderCommand> {
        self.layers.iter().map(|l| l.opened.clone()).collect()
    }

    /// Paints `command` inside the open layers into a picture over `area`, met with the clip.
    fn paint(&mut self, command: RenderCommand, area: Rect, page: &mut Page) {
        let mut commands = self.opened();
        let depth = commands.len();
        commands.push(command);
        commands.extend((0..depth).map(|_| RenderCommand::PopLayer));
        self.picture(commands, area, page);
    }

    /// Batches `commands` to paint over `area`, met with the clip and the page; a batch far from it is painted
    /// first, so one picture never spans a mostly empty stretch of the page.
    fn picture(&mut self, commands: Vec<RenderCommand>, area: Rect, page: &mut Page) {
        let bounds = Rect {
            x: 0.,
            y: 0.,
            width: page.width,
            height: page.height,
        };
        let area = intersect(self.clip().map_or(area, |clip| intersect(clip, area)), bounds);
        if area.width <= 0. || area.height <= 0. {
            return;
        }
        if let Some((batched, over)) = &mut self.batch {
            let both = union(*over, area);
            if both.width * both.height <= 2. * (over.width * over.height + area.width * area.height) + SLACK {
                batched.extend(commands);
                *over = both;
                return;
            }
            self.flush(page);
        }
        self.batch = Some((commands, area));
    }

    fn fill(&mut self, fill: anyrender::recording::FillCommand, page: &mut Page) {
        let path = fill.transform * fill.shape.clone();
        let area = to_rect(path.bounding_box());
        match &fill.brush {
            Paint::Solid(color) if self.exact() => {
                let Some(color) = rgba(*color, self.alpha()) else {
                    return;
                };
                let shape = match as_rect(&path) {
                    Some(rect) => Shape::Rect(rect),
                    None => Shape::Polygons(polylines(&path)),
                };
                let clip = self.clip();
                self.add(Item::Fill { shape, color, clip }, page);
            }
            Paint::Image(brush) if self.exact() && self.alpha() >= 1. && brush.sampler.alpha >= 1. => {
                match placed(&fill, brush, &path) {
                    Some((place, shown)) => {
                        let index = self.picture_of(&brush.image, page);
                        let clip = Some(self.clip().map_or(shown, |c| intersect(c, shown)));
                        self.add(Item::Picture { index, place, clip }, page);
                    }
                    None => self.paint(RenderCommand::Fill(fill), area, page),
                }
            }
            _ => self.paint(RenderCommand::Fill(fill), area, page),
        }
    }

    /// The page's picture of `image`, added the first time.
    fn picture_of(&mut self, image: &peniko::ImageData, page: &mut Page) -> usize {
        *self.seen.entry(image.data.id()).or_insert_with(|| {
            let premultiplied = image.alpha_type == peniko::ImageAlphaType::AlphaPremultiplied;
            let rgba = image.format != peniko::ImageFormat::Bgra8;
            let (bgra, _) = raster::straight_bgra(image.data.data().to_vec(), rgba, premultiplied);
            page.pictures.push(Picture {
                width: image.width,
                height: image.height,
                bgra,
            });
            page.pictures.len() - 1
        })
    }

    fn stroke(&mut self, stroke: anyrender::recording::StrokeCommand, page: &mut Page) {
        let scale = stroke.transform.as_coeffs()[0].abs();
        let path = stroke.transform * stroke.shape.clone();
        let half = stroke.style.width * scale / 2.;
        let area = to_rect(path.bounding_box().inflate(half + 1., half + 1.));
        let lines = polylines(&path);
        // The window strokes with square ends and mitred corners: a closed line has no ends, a straight one no
        // corners.
        let style = &stroke.style;
        let closed = lines.iter().all(|l| l.len() > 2 && l.first() == l.last());
        let straight = lines.iter().all(|l| l.len() <= 2);
        let plain = style.dash_pattern.is_empty()
            && (closed || (style.start_cap == kurbo::Cap::Butt && style.end_cap == kurbo::Cap::Butt))
            && (straight || (style.join == kurbo::Join::Miter && (style.miter_limit - 4.).abs() < 1e-6));
        match &stroke.brush {
            Paint::Solid(color) if self.exact() && plain => {
                let Some(color) = rgba(*color, self.alpha()) else {
                    return;
                };
                #[expect(clippy::cast_possible_truncation, reason = "a line's width fits an f32")]
                let width = (stroke.style.width * scale) as f32;
                let clip = self.clip();
                self.add(
                    Item::Stroke {
                        lines,
                        width,
                        color,
                        clip,
                    },
                    page,
                );
            }
            _ => self.paint(RenderCommand::Stroke(stroke), area, page),
        }
    }

    #[expect(clippy::cast_possible_truncation, reason = "a body's coordinates fit an f32")]
    fn text(&mut self, run: &GlyphRunCommand, page: &mut Page, painted: bool) {
        let key = RunKey {
            font: run.font_data.data.id(),
            index: run.font_data.index,
            glyphs: run.glyphs.iter().map(|g| g.id).collect(),
        };
        let (Some(candidates), Some(first)) = (self.runs.0.get(&key), run.glyphs.first()) else {
            return;
        };
        let color = match run.brush {
            Paint::Solid(color) => rgba(color, self.alpha() * run.brush_alpha),
            _ => None,
        };
        if painted && color.is_none() {
            return;
        }
        let origin = run.transform * kurbo::Point::new(f64::from(first.x), f64::from(first.y));
        let [scale, ..] = run.transform.as_coeffs();
        let scale = scale as f32;
        let (x, baseline) = (origin.x as f32, origin.y as f32);
        let away = |r: &RunText| (r.at.0 - x).abs() + (r.at.1 - baseline).abs();
        let Some(found) = candidates.iter().min_by(|a, b| away(a).total_cmp(&away(b))) else {
            return;
        };
        let (top, bottom) = (baseline - found.above * scale, baseline + found.below * scale);
        if let Some(&at) = self.taken.get(&std::ptr::from_ref(found)) {
            let place = Place {
                x,
                baseline,
                top,
                bottom,
            };
            self.over_shadow(at, place, color.unwrap_or_default(), painted, page);
            return;
        }
        self.taken.insert(std::ptr::from_ref(found), page.texts.len());
        let mut line = self.lines.last().map_or(0, |l| l.0 + 1);
        if let Some(last) = page.texts.last() {
            let end = last.edges.iter().map(|e| e.1).fold(last.x, f32::max);
            let wrapped = last.block == found.block && page.text.ends_with(char::is_whitespace);
            // A raised or lowered part of a line shares the line's box with the rest of its paragraph's line.
            let same_line = (last.baseline - baseline).abs() <= 0.5
                || (last.block == found.block && top < last.bottom - 0.5 && last.top < bottom - 0.5);
            if same_line && last.block == found.block {
                line -= 1;
            }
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
            color: color.unwrap_or_default(),
            clip: self.clip(),
            range: start..page.text.len(),
            edges,
            block: found.block,
            painted,
        });
        self.lines.push((line, found.order));
        if painted {
            self.add(Item::Text(page.texts.len() - 1), page);
        }
    }

    /// Text `at` drawn again at `place`: Blitz draws a run's `text-shadow`s first, then the run itself, so what was
    /// drawn before becomes a shadow of it, and the text moves to where it is drawn now.
    fn over_shadow(&mut self, at: usize, place: Place, color: Rgba, painted: bool, page: &mut Page) {
        let text = &mut page.texts[at];
        let (dx, dy) = (text.x - place.x, text.baseline - place.baseline);
        for echo in page.echoes.iter_mut().filter(|e| e.text == at) {
            echo.dx += dx;
            echo.dy += dy;
        }
        if text.painted
            && let Some(item) = page.items.iter_mut().rev().find(|i| **i == Item::Text(at))
        {
            *item = Item::Echo(page.echoes.len());
            page.echoes.push(Echo {
                text: at,
                dx,
                dy,
                color: text.color,
                clip: text.clip,
            });
        }
        text.x = place.x;
        text.baseline = place.baseline;
        text.top = place.top;
        text.bottom = place.bottom;
        for edge in &mut text.edges {
            edge.1 -= dx;
        }
        text.color = color;
        text.clip = self.clip();
        text.painted = painted;
        if painted {
            self.add(Item::Text(at), page);
        }
    }
}

/// Rewrites the page's text of the texts in `texts`, one line of a paragraph, in the order of their `lines`; the
/// texts after them move by the change in length.
fn reorder_line(page: &mut Page, texts: Range<usize>, lines: &[(usize, usize)]) {
    let pieces = &page.texts[texts.clone()];
    let from = pieces.iter().map(|t| t.range.start).min().unwrap_or(0);
    let to = pieces.iter().map(|t| t.range.end).max().unwrap_or(from);
    let extent = |t: &Text| {
        let xs = t.edges.iter().map(|e| e.1);
        (xs.clone().fold(f32::MAX, f32::min), xs.fold(f32::MIN, f32::max))
    };
    let mut order: Vec<usize> = (0..pieces.len()).collect();
    order.sort_by_key(|&i| lines[i].1);
    let mut built = String::with_capacity(to - from);
    let mut moved = vec![0isize; pieces.len()];
    let mut previous: Option<usize> = None;
    for &i in &order {
        let piece = &pieces[i];
        let words = &page.text[piece.range.clone()];
        if let Some(p) = previous {
            let before = &pieces[p];
            let ((a_left, a_right), (b_left, b_right)) = (extent(before), extent(piece));
            let gap = (a_left - b_right).max(b_left - a_right);
            let spaced = page.text[before.range.clone()].ends_with(char::is_whitespace)
                || words.starts_with(char::is_whitespace);
            if !spaced && gap > piece.size * 0.25 {
                built.push(' ');
            }
        }
        #[expect(clippy::cast_possible_wrap, reason = "a body's text is far shorter than isize::MAX")]
        {
            moved[i] = (from + built.len()) as isize - piece.range.start as isize;
        }
        built.push_str(words);
        previous = Some(i);
    }
    #[expect(clippy::cast_possible_wrap, reason = "a body's text is far shorter than isize::MAX")]
    let after = built.len() as isize - (to - from) as isize;
    page.text.replace_range(from..to, &built);
    let shift = |offset: usize, by: isize| offset.saturating_add_signed(by);
    // The texts after the line move only by the spaces it gained.
    let reach = if after == 0 { texts.end } else { page.texts.len() };
    for (i, text) in page.texts.iter_mut().enumerate().take(reach).skip(texts.start) {
        let by = if i < texts.end { moved[i - texts.start] } else { after };
        text.range = shift(text.range.start, by)..shift(text.range.end, by);
        for edge in &mut text.edges {
            edge.0 = shift(edge.0, by);
        }
    }
}

/// Where an image fill puts its whole image, and the part of it the fill shows, when the window can draw it
/// as one stretched picture: along the axes, the fill a rectangle inside the image or the image not repeated.
fn placed(
    fill: &anyrender::recording::FillCommand,
    brush: &peniko::ImageBrush,
    path: &BezPath,
) -> Option<(Rect, Rect)> {
    let [sx, ky, kx, sy, tx, ty] = (fill.transform * fill.brush_transform.unwrap_or(Affine::IDENTITY)).as_coeffs();
    if ky.abs() > 1e-6 || kx.abs() > 1e-6 || sx <= 0. || sy <= 0. {
        return None;
    }
    let shown = as_rect(path)?;
    #[expect(clippy::cast_possible_truncation, reason = "a body's coordinates fit an f32")]
    let place = Rect {
        x: tx as f32,
        y: ty as f32,
        width: (sx * f64::from(brush.image.width)) as f32,
        height: (sy * f64::from(brush.image.height)) as f32,
    };
    let inside = shown.x >= place.x - 0.5
        && shown.y >= place.y - 0.5
        && shown.x + shown.width <= place.x + place.width + 0.5
        && shown.y + shown.height <= place.y + place.height + 0.5;
    let pad = brush.sampler.x_extend == peniko::Extend::Pad && brush.sampler.y_extend == peniko::Extend::Pad;
    (inside || pad).then(|| (place, intersect(shown, place)))
}

/// Whether `command` opens a layer whose content is painted as one picture: it has a filter, a blend mode or a
/// mask.
fn isolates(command: &RenderCommand) -> bool {
    match command {
        RenderCommand::PushLayer(layer) => {
            layer.filter.is_some() || layer.backdrop_filter.is_some() || layer.blend != peniko::BlendMode::default()
        }
        RenderCommand::PushMaskLayer(_) => true,
        _ => false,
    }
}

/// Where a run of glyphs paints, with room for what reaches above and below its line.
#[expect(clippy::cast_possible_truncation, reason = "a body's coordinates fit an f32")]
fn run_area(run: &GlyphRunCommand) -> Rect {
    let (mut left, mut right) = (f64::MAX, f64::MIN);
    let mut baseline = 0.;
    for glyph in &run.glyphs {
        let at = run.transform * kurbo::Point::new(f64::from(glyph.x), f64::from(glyph.y));
        left = left.min(at.x);
        right = right.max(at.x);
        baseline = at.y;
    }
    let size = f64::from(run.font_size) * run.transform.as_coeffs()[0].abs();
    Rect {
        x: (left - size) as f32,
        y: (baseline - size * 1.5) as f32,
        width: (right - left + size * 2.) as f32,
        height: (size * 2.5) as f32,
    }
}

/// Where a box shadow paints: its box grown by its spread and blur, moved by its offset.
fn shadow_area(shadow: &anyrender::recording::BoxShadowCommand) -> Rect {
    let reach = shadow.spread.max(0.) + shadow.std_dev * 3. + 1.;
    let rect = shadow.box_shape.rect.inflate(reach, reach) + shadow.offset;
    to_rect(shadow.transform.transform_rect_bbox(rect))
}

/// `color` at `alpha`; nothing when it is clear.
fn rgba(color: peniko::Color, alpha: f32) -> Option<Rgba> {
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
        // A closed line ends where it starts, so a stroke joins its ends instead of capping them.
        PathEl::ClosePath => {
            if let Some(line) = lines.last_mut()
                && let (Some(&first), Some(&last)) = (line.first(), line.last())
                && first != last
            {
                line.push(first);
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

fn union(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    Rect {
        x,
        y,
        width: (a.x + a.width).max(b.x + b.width) - x,
        height: (a.y + a.height).max(b.y + b.height) - y,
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
    links.extend(markup::areas(document, ratio, followable));
    links
}

fn followable(href: &str) -> bool {
    let href = href.to_ascii_lowercase();
    ["http://", "https://", "mailto:"]
        .iter()
        .any(|scheme| href.starts_with(scheme))
}

/// How far right and down the laid-out boxes reach, in CSS pixels: the page's size.
///
/// The root's scroll width misses a table that overflows the full-width table around it, which is how mail centers
/// its fixed-width content. The root's height misses what overflows it, and a mail that holds `html` and `body` to
/// the viewport's height (`height: 100%`) puts all of its content there, as the page is laid out one pixel tall. A
/// box that clips its overflow (`overflow: hidden`) counts, but what it hides does not.
fn content_extent(document: &BaseDocument) -> (f32, f32) {
    let root = document.root_element();
    let (mut right, mut bottom) = (0_f32, root.final_layout().size.height);
    // Each box with whether what it holds may widen the page and lengthen it: a box clipping an axis stops it.
    let mut pending = vec![(root.id, true, true)];
    while let Some((id, wide, tall)) = pending.pop() {
        let Some(node) = document.get_node(id) else {
            continue;
        };
        // Text lies inside its element's box, and an element without styles sits under `display: none`.
        if !node.is_element() || node.primary_styles().is_none() {
            continue;
        }
        let corner = node.absolute_position(0., 0.);
        let size = node.final_layout().size;
        if wide {
            right = right.max(corner.x + size.width);
        }
        if tall {
            bottom = bottom.max(corner.y + size.height);
        }
        let overflow = taffy::CoreStyle::overflow(&node.layout_style());
        let (wide, tall) = (
            wide && overflow.x == taffy::Overflow::Visible,
            tall && overflow.y == taffy::Overflow::Visible,
        );
        if wide || tall {
            pending.extend(node.children.iter().map(|&child| (child, wide, tall)));
        }
    }
    (right, bottom)
}

/// Where browsers part from what Blitz does with a mail's `align` attribute, which Blitz only reads as
/// `text-align`: a table centred or floated by it, its cells' words aligned as its surroundings', a picture floated
/// or lined up. `:where` keeps those as weak as a browser's own hint, so any rule of the mail's wins.
const LEGACY_RULES: &str = "<style>\
:where(table[align]){text-align:inherit}\
:where(table[align=center i]){margin-left:auto;margin-right:auto}\
:where(table[align=left i],img[align=left i]){float:left}\
:where(table[align=right i],img[align=right i]){float:right}\
:where(img[align=middle i],img[align=absmiddle i],img[align=center i]){vertical-align:middle}\
:where(img[align=top i],img[align=texttop i]){vertical-align:top}\
:where(img[align=bottom i],img[align=absbottom i]){vertical-align:bottom}\
</style>";

/// Browsers ignore a table cell's `max-height` and `max-width`, and mails count on it: they set `max-height:1px`
/// on spacer cells as tall as their `height`. As the browser's own rule, it wins over the mail's `!important`.
const CELL_RULES: &str = "td,th{max-height:none!important;max-width:none!important}";

/// The browser's stylesheet, with [`CELL_RULES`].
fn user_agent_sheets() -> Vec<UserAgentStylesheet> {
    static CELLS: LazyLock<UserAgentStylesheet> = LazyLock::new(|| UserAgentStylesheet::parse(CELL_RULES));
    vec![UserAgentStylesheet::default_sheet(), CELLS.clone()]
}

/// `html` with [`LEGACY_RULES`] ahead of everything it styles, after its doctype so it keeps its rendering mode.
fn with_legacy_rules(html: &str) -> String {
    let lower = html.trim_start().get(..9).map(str::to_ascii_lowercase);
    let at = if lower.as_deref() == Some("<!doctype") {
        let start = html.len() - html.trim_start().len();
        html[start..].find('>').map_or(0, |end| start + end + 1)
    } else {
        0
    };
    let mut out = String::with_capacity(html.len() + LEGACY_RULES.len());
    out.push_str(&html[..at]);
    out.push_str(LEGACY_RULES);
    out.push_str(&html[at..]);
    out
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

/// `html` laid out in a page `width` logical pixels wide at `scale` logical pixels per CSS pixel, for a screen of
/// `density` device pixels per CSS pixel.
///
/// What it loads and `web` already has goes in as it is laid out; what `web` must fetch first is left out, and
/// `watch` names it.
fn lay_out(html: &str, width: u32, scale: f32, density: f32, web: &Web, watch: &Arc<Watch>) -> HtmlDocument {
    // The height only seeds the viewport: the document's own layout decides how tall the page is.
    let viewport = Viewport::new(width, 1, scale, ColorScheme::Light);
    let config = DocumentConfig {
        viewport: Some(viewport),
        font_ctx: Some(fonts()),
        net_provider: Some(web.provider(watch.clone())),
        ua_stylesheets: user_agent_sheets(),
        ..Default::default()
    };
    let mut document = HtmlDocument::from_html(html, config);
    let document_mut = document.as_mut();
    markup::complete(document_mut, density);
    // A stylesheet handed over names pictures and fonts, and a picture handed over changes the layout: each pass
    // takes in what the previous one was handed, until one is handed nothing new. The first one also gives the
    // cells' styles the columns are read from, and columns written in take another pass.
    let mut taken = usize::MAX;
    for pass in 0..LOAD_PASSES {
        let delivered = watch.delivered();
        if delivered == taken {
            break;
        }
        taken = delivered;
        document_mut.handle_messages();
        document_mut.resolve_at_time_origin();
        // Both run (`|`, not `||`), each on the first pass's styles.
        if pass == 0 && (markup::cells_kept(document_mut) | markup::column_widths(document_mut)) {
            taken = usize::MAX;
        }
    }
    document
}

/// The most times a layout takes in what it loaded: stylesheets, then what they name, then what that names.
const LOAD_PASSES: usize = 4;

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
