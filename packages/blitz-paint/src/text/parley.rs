use anyrender::{AntiAliasing, GlyphPixelSnap, PaintScene};
use blitz_dom::CopyStyleGetters;
use blitz_dom::node::{TextBrush, TextOverflowCut};
use blitz_dom::{BaseDocument, NodeId};
use kurbo::{Affine, Rect};
use parley::{Affinity, Cursor, GlyphRun, Layout, Line, PositionedLayoutItem, Selection};
use peniko::Fill;
use std::sync::Arc;

use crate::color::{Color, ToColorColor as _};
use crate::text_decorations::{
    DecorationRunGeometry, DecorationStackEntry, LineDecoration, ResolvedDecoration,
    ResolvedTextShadow, WinAscentCache, draw_line_text_shadows, flush_line_decorations,
    resolve_decoration_entry,
};
use crate::{FONT_EMBOLDEN_ENABLED, SELECTION_COLOR};

/// Draw the backgrounds of inline elements (e.g. `<span style="background: ...">`).
///
/// Each glyph run carries the node id of the innermost inline element it belongs to
/// (via its brush). We look up that node's `background-color` and, if non-transparent,
/// fill a rectangle covering the run's advance and its font's ascent/descent so that the
/// background sits behind the text.
///
/// The inline root's own background is painted separately (as a normal block box), so
/// runs belonging to the root are skipped to avoid drawing it twice.
pub(crate) fn draw_inline_backgrounds<'a>(
    scene: &mut impl PaintScene,
    lines: impl Iterator<Item = Line<'a, TextBrush>>,
    doc: &BaseDocument,
    transform: Affine,
    inline_root_id: NodeId,
    scale: f64,
) {
    let mut fill = |node_id, color, rect: Rect| {
        scene.fill(
            Fill::NonZero,
            transform * Affine::translate(inline_offset(doc, node_id, inline_root_id, scale)),
            color,
            None,
            &rect,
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
            // Layer the letter over its span, using the span's sticky offset for both.
            let span = (node_id != inline_root_id).then_some(node);
            let letter = brush.first_letter.and_then(|id| doc.get_node(id));
            for node in span.into_iter().chain(letter) {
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

                let metrics = glyph_run.run().font_metrics();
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
    deco_boxes: Vec<LineDecoration>,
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

/// Paints the text of `lines`. `text_overflow_cuts` is where `text-overflow` cuts the lines it
/// truncates, as `(line index, cut)` in line order: content past a cut is not painted.
#[allow(clippy::too_many_arguments)]
pub(crate) fn stroke_text<'a>(
    scene: &mut impl PaintScene,
    lines: impl Iterator<Item = Line<'a, TextBrush>>,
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
    lines: impl Iterator<Item = Line<'a, TextBrush>>,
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
    } = options;
    let DrawTextContext {
        stack,
        path_scratch,
        deco_boxes,
        run_records,
        win_ascent_ratios,
    } = context;
    stack.clear();
    path_scratch.clear();
    deco_boxes.clear();
    run_records.clear();

    // Persistent stack mirroring the ancestor path (inline root -> current run's
    // node) as we walk the runs. The `text-decoration-*` properties are *not*
    // inherited; instead a decoration set on an ancestor is propagated to the
    // descendant text it wraps. Rather than re-resolving styles for the whole
    // ancestor chain on every run, we cache each node's resolved values here and,
    // for each run, only resolve styles for the nodes newly descended into (popping
    // as we ascend). `path_scratch` is a reusable buffer for the run's node path.
    let mut remaining_cuts = text_overflow_cuts.iter().peekable();
    for (line_index, line) in lines.enumerate() {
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
        let mut decoration_start = 0;
        run_records.clear();
        let mut line_has_shadows = false;
        // The underline of the text an input method is composing on this line, spanning its runs.
        let mut composing: Option<LineDecoration> = None;

        // Pass 1: resolve styles for every glyph run on the line (recording the values
        // needed to paint it) and accumulate decorations. Painting is deferred so text
        // shadows can be drawn beneath *all* of the line's text and decorations.
        for item in line.items() {
            let PositionedLayoutItem::GlyphRun(glyph_run) = item else {
                continue;
            };
            let run = glyph_run.run();
            let font = run.font();
            let font_size = run.font_size();
            let metrics = run.font_metrics();
            let style = glyph_run.style();

            let css_font_size = font_size as f64 / scale;

            // Reconcile the stack with this run's ancestor path. Build the path
            // (inline root -> run node), keep the shared prefix already on the stack,
            // pop the rest, and resolve styles only for the newly-descended nodes.
            path_scratch.clear();
            path_scratch.extend(style.brush.first_letter);
            let run_node_id = doc
                .get_node(style.brush.id)
                .map_or(style.brush.id, |node| node.inline_text_owner().id);
            let mut walk_id = Some(run_node_id);
            while let Some(node_id) = walk_id {
                path_scratch.push(node_id);
                if node_id == inline_root_id {
                    break;
                }
                let Some(node) = doc.get_node(node_id) else {
                    break;
                };
                // §3.11 also applies when CSS makes a table an inline box.
                if QUIRKS
                    && node.element_data().is_some_and(|el| {
                        el.name.ns == blitz_dom::ns!(html)
                            && el.name.local == blitz_dom::local_name!("table")
                    })
                {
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
            let glyphs = visible.clone();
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

            for entry in stack.iter() {
                if entry.decoration.is_none() {
                    continue;
                }
                let idx =
                    match deco_boxes.iter().skip(decoration_start).position(|d| {
                        d.node_id == entry.node_id && d.sticky_offset == sticky_offset
                    }) {
                        Some(idx) => decoration_start + idx,
                        None => {
                            deco_boxes.push(LineDecoration {
                                node_id: entry.node_id,
                                sticky_offset,
                                deco: entry.decoration.clone().unwrap(),
                                min_x: f64::INFINITY,
                                max_x: f64::NEG_INFINITY,
                                own: None,
                                first: None,
                            });
                            deco_boxes.len() - 1
                        }
                    };
                let acc = &mut deco_boxes[idx];
                acc.min_x = acc.min_x.min(run_x0);
                acc.max_x = acc.max_x.max(run_x1);
                if acc.first.is_none() {
                    acc.first = Some(geometry.clone());
                }
                // A run whose innermost node is the box itself is the box's own text, so
                // its font is the one Firefox positions and sizes the decoration with.
                if entry.node_id == run_node_id {
                    acc.own = Some(geometry.clone());
                }
            }

            // A text input's editor underlines the text an input method is composing.
            if style.underline.is_some() {
                let acc = composing.get_or_insert_with(|| LineDecoration {
                    node_id: run_node_id,
                    sticky_offset,
                    deco: ResolvedDecoration::composition_underline(fill_color),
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

        // Pass 2: text shadows, beneath all of the line's text and decorations.
        if line_has_shadows {
            draw_line_text_shadows(
                scene,
                &line,
                run_records,
                deco_boxes,
                win_ascent_ratios,
                transform,
                options,
                inline_root_id,
            );
        }

        // Pass 3: the glyphs themselves.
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

        // Pass 4: decorations, on top of the glyphs.
        flush_line_decorations(
            scene,
            transform,
            options,
            deco_boxes,
            win_ascent_ratios,
            inline_root_id,
            line.metrics().baseline,
            None,
        );
        if let Some(composing) = composing {
            flush_line_decorations(
                scene,
                transform,
                options,
                std::slice::from_ref(&composing),
                win_ascent_ratios,
                inline_root_id,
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
                PositionedLayoutItem::InlineBox(b) => (NodeId::from_u64(b.id), b.x, b.x + b.width),
            };
            let fragment = rect.intersect(Rect::new(x0 as f64, rect.y0, x1 as f64, rect.y1));
            if fragment.width() > 0.0 {
                let offset = inline_offset(doc, id, inline_root_id, layout.scale() as f64);
                fill(transform * Affine::translate(offset), fragment);
            }
        }
    });
}

fn inline_offset(doc: &BaseDocument, id: NodeId, root: NodeId, scale: f64) -> kurbo::Vec2 {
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
