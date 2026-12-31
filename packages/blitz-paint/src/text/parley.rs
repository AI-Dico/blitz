use anyrender::{AntiAliasing, GlyphPixelSnap, PaintScene};
use blitz_dom::CopyStyleGetters;
use blitz_dom::node::{INLINE_BOX_CHAR, TextBrush, TextOverflowCut};
use blitz_dom::{BaseDocument, Node, NodeId};
use kurbo::{Affine, Rect};
use parley::{Affinity, Cursor, GlyphRun, Layout, Line, PositionedLayoutItem, Selection};
use peniko::Fill;
use std::collections::HashMap;
use std::sync::Arc;
use style::values::computed::TextDecorationLine;
use style::values::specified::box_::{DisplayInside, DisplayOutside};

use crate::color::{Color, ToColorColor as _};
use crate::text_decorations::{
    AtomicInline, DecorationRunGeometry, DecorationStackEntry, LineDecoration, ResolvedDecoration,
    ResolvedTextShadow, WinAscentCache, draw_line_text_shadows, flush_line_decorations,
    resolve_decoration_entry,
};
use crate::{FONT_EMBOLDEN_ENABLED, SELECTION_COLOR};

/// Draw the background of a `::first-letter` behind its text. It covers the advance of the letter
/// and its font's ascent/descent. The boxes around it are painted before.
pub(crate) fn draw_first_letter_background<'a>(
    scene: &mut impl PaintScene,
    lines: impl Iterator<Item = Line<'a, TextBrush>>,
    doc: &BaseDocument,
    transform: Affine,
    inline_root_id: NodeId,
    scale: f64,
) {
    let mut fill = |node_id, color, rect: Rect| {
        let offset = inline_offset(doc, node_id, inline_root_id, scale);
        let transform = transform * Affine::translate(offset);
        scene.fill(
            Fill::NonZero,
            transform,
            color,
            None,
            &snap_to_pixels(rect, transform),
            AntiAliasing::Enabled,
        );
    };
    for line in lines {
        let mut pending: Option<(NodeId, Color, Rect)> = None;
        for item in line.items() {
            let PositionedLayoutItem::GlyphRun(glyph_run) = item else {
                continue;
            };

            let brush = glyph_run.style().brush;
            let Some(node) = doc.get_node(brush.id) else {
                continue;
            };
            let node = node.inline_text_owner();
            let node_id = node.id;
            // The letter goes with its span, so it has the sticky offset of that.
            if let Some(node) = brush.first_letter.and_then(|id| doc.get_node(id)) {
                if node.is_hidden() {
                    continue;
                }
                let Some(styles) = node.primary_styles() else {
                    continue;
                };

                let current_color = styles.clone_color();
                let bg_color = styles
                    .get_background()
                    .background_color
                    .resolve_to_absolute(&current_color)
                    .as_srgb_color();
                if bg_color == Color::TRANSPARENT {
                    continue;
                }

                let metrics = glyph_run.span_metrics();
                let x = glyph_run.offset() as f64;
                let w = glyph_run.advance() as f64;
                let baseline = glyph_run.baseline() as f64;
                let y0 = baseline - metrics.ascent as f64;
                let y1 = baseline + metrics.descent as f64;
                let rect = Rect::new(x, y0, x + w, y1);

                // A split at a fractional x must not leave an antialiasing seam
                // through a continuous background on the containing span.
                if let Some((id, color, prev)) = &mut pending
                    && *id == node_id
                    && *color == bg_color
                    && prev.x1 == rect.x0
                    && prev.y0 == rect.y0
                    && prev.y1 == rect.y1
                {
                    prev.x1 = rect.x1;
                } else if let Some((id, color, rect)) = pending.replace((node_id, bg_color, rect)) {
                    fill(id, color, rect);
                }
            }
        }
        if let Some((id, color, rect)) = pending {
            fill(id, color, rect);
        }
    }
}

/// Per glyph run values recorded while walking a line, so the line can be painted in
/// passes (shadows beneath, then glyphs) without re-resolving styles.
pub(crate) struct RunRecord {
    pub(crate) glyphs: std::ops::Range<usize>,
    pub(crate) sticky_offset: kurbo::Vec2,
    pub(crate) fill_color: Color,
    pub(crate) shadows: Option<Arc<[ResolvedTextShadow]>>,
}

/// Reusable scratch storage for drawing text across all inline formatting contexts in a
/// document. The vectors are cleared between uses without releasing their allocations.
#[derive(Default)]
pub(crate) struct DrawTextContext {
    stack: Vec<DecorationStackEntry>,
    path_scratch: Vec<NodeId>,
    ancestors: Vec<NodeId>,
    deco_boxes: Vec<LineDecoration>,
    atomic_inlines: Vec<AtomicInline>,
    box_ends: HashMap<NodeId, (usize, usize)>,
    run_records: Vec<RunRecord>,
    win_ascent_ratios: WinAscentCache,
}

#[derive(Clone, Copy)]
pub(crate) struct TextPaintOptions {
    /// Visible horizontal interval in the marker's own coordinates.
    pub marker_clip: Option<(f32, f32)>,
    pub scale: f64,
    pub brush_override: Option<Color>,
    pub hint: bool,
    /// Whether boxes around the inline root decorate the text (not so for markers).
    pub propagate_decorations: bool,
}

/// Visible glyph indices in paint order across all the styled runs of this line.
fn visible_glyphs(
    line: &Line<'_, TextBrush>,
    cut: Option<TextOverflowCut>,
    marker_clip: Option<(f32, f32)>,
) -> std::ops::Range<usize> {
    if let Some((left, right)) = marker_clip {
        // Keep partially visible atoms for the overflow clip to slice. In a
        // ligature the first cluster owns all glyphs and their full advance.
        let mut x = 0.;
        let mut range = 0..0;
        for cluster in line.runs().flat_map(|run| run.visual_clusters()) {
            if x >= right {
                break;
            }
            for glyph in cluster.glyphs() {
                x += glyph.advance;
                range.end += 1;
            }
            if x <= left {
                range.start = range.end;
            }
        }
        range
    } else if let Some(cut) = cut {
        // Count whole clusters: a zero-advance mark can precede its base in paint order.
        let mut x = line.metrics().inline_min_coord + line.metrics().offset;
        let boundary = line
            .runs()
            .flat_map(|run| run.visual_clusters())
            .take_while(|cluster| {
                let start = x;
                x += cluster.advance();
                cut.hides(start, x) == cut.is_rtl
            })
            .map(|cluster| cluster.glyphs().count())
            .sum::<usize>();
        if cut.is_rtl {
            boundary..usize::MAX
        } else {
            0..boundary
        }
    } else {
        0..usize::MAX
    }
}

fn is_html_table(node: &Node) -> bool {
    node.element_data().is_some_and(|el| {
        el.name.ns == blitz_dom::ns!(html) && el.name.local == blitz_dom::local_name!("table")
    })
}

/// Pushes the boxes around `container` whose decorations reach its text, innermost first.
/// A decoration propagates to all in-flow children of its box, but not into atomic inlines,
/// floats and out-of-flow boxes: <https://drafts.csswg.org/css-text-decor-4/#line-decoration>.
fn collect_decorating_ancestors<const QUIRKS: bool>(
    doc: &BaseDocument,
    container: NodeId,
    ancestors: &mut Vec<NodeId>,
) {
    let mut walk = doc.get_node(container);
    while let Some(node) = walk {
        let parent = node.parent.and_then(|id| doc.get_node(id));
        if QUIRKS && is_html_table(node) {
            break;
        }
        if let Some(styles) = node.primary_styles()
            // Without a box, `position` and `float` do nothing either.
            && styles.clone_display().inside() != DisplayInside::Contents
        {
            // An inline button is laid out as an inline block, but by its computed display
            // the decoration goes on, and WPT wants it to.
            let display = styles.clone_display();
            let atomic = display.outside() == DisplayOutside::Inline
                && display.inside() != DisplayInside::Flow;
            let floating = styles.clone_float().is_floating();
            if atomic || node.is_out_of_flow() || (floating && !is_flex_or_grid_item(doc, parent)) {
                break;
            }
        }
        if let Some(parent) = parent
            && let Some(styles) = parent.primary_styles()
            && !styles.get_text().text_decoration_line.is_empty()
        {
            ancestors.push(parent.id);
        }
        walk = parent;
    }
}

/// Whether the box of a child of `parent` is a flex or grid item, which cannot float.
fn is_flex_or_grid_item<'a>(doc: &'a BaseDocument, mut parent: Option<&'a Node>) -> bool {
    while let Some(node) = parent {
        let Some(styles) = node.primary_styles() else {
            return false;
        };
        match styles.clone_display().inside() {
            DisplayInside::Contents => parent = node.parent.and_then(|id| doc.get_node(id)),
            DisplayInside::Flex | DisplayInside::Grid | DisplayInside::GridLanes => return true,
            _ => return false,
        }
    }
    false
}

/// The clusters of a line in visual order: where each starts and ends, and its text range.
fn positioned_clusters<'a>(
    line: &Line<'a, TextBrush>,
) -> impl Iterator<Item = (f64, f64, std::ops::Range<usize>)> + use<'a> {
    let mut x = line.metrics().inline_min_coord + line.metrics().offset;
    line.runs()
        .flat_map(|run| run.visual_clusters())
        .map(move |cluster| {
            let start = x;
            x += cluster.advance();
            (start as f64, x as f64, cluster.text_range())
        })
}

/// Whether decorations skip this character at the ends of a line: a space, except for the narrow
/// no-break space. <https://drafts.csswg.org/css-text-decor-4/#text-decoration-skip-spaces-property>
fn is_skipped_space(c: char) -> bool {
    c.is_whitespace() && c != '\u{202f}'
}

/// The part of a line that decorations cover when there are spaces at its ends, which they
/// skip, or `None` when they cover all of it, as in a line of spaces only.
fn extent_without_end_spaces(line: &Line<'_, TextBrush>, text: &str) -> Option<(f64, f64)> {
    let range = line.text_range();
    let line_text = text.get(range.clone())?;
    let rest = line_text.trim_start_matches(is_skipped_space);
    let start = range.end - rest.len();
    let end = start + rest.trim_end_matches(is_skipped_space).len();
    if (start, end) == (range.start, range.end) {
        return None;
    }
    positioned_clusters(line)
        .filter(|(_, _, range)| range.start < end && range.end > start)
        .map(|(x0, x1, _)| (x0, x1))
        .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
}

/// Finds the first and the last line on which each box has text to decorate. A box without any
/// has no entry.
fn collect_ends_of_boxes<'a>(
    lines: impl Iterator<Item = Line<'a, TextBrush>>,
    text: &str,
    doc: &BaseDocument,
    ends: &mut HashMap<NodeId, (usize, usize)>,
) {
    let blank = |c: char| is_skipped_space(c) || c == INLINE_BOX_CHAR;
    for (index, line) in lines.enumerate() {
        let mut previous = None;
        for cluster in line.runs().flat_map(|run| run.clusters()) {
            let id = cluster.style().brush.id;
            if previous == Some(id)
                || text
                    .get(cluster.text_range())
                    .is_some_and(|text| text.chars().all(blank))
            {
                continue;
            }
            previous = Some(id);
            // What is around a box that this line already has was seen with it.
            let mut walk = doc.get_node(id);
            while let Some(node) = walk
                && ends.get(&node.id).is_none_or(|(_, last)| *last < index)
            {
                ends.entry(node.id).or_insert((index, index)).1 = index;
                walk = node.parent.and_then(|id| doc.get_node(id));
            }
        }
    }
}

/// Paints the text of `lines`. `text` is what the lines were made from, or empty for a marker or
/// an editor, whose decorations also cover the spaces at the ends of a line.
/// `text_overflow_cuts` is where `text-overflow` cuts the lines it truncates, as
/// `(line index, cut)` in line order: content past a cut is not painted.
#[allow(clippy::too_many_arguments)]
pub(crate) fn stroke_text<'a>(
    scene: &mut impl PaintScene,
    lines: impl Iterator<Item = Line<'a, TextBrush>> + Clone,
    text: &str,
    doc: &BaseDocument,
    transform: Affine,
    options: TextPaintOptions,
    inline_root_id: NodeId,
    context: &mut DrawTextContext,
    text_overflow_cuts: &[(usize, TextOverflowCut)],
) {
    if doc.quirks_mode() == blitz_dom::QuirksMode::Quirks {
        stroke_text_in::<true>(
            scene,
            lines,
            text,
            doc,
            transform,
            options,
            inline_root_id,
            context,
            text_overflow_cuts,
        )
    } else {
        stroke_text_in::<false>(
            scene,
            lines,
            text,
            doc,
            transform,
            options,
            inline_root_id,
            context,
            text_overflow_cuts,
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn stroke_text_in<'a, const QUIRKS: bool>(
    scene: &mut impl PaintScene,
    lines: impl Iterator<Item = Line<'a, TextBrush>> + Clone,
    text: &str,
    doc: &BaseDocument,
    transform: Affine,
    options: TextPaintOptions,
    inline_root_id: NodeId,
    context: &mut DrawTextContext,
    text_overflow_cuts: &[(usize, TextOverflowCut)],
) {
    let TextPaintOptions {
        marker_clip,
        scale,
        brush_override,
        hint,
        propagate_decorations,
    } = options;
    let DrawTextContext {
        stack,
        path_scratch,
        ancestors,
        deco_boxes,
        atomic_inlines,
        box_ends,
        run_records,
        win_ascent_ratios,
    } = context;
    stack.clear();
    path_scratch.clear();
    deco_boxes.clear();
    box_ends.clear();
    run_records.clear();
    // An anonymous inline root is not on the DOM path of its runs, its container is.
    // Generated content is a box of its own.
    let mut container = inline_root_id;
    while let Some(node) = doc.get_node(container)
        && node.is_anonymous()
        && let Some(parent) = node.parent.and_then(|id| doc.get_node(id))
        && ![parent.before(), parent.after()].contains(&Some(container))
    {
        container = parent.id;
    }
    let root_font_size = doc
        .get_node(container)
        .and_then(|node| node.primary_styles())
        .map_or(0.0, |styles| {
            styles.get_font().font_size.used_size().px() as f64
        });
    ancestors.clear();
    if propagate_decorations {
        collect_decorating_ancestors::<QUIRKS>(doc, container, ancestors);
    }

    let mut has_box_ends = false;
    let mut ends_of_box = |id| {
        if !has_box_ends {
            collect_ends_of_boxes(lines.clone(), text, doc, box_ends);
            has_box_ends = true;
        }
        box_ends.get(&id).copied()
    };

    // Persistent stack mirroring the ancestor path (decorating ancestors -> inline root ->
    // current run's node) as we walk the runs. The `text-decoration-*` properties are *not*
    // inherited; instead a decoration set on an ancestor is propagated to the
    // descendant text it wraps. Rather than re-resolving styles for the whole
    // ancestor chain on every run, we cache each node's resolved values here and,
    // for each run, only resolve styles for the nodes newly descended into (popping
    // as we ascend). `path_scratch` is a reusable buffer for the run's node path.
    let mut remaining_cuts = text_overflow_cuts.iter().peekable();
    for (line_index, line) in lines.clone().enumerate() {
        // Where `text-overflow` cuts this line, if it truncates it.
        let cut = remaining_cuts
            .next_if(|(index, _)| *index == line_index)
            .map(|(_, cut)| *cut);
        let mut visible = visible_glyphs(&line, cut, marker_clip);
        // Decorations accumulated for this line, keyed by decorating box, so each box is
        // painted once (spanning all its runs) using its own font — matching Firefox, which
        // draws one decoration per box rather than one stepped segment per differently-sized
        // run. Clearing preserves the allocation for the next line and inline context.
        deco_boxes.clear();
        atomic_inlines.clear();
        let mut decoration_start = 0;
        run_records.clear();
        let mut line_has_shadows = false;
        // Computed at the first decorated run of the line.
        let mut extent: Option<Option<(f64, f64)>> = None;
        // The underline of the text an input method is composing on this line, spanning its runs.
        let mut composing: Option<LineDecoration> = None;

        // Pass 1: resolve styles for every glyph run on the line (recording the values
        // needed to paint it) and accumulate decorations. Painting is deferred so text
        // shadows can be drawn beneath *all* of the line's text and decorations.
        for (item_index, item) in line.items().enumerate() {
            let glyph_run = match item {
                PositionedLayoutItem::GlyphRun(glyph_run) => glyph_run,
                PositionedLayoutItem::InlineBox(inline_box) => {
                    if inline_box.width > 0.0 {
                        let x = inline_box.x as f64;
                        atomic_inlines.push(AtomicInline {
                            node_id: inline_box_node(doc, inline_root_id, inline_box.id),
                            min_x: x,
                            max_x: x + inline_box.width as f64,
                        });
                    }
                    continue;
                }
            };
            let run = glyph_run.run();
            let font = run.font();
            let font_size = run.font_size();
            let metrics = run.font_metrics();
            let style = glyph_run.style();

            let css_font_size = font_size as f64 / scale;

            // Reconcile the stack with this run's ancestor path. Build the path
            // (outermost ancestor -> run node), keep the shared prefix already on the stack,
            // pop the rest, and resolve styles only for the newly-descended nodes.
            path_scratch.clear();
            path_scratch.extend(style.brush.first_letter);
            let run_node_id = doc
                .get_node(style.brush.id)
                .map_or(style.brush.id, |node| node.inline_text_owner().id);
            let mut walk_id = Some(run_node_id);
            // How many boxes at the start of the path hold the whole line.
            let mut around_line = 0;
            while let Some(node_id) = walk_id {
                path_scratch.push(node_id);
                if node_id == container {
                    path_scratch.extend_from_slice(ancestors);
                    around_line = ancestors.len() + 1;
                    break;
                }
                let Some(node) = doc.get_node(node_id) else {
                    break;
                };
                // §3.11 also applies when CSS makes a table an inline box.
                if QUIRKS && is_html_table(node) {
                    break;
                }
                walk_id = node.parent;
            }
            path_scratch.reverse();

            let shared = stack
                .iter()
                .zip(path_scratch.iter())
                .take_while(|(entry, node_id)| entry.node_id == **node_id)
                .count();
            // Entering or leaving an inline table changes the root of the
            // decoration path. Don't join runs across that gap.
            if QUIRKS && shared == 0 {
                decoration_start = deco_boxes.len();
            }
            stack.truncate(shared);
            for &node_id in &path_scratch[shared..] {
                let entry = resolve_decoration_entry(doc, node_id, stack.last(), scale);
                stack.push(entry);
            }

            // The glyph colour and `text-shadow` come from the run's own node (the stack
            // top): both inherit, so the innermost inline element already carries the
            // right values. Shadows are not part of a `background-clip: text` mask, so
            // they are dropped when the brush is overridden.
            let (fill_color, shadows) = stack
                .last()
                .map(|e| (e.fill_color, e.text_shadows.clone()))
                .unwrap_or((Color::BLACK, None));
            let fill_color = brush_override.unwrap_or(fill_color);
            let shadows = shadows.filter(|_| brush_override.is_none());
            line_has_shadows |= shadows.is_some();
            let sticky_offset = inline_offset(doc, run_node_id, inline_root_id, scale);
            let is_hidden = stack.last().is_some_and(|entry| entry.is_hidden);
            let glyphs = if is_hidden { 0..0 } else { visible.clone() };
            if visible.start > 0 || (visible.end != usize::MAX && visible.end > 0) {
                let count = glyph_run.glyphs().take(visible.end).count();
                visible.start = visible.start.saturating_sub(count);
                if visible.end != usize::MAX {
                    visible.end -= count;
                }
            }
            run_records.push(RunRecord {
                glyphs,
                sticky_offset,
                fill_color,
                shadows,
            });
            if is_hidden {
                let x = glyph_run.offset() as f64;
                atomic_inlines.push(AtomicInline {
                    node_id: run_node_id,
                    min_x: x,
                    max_x: x + glyph_run.advance() as f64,
                });
                continue;
            }

            // Accumulate this run's contribution to each decorating box on its ancestor
            // path. The decoration is drawn once per box after the whole line has been
            // walked (see `flush_line_decorations`), so mixed font sizes within a box
            // produce a single straight line rather than one stepped segment per run.
            let geometry = DecorationRunGeometry {
                baseline: glyph_run.baseline(),
                ascent: metrics.ascent,
                descent: metrics.descent,
                underline_offset: metrics.underline_offset,
                underline_size: metrics.underline_size,
                strikethrough_size: metrics.strikethrough_size,
                font: font.clone(),
                font_size,
                css_font_size,
            };
            let mut run_x0 = glyph_run.offset() as f64;
            let mut run_x1 = run_x0 + glyph_run.advance() as f64;
            // Decorations stop at the cut. The marker itself is not decorated, as in Chrome.
            if let Some(cut) = cut {
                let Some((x0, x1)) = cut.clamp(run_x0 as f32, run_x1 as f32) else {
                    continue;
                };
                (run_x0, run_x1) = (x0 as f64, x1 as f64);
            }

            let (mut deco_x0, mut deco_x1) = (run_x0, run_x1);
            // Whether the run has only spaces from an end of the line, and whether decorations skip
            // them.
            let (mut blank, mut skipped) = (false, false);
            if stack.iter().any(|entry| entry.decoration.is_some())
                && let Some((x0, x1)) =
                    *extent.get_or_insert_with(|| extent_without_end_spaces(&line, text))
            {
                // The sums of advances can differ in the last digits.
                const EPSILON: f64 = 0.01;
                blank = run_x1.min(x1) - run_x0.max(x0) < EPSILON;
                if !blank {
                    (deco_x0, deco_x1) = (run_x0.max(x0), run_x1.min(x1));
                } else {
                    skipped = !positioned_clusters(&line).any(|(x0, x1, range)| {
                        x0 > run_x0 - EPSILON
                            && x1 < run_x1 + EPSILON
                            && text.get(range).is_some_and(|text| text.contains('\u{a0}'))
                    });
                }
            }

            for (depth, entry) in stack.iter().enumerate() {
                if entry.decoration.is_none() {
                    continue;
                }
                // The items of a run are in visual order as well.
                let item_index = item_index as isize;
                let logical_index = if run.is_rtl() {
                    -item_index
                } else {
                    item_index
                };
                let text_order = (run.text_range().start, logical_index);
                let idx =
                    match deco_boxes.iter().skip(decoration_start).position(|d| {
                        d.node_id == entry.node_id && d.sticky_offset == sticky_offset
                    }) {
                        Some(idx) => decoration_start + idx,
                        None => {
                            let deco = entry.decoration.clone().unwrap();
                            // Only text with an inset pays for looking at the other lines, once.
                            let ends = deco
                                .is_inset_at_ends_of_box()
                                .then(|| ends_of_box(entry.node_id))
                                .flatten();
                            deco_boxes.push(LineDecoration {
                                node_id: entry.node_id,
                                around_line: depth < around_line,
                                starts: ends.is_none_or(|(first, _)| line_index <= first),
                                ends: ends.is_none_or(|(_, last)| line_index >= last),
                                text_order,
                                sticky_offset,
                                deco,
                                blank,
                                min_x: f64::INFINITY,
                                max_x: f64::NEG_INFINITY,
                                own: None,
                                first: None,
                            });
                            deco_boxes.len() - 1
                        }
                    };
                let acc = &mut deco_boxes[idx];
                acc.text_order = acc.text_order.min(text_order);
                // A run whose innermost node is the box itself is the box's own text, so
                // its font is the one Firefox positions and sizes the decoration with. A box
                // around the line has no text of its own there; its container's stands in.
                // Spaces that are not decorated do as well when there is nothing else.
                if (entry.node_id == run_node_id
                    || (depth < around_line && run_node_id == container))
                    && (!blank || acc.own.is_none())
                {
                    acc.own = Some(geometry.clone());
                }
                if skipped {
                    continue;
                }
                // Browsers draw a blank (`Name: <u>&nbsp;&nbsp;</u>`) at the end of a line, so
                // no-break spaces count as long as the box has nothing else on the line.
                if blank && !acc.blank {
                    continue;
                }
                if !blank && acc.blank {
                    acc.blank = false;
                    (acc.min_x, acc.max_x) = (f64::INFINITY, f64::NEG_INFINITY);
                    acc.first = None;
                }
                acc.min_x = acc.min_x.min(deco_x0);
                acc.max_x = acc.max_x.max(deco_x1);
                // A box around the line decorates the root inline box, whatever is raised in it.
                if acc.first.is_none() {
                    let mut geometry = geometry.clone();
                    if acc.around_line && run_node_id != container {
                        geometry.resize(root_font_size);
                    }
                    acc.first = Some(geometry);
                }
            }

            // A text input's editor underlines the text an input method is composing.
            if style.underline.is_some() {
                let acc = composing.get_or_insert_with(|| LineDecoration {
                    node_id: run_node_id,
                    around_line: run_node_id == container,
                    starts: true,
                    ends: true,
                    text_order: Default::default(),
                    sticky_offset,
                    deco: ResolvedDecoration::composition_underline(fill_color),
                    blank: false,
                    min_x: f64::INFINITY,
                    max_x: f64::NEG_INFINITY,
                    own: None,
                    first: None,
                });
                acc.min_x = acc.min_x.min(run_x0);
                acc.max_x = acc.max_x.max(run_x1);
                acc.first.get_or_insert(geometry);
            }
        }

        // They are painted in tree order, which for bidirectional text is not the order of their
        // runs on the line. Those around the same run come outermost first already.
        deco_boxes.sort_by_key(|acc| acc.text_order);

        // Pass 2: text shadows, beneath all of the line's text and decorations.
        if line_has_shadows {
            draw_line_text_shadows(
                scene,
                doc,
                &line,
                run_records,
                deco_boxes,
                atomic_inlines,
                win_ascent_ratios,
                transform,
                options,
            );
        }

        // Pass 3: underlines, then overlines, beneath the glyphs of the whole line:
        // <https://drafts.csswg.org/css-text-decor-4/#painting-order>.
        for kind in [TextDecorationLine::UNDERLINE, TextDecorationLine::OVERLINE] {
            flush_line_decorations(
                scene,
                doc,
                transform,
                options,
                deco_boxes,
                kind,
                atomic_inlines,
                win_ascent_ratios,
                line.metrics().baseline,
                None,
            );
        }

        // Pass 4: the glyphs themselves.
        for (glyph_run, record) in glyph_runs(&line).zip(run_records.iter()) {
            draw_glyph_run(
                scene,
                &glyph_run,
                record.fill_color,
                transform * Affine::translate(record.sticky_offset),
                hint,
                record.glyphs.clone(),
            );
        }

        // Pass 5: line-throughs, on top of the glyphs.
        flush_line_decorations(
            scene,
            doc,
            transform,
            options,
            deco_boxes,
            TextDecorationLine::LINE_THROUGH,
            atomic_inlines,
            win_ascent_ratios,
            line.metrics().baseline,
            None,
        );
        if let Some(composing) = composing {
            flush_line_decorations(
                scene,
                doc,
                transform,
                options,
                std::slice::from_ref(&composing),
                TextDecorationLine::UNDERLINE,
                &[],
                win_ascent_ratios,
                line.metrics().baseline,
                None,
            );
        }
    }
}

/// The glyph runs of a line, in order (matching the order of the recorded `RunRecord`s).
pub(crate) fn glyph_runs<'a, 'b>(
    line: &'b Line<'a, TextBrush>,
) -> impl Iterator<Item = GlyphRun<'a, TextBrush>> + 'b {
    line.items().filter_map(|item| match item {
        PositionedLayoutItem::GlyphRun(glyph_run) => Some(glyph_run),
        PositionedLayoutItem::InlineBox(_) => None,
    })
}

/// Draw the visible glyphs of a run in a single colour.
pub(crate) fn draw_glyph_run(
    scene: &mut impl PaintScene,
    glyph_run: &GlyphRun<'_, TextBrush>,
    color: Color,
    transform: Affine,
    hint: bool,
    visible: std::ops::Range<usize>,
) {
    let run = glyph_run.run();
    let font_size = run.font_size();
    // Zero-size text is invisible, but hinting can give its glyphs ink. Fully
    // transparent text is skipped too: backends draw color (emoji) glyphs opaque.
    if visible.is_empty() || font_size <= 0.0 || color.components[3] <= 0.0 {
        return;
    }
    let glyph_xform = run
        .synthesis()
        .skew()
        .map(|angle| Affine::skew(-angle.to_radians().tan() as f64, 0.0));

    let embolden = if FONT_EMBOLDEN_ENABLED {
        font_embolden(font_size as f64, color, transform)
    } else {
        kurbo::Vec2::default()
    };

    let pixel_snap = if !hint {
        GlyphPixelSnap::None
    } else if FONT_EMBOLDEN_ENABLED {
        GlyphPixelSnap::Baseline
    } else {
        GlyphPixelSnap::Hinted
    };

    let glyphs = glyph_run
        .positioned_glyphs()
        .take(visible.end)
        .skip(visible.start)
        .map(|glyph| anyrender::Glyph {
            id: glyph.id as _,
            x: glyph.x,
            y: glyph.y,
        });

    let normalized_coords: &[i16] = bytemuck::cast_slice(run.normalized_coords());
    scene.draw_glyphs(
        run.font(),
        font_size,
        pixel_snap,
        normalized_coords,
        embolden,
        Fill::NonZero,
        &anyrender::Paint::from(color),
        1.0,
        transform,
        glyph_xform,
        glyphs,
        AntiAliasing::Enabled,
    );
}

/// The layout-space box covered by a glyph run: its advance horizontally and the font's
/// ascent/descent vertically.
pub(crate) fn glyph_run_rect(glyph_run: &GlyphRun<'_, TextBrush>) -> Rect {
    let metrics = glyph_run.run().font_metrics();
    let x0 = glyph_run.offset() as f64;
    let x1 = x0 + glyph_run.advance() as f64;
    let baseline = glyph_run.baseline() as f64;
    let y0 = baseline - metrics.ascent as f64;
    let y1 = baseline + metrics.descent as f64;
    Rect::new(x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1))
}

/// Draw selection highlight rectangles for the given byte range in a layout.
/// Uses Parley's Selection type for accurate geometry calculation.
pub(crate) fn draw_text_selection(
    scene: &mut impl PaintScene,
    layout: &Layout<TextBrush>,
    transform: Affine,
    selection_start: usize,
    selection_end: usize,
    doc: &BaseDocument,
    inline_root_id: NodeId,
) {
    let anchor = Cursor::from_byte_index(layout, selection_start, Affinity::Downstream);
    let focus = Cursor::from_byte_index(layout, selection_end, Affinity::Downstream);
    let selection = Selection::new(anchor, focus);

    let sticky = doc.get_node(inline_root_id).is_some_and(|root| {
        root.flags
            .contains(blitz_dom::node::NodeFlags::HAS_STICKY_INLINES)
    });
    selection.geometry_with(layout, |rect, line_idx| {
        let rect = Rect::new(rect.x0, rect.y0, rect.x1, rect.y1);
        let mut fill = |transform, rect: Rect| {
            scene.fill(
                Fill::NonZero,
                transform,
                SELECTION_COLOR,
                None,
                &rect,
                AntiAliasing::Enabled,
            )
        };
        if !sticky {
            fill(transform, rect);
            return;
        }
        let Some(line) = layout.get(line_idx) else {
            return;
        };
        for item in line.items() {
            let (id, x0, x1) = match item {
                PositionedLayoutItem::GlyphRun(run) => (
                    run.style().brush.id,
                    run.offset(),
                    run.offset() + run.advance(),
                ),
                PositionedLayoutItem::InlineBox(b) => (
                    inline_box_node(doc, inline_root_id, b.id),
                    b.x,
                    b.x + b.width,
                ),
            };
            let fragment = rect.intersect(Rect::new(x0 as f64, rect.y0, x1 as f64, rect.y1));
            if fragment.width() > 0.0 {
                let offset = inline_offset(doc, id, inline_root_id, layout.scale() as f64);
                fill(transform * Affine::translate(offset), fragment);
            }
        }
    });
}

/// The node that a box in the lines of `inline_root_id` belongs to.
fn inline_box_node(doc: &BaseDocument, inline_root_id: NodeId, box_id: u64) -> NodeId {
    doc.get_node(inline_root_id)
        .and_then(|root| root.element_data()?.inline_layout_data.as_deref())
        .map_or(NodeId::from_u64(box_id), |text| {
            text.inline_box_node(box_id)
        })
}

/// Moves the sides of a box to whole pixels, like those of the boxes that layout rounds. The text
/// in the box is not moved.
pub(crate) fn snap_to_pixels(rect: Rect, transform: Affine) -> Rect {
    let shift = transform.translation();
    (rect + shift).round() - shift
}

pub(crate) fn inline_offset(
    doc: &BaseDocument,
    id: NodeId,
    root: NodeId,
    scale: f64,
) -> kurbo::Vec2 {
    if id != root
        && let Some(node) = doc.get_node(id)
    {
        let offset = node.sticky_offset();
        return kurbo::Vec2::new(offset.x as f64, offset.y as f64) * scale;
    }
    kurbo::Vec2::ZERO
}

/// Approximates macOS font smoothing (stem dilation). CoreGraphics dilates each side by an amount
/// in device pixels that grows with the device ppem up to 0.3px (fitted to Safari's ink at 9-72px
/// and 1x-3x scale), and keeps dilating at large sizes, so there is no ppem cutoff. glifo applies
/// the embolden in user units, so the device amounts are divided by the transform's scale.
fn font_embolden(font_size: f64, color: Color, transform: Affine) -> kurbo::Vec2 {
    const MAX_DEVICE_EMBOLDEN: f64 = 0.3;
    let [a, b, c, d, _, _] = transform.as_coeffs();
    let (scale_x, scale_y) = (a.hypot(b), c.hypot(d));
    let device_ppem = font_size * (a * d - b * c).abs().sqrt();
    if scale_x == 0.0 || scale_y == 0.0 || !device_ppem.is_finite() {
        return kurbo::Vec2::default();
    }
    let fs = device_ppem * embolden_scale(color);
    kurbo::Vec2::new(
        (0.0121 * fs).min(MAX_DEVICE_EMBOLDEN) / scale_x,
        (0.015125 * fs).min(MAX_DEVICE_EMBOLDEN) / scale_y,
    )
}

/// Scales Pathfinder's stem-darkening factors by the text's relative luminance. CoreText
/// dilates light text more than dark text; the points are fitted to Safari's ink for text
/// colours from black to white on black and white backgrounds.
fn embolden_scale(color: Color) -> f64 {
    const POINTS: [(f64, f64); 4] = [(0.1, 0.5), (0.125, 0.72), (0.35, 0.72), (1.0, 1.3)];
    let lum = color.discard_alpha().relative_luminance() as f64;
    let mut prev = POINTS[0];
    if lum <= prev.0 {
        return prev.1;
    }
    for point in &POINTS[1..] {
        if lum <= point.0 {
            return prev.1 + (point.1 - prev.1) * (lum - prev.0) / (point.0 - prev.0);
        }
        prev = *point;
    }
    prev.1
}
