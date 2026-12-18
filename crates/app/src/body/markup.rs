//! What a mail's markup asks for that Blitz does not lay out, rewritten into markup it does: a picture named only
//! by `srcset` or by its `<picture>`'s sources, a video's poster, a table's caption, and the columns a table's
//! later rows size (see [`column_widths`]), and the cells a mail turns into blocks (see [`cells_kept`]). Image maps
//! become links in [`areas`].

use super::Link;
use blitz_dom::{Attribute, BaseDocument, CopyStyleGetters as _, Node, NodeId, local_name, qual_name};
use style::computed_values::table_layout::T as TableLayout;
use style::values::computed::Display;

/// Rewrites `document` before it is laid out; `density`, the screen's pixels per CSS pixel, picks among a
/// picture's sizes.
pub(super) fn complete(document: &mut BaseDocument, density: f32) {
    let mut sources = Vec::new();
    let mut posters = Vec::new();
    let mut captions = Vec::new();
    for (_, node) in document.tree().iter() {
        let Some(element) = node.element_data() else {
            continue;
        };
        let attr = |name| element.attr(name).map(str::trim).filter(|v| !v.is_empty());
        match element.name.local.as_ref() {
            "img" if attr(local_name!("src")).is_none() => {
                let chosen = attr(local_name!("srcset"))
                    .and_then(|set| pick(set, density))
                    .or_else(|| {
                        let parent = document.get_node(node.parent?)?;
                        (parent.data.is_element_with_tag_name(&local_name!("picture"))).then_some(())?;
                        parent.children.iter().find_map(|&id| {
                            let source = document.get_node(id)?.element_data()?;
                            let usable = source.name.local == local_name!("source")
                                && source.attr(local_name!("media")).is_none_or(|m| !for_dark(m));
                            usable.then(|| pick(source.attr(local_name!("srcset"))?, density))?
                        })
                    });
                if let Some(src) = chosen {
                    sources.push((node.id, src.to_owned()));
                }
            }
            "video" => {
                if let Some(poster) = attr(local_name!("poster")) {
                    let kept = element
                        .attrs()
                        .iter()
                        .filter(|a| matches!(a.name.local.as_ref(), "width" | "height" | "style" | "class" | "id"))
                        .cloned()
                        .collect::<Vec<Attribute>>();
                    posters.push((node.id, poster.to_owned(), kept));
                }
            }
            "caption" => {
                let table = node.parent.filter(|&p| {
                    document
                        .get_node(p)
                        .is_some_and(|t| t.data.is_element_with_tag_name(&local_name!("table")))
                });
                let below = attr(local_name!("align")).is_some_and(|a| a.eq_ignore_ascii_case("bottom"))
                    || attr(local_name!("style")).is_some_and(|s| s.replace(' ', "").contains("caption-side:bottom"));
                let style = attr(local_name!("style")).unwrap_or_default().to_owned();
                if let Some(table) = table {
                    captions.push((node.id, table, below, style));
                }
            }
            _ => {}
        }
    }
    let mut mutator = document.mutate();
    for (img, src) in sources {
        mutator.set_attribute(img, qual_name!("src"), &src);
    }
    // A video plays nothing in a mail: its poster shows in its place, as a picture.
    for (video, poster, attrs) in posters {
        let img = mutator.create_element(qual_name!("img", html), attrs);
        mutator.insert_nodes_before(video, &[img]);
        mutator.remove_node(video);
        mutator.set_attribute(img, qual_name!("src"), &poster);
    }
    // A caption reads as a centred line just above its table (or below, when it asks to be).
    for (caption, table, below, style) in captions {
        let style = format!("text-align:center;{style}");
        let line = mutator.create_element(
            qual_name!("div", html),
            vec![Attribute {
                name: qual_name!("style"),
                value: style,
            }],
        );
        mutator.reparent_children(caption, line);
        if below {
            mutator.insert_nodes_after(table, &[line]);
        } else {
            mutator.insert_nodes_before(table, &[line]);
        }
        mutator.remove_node(caption);
    }
}

/// Blitz sizes a table's columns by its first row's cells alone, as browsers do only for a fixed table; laying out
/// automatically, they take a column's width from whichever row gives one. A mail that opens a table with a row
/// spanning every column (a spacer) loses its narrow side columns, and the room goes to all of them alike. The
/// columns such a table's later rows size are written in as `<col>`s, which Blitz reads first; `document` must
/// have been laid out once, for the cells' styles and paddings. Says whether it wrote any.
pub(super) fn column_widths(document: &mut BaseDocument) -> bool {
    let mut tables = Vec::new();
    for (_, node) in document.tree().iter() {
        if !node.data.is_element_with_tag_name(&local_name!("table")) {
            continue;
        }
        if node
            .primary_styles()
            .is_none_or(|s| s.clone_table_layout() == TableLayout::Fixed)
        {
            continue;
        }
        let children: Vec<&Node> = node.children.iter().filter_map(|&id| document.get_node(id)).collect();
        if children.iter().any(|c| is_any(c, &["col", "colgroup"])) {
            continue;
        }
        let rows = children.iter().flat_map(|c| {
            if is_any(c, &["tr"]) {
                vec![*c]
            } else if is_any(c, &["thead", "tbody", "tfoot"]) {
                c.children
                    .iter()
                    .filter_map(|&id| document.get_node(id))
                    .filter(|r| is_any(r, &["tr"]))
                    .collect()
            } else {
                Vec::new()
            }
        });
        let mut widths: Vec<Option<f32>> = Vec::new();
        let mut later = false;
        // For each column, how many more rows a cell from above holds it for.
        let mut held: Vec<u16> = Vec::new();
        for (index, row) in rows.enumerate() {
            for h in &mut held {
                *h = h.saturating_sub(1);
            }
            let mut column = 0;
            for cell in row.children.iter().filter_map(|&id| document.get_node(id)) {
                let Some(element) = cell.element_data().filter(|_| is_any(cell, &["td", "th"])) else {
                    continue;
                };
                while held.get(column).is_some_and(|&h| h > 0) {
                    column += 1;
                }
                let span = |name| {
                    element
                        .attr(name)
                        .and_then(|v| v.trim().parse::<u16>().ok())
                        .unwrap_or(1)
                        .max(1)
                };
                let (colspan, rowspan) = (span(local_name!("colspan")), span(local_name!("rowspan")));
                if colspan == 1
                    && widths.get(column).copied().flatten().is_none()
                    && let Some(width) = cell_width(cell)
                {
                    widths.resize(widths.len().max(column + 1), None);
                    widths[column] = Some(width);
                    later |= index > 0;
                }
                let end = column + usize::from(colspan);
                held.resize(held.len().max(end), 0);
                held[column..end].iter_mut().for_each(|h| *h = rowspan);
                column = end;
            }
        }
        if later {
            tables.push((node.id, widths));
        }
    }
    let wrote = !tables.is_empty();
    let mut mutator = document.mutate();
    for (table, widths) in tables {
        let group = mutator.create_element(qual_name!("colgroup", html), Vec::new());
        for width in widths {
            let attrs = width.map_or_else(Vec::new, |width| {
                vec![Attribute {
                    name: qual_name!("style"),
                    value: format!("width:{width}px"),
                }]
            });
            let column = mutator.create_element(qual_name!("col", html), attrs);
            mutator.append_children(group, &[column]);
        }
        mutator.prepend_nodes(table, &[group]);
    }
    wrote
}

/// A row's cell styled as something else than a cell (`display:block`, often with `!important`, to stack a mail's
/// columns) stays in its row in a browser, wrapped in a cell of its own; Blitz drops it, words and all. Such a cell
/// is put back as a cell, which shows it where a browser does; one hidden (`display:none`) stays hidden. `document`
/// must have been laid out once, for the cells' styles. Says whether it changed any.
pub(super) fn cells_kept(document: &mut BaseDocument) -> bool {
    let mut cells = Vec::new();
    for (_, node) in document.tree().iter() {
        let Some(element) = node.element_data().filter(|_| is_any(node, &["td", "th"])) else {
            continue;
        };
        let in_row = node
            .parent
            .and_then(|p| document.get_node(p))
            .is_some_and(|row| is_any(row, &["tr"]));
        let Some(display) = node.primary_styles().map(|s| s.clone_display()) else {
            continue;
        };
        if in_row && display != Display::TableCell && display != Display::None {
            let mut attrs: Vec<Attribute> = element
                .attrs()
                .iter()
                .filter(|a| a.name.local != local_name!("style"))
                .cloned()
                .collect();
            let style = element.attr(local_name!("style")).unwrap_or_default();
            attrs.push(Attribute {
                name: qual_name!("style"),
                value: format!("{style};display:table-cell!important"),
            });
            cells.push((node.id, element.name.clone(), attrs));
        }
    }
    let changed = !cells.is_empty();
    // Blitz keeps the boxes it built for a table when a cell's display changes: the cell is built anew.
    let mut mutator = document.mutate();
    for (old, name, attrs) in cells {
        let cell = mutator.create_element(name, attrs);
        mutator.reparent_children(old, cell);
        mutator.insert_nodes_before(old, &[cell]);
        mutator.remove_node(old);
    }
    changed
}

/// Whether a `<source>`'s media query picks it for a dark screen: the reader shows mail light.
fn for_dark(media: &str) -> bool {
    let query: String = media.chars().filter(|c| !c.is_whitespace()).collect();
    query.to_ascii_lowercase().contains("prefers-color-scheme:dark")
}

fn is_any(node: &Node, tags: &[&str]) -> bool {
    node.element_data()
        .is_some_and(|e| tags.contains(&e.name.local.as_ref()))
}

/// The width a cell asks its column for, border and padding included, when it asks for a length.
fn cell_width(cell: &Node) -> Option<f32> {
    use taffy::CoreStyle as _;
    cell.primary_styles()?;
    let style = cell.layout_style();
    let width = style.size().width;
    if width.tag() != taffy::CompactLength::LENGTH_TAG {
        return None;
    }
    let mut total = width.value();
    if style.box_sizing() == taffy::BoxSizing::ContentBox {
        let frame = cell.final_layout();
        total += frame.padding.left + frame.padding.right + frame.border.left + frame.border.right;
    }
    Some(total)
}

/// The address in a `srcset` sharpest at `scale`: the widest when sizes are given in widths, else the smallest
/// density at or above `scale`, else the densest.
fn pick(srcset: &str, scale: f32) -> Option<&str> {
    let candidates = candidates(srcset);
    if candidates.iter().any(|c| c.1.is_none()) {
        return candidates.iter().max_by_key(|c| c.2).map(|c| c.0);
    }
    let density = |c: &(&str, Option<f32>, u32)| c.1.unwrap_or(1.);
    candidates
        .iter()
        .filter(|c| density(c) >= scale - 0.01)
        .min_by(|a, b| density(a).total_cmp(&density(b)))
        .or_else(|| candidates.iter().max_by(|a, b| density(a).total_cmp(&density(b))))
        .map(|c| c.0)
}

/// A `srcset`'s candidates: an address, its density (none when it gives a width) and its width. An address runs
/// to the next blank, so a `data:` address's commas stay in it.
fn candidates(srcset: &str) -> Vec<(&str, Option<f32>, u32)> {
    let mut found = Vec::new();
    let mut rest = srcset;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == ',');
        if rest.is_empty() {
            return found;
        }
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let mut address = &rest[..end];
        rest = &rest[end..];
        let mut descriptor = "";
        if address.ends_with(',') {
            address = address.trim_end_matches(',');
        } else {
            let close = rest.find(',').unwrap_or(rest.len());
            descriptor = rest[..close].trim();
            rest = &rest[close..];
        }
        let (mut density, mut width) = (Some(1.), 0);
        for part in descriptor.split_whitespace() {
            if let Some(x) = part.strip_suffix('x').and_then(|x| x.parse().ok()) {
                density = Some(x);
            } else if let Some(w) = part.strip_suffix('w').and_then(|w| w.parse().ok()) {
                density = None;
                width = w;
            }
        }
        if !address.is_empty() {
            found.push((address, density, width));
        }
    }
}

/// The areas of every picture with a `usemap` as links over where the picture is laid out, in layout units times
/// `ratio`; `followable` says which addresses become links.
pub(super) fn areas(document: &BaseDocument, ratio: f32, followable: impl Fn(&str) -> bool) -> Vec<Link> {
    let mut maps: Vec<(String, NodeId)> = Vec::new();
    let mut users = Vec::new();
    for (_, node) in document.tree().iter() {
        let Some(element) = node.element_data() else {
            continue;
        };
        match element.name.local.as_ref() {
            "map" => {
                for name in [local_name!("name"), local_name!("id")] {
                    if let Some(name) = element.attr(name) {
                        maps.push((name.to_owned(), node.id));
                    }
                }
            }
            "img" => {
                if let Some(name) = element
                    .attr(local_name!("usemap"))
                    .and_then(|u| u.trim().strip_prefix('#'))
                {
                    users.push((node.id, name.to_owned()));
                }
            }
            _ => {}
        }
    }
    let mut areas = Vec::new();
    for (img, name) in users {
        let Some(&(_, map)) = maps.iter().find(|m| m.0 == name) else {
            continue;
        };
        let (Some(node), Some(rect)) = (document.get_node(img), document.get_client_bounding_rect(img)) else {
            continue;
        };
        let frame = node.final_layout();
        #[expect(clippy::cast_possible_truncation, reason = "a body's coordinates fit an f32")]
        let (left, top) = (
            rect.x as f32 + frame.border.left + frame.padding.left,
            rect.y as f32 + frame.border.top + frame.padding.top,
        );
        let (width, height) = (frame.content_box_width(), frame.content_box_height());
        let mut pending = vec![map];
        while let Some(id) = pending.pop() {
            let Some(child) = document.get_node(id) else { continue };
            pending.extend(child.children.iter().rev().copied());
            let Some(area) = child.element_data().filter(|e| e.name.local == local_name!("area")) else {
                continue;
            };
            let Some(href) = area.attr(local_name!("href")).map(str::trim).filter(|h| followable(h)) else {
                continue;
            };
            let shape = area.attr(local_name!("shape")).unwrap_or("rect").to_ascii_lowercase();
            let coords: Vec<f32> = area
                .attr(local_name!("coords"))
                .unwrap_or_default()
                .split(|c: char| c == ',' || c.is_whitespace())
                .filter_map(|n| n.trim().parse().ok())
                .collect();
            let bounds = match (shape.as_str(), coords.as_slice()) {
                ("default", _) => Some((0., 0., width, height)),
                ("circle" | "circ", [x, y, r, ..]) => Some((x - r, y - r, x + r, y + r)),
                ("poly" | "polygon", points) if points.len() >= 6 => {
                    let xs = points.iter().step_by(2);
                    let ys = points.iter().skip(1).step_by(2);
                    Some((
                        xs.clone().copied().fold(f32::MAX, f32::min),
                        ys.clone().copied().fold(f32::MAX, f32::min),
                        xs.copied().fold(f32::MIN, f32::max),
                        ys.copied().fold(f32::MIN, f32::max),
                    ))
                }
                ("rect" | "rectangle", [a, b, c, d, ..]) => Some((a.min(*c), b.min(*d), a.max(*c), b.max(*d))),
                _ => None,
            };
            if let Some((x0, y0, x1, y1)) = bounds {
                let (x0, y0) = (x0.clamp(0., width), y0.clamp(0., height));
                let (x1, y1) = (x1.clamp(0., width), y1.clamp(0., height));
                if x1 > x0 && y1 > y0 {
                    areas.push(Link {
                        x: (left + x0) * ratio,
                        y: (top + y0) * ratio,
                        width: (x1 - x0) * ratio,
                        height: (y1 - y0) * ratio,
                        href: href.to_owned(),
                    });
                }
            }
        }
    }
    areas
}
