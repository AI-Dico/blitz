//! Where the non-atomic inline boxes of an inline formatting context are, line by line.

use std::collections::{HashMap, HashSet};

use blitz_traits::node_id::NodeId;
use parley::{BreakReason, PositionedLayoutItem};
use taffy::{CoreStyle as _, Rect, ResolveOrZero as _};

use crate::layout::resolve_calc_value;
use crate::node::{Node, TextLayout};

/// The used margin, border and padding of a non-atomic inline box, in CSS px.
#[derive(Clone, Copy)]
pub struct InlineBoxEdges {
    pub margin: Rect<f32>,
    pub border: Rect<f32>,
    pub padding: Rect<f32>,
    is_rtl: bool,
}

impl InlineBoxEdges {
    /// `container_width` is what percentages are of. They count as zero if it is not known.
    pub(crate) fn new(node: &Node, container_width: Option<f32>) -> Self {
        let style = node.inline_box_style();
        let resolve = resolve_calc_value;
        Self {
            margin: style.margin().resolve_or_zero(container_width, resolve),
            border: style.border().resolve_or_zero(container_width, resolve),
            padding: style.padding().resolve_or_zero(container_width, resolve),
            is_rtl: style.direction().is_rtl(),
        }
    }

    /// Whether the start or end edge is on the left (CSS 2.1 §8.6).
    fn is_left(&self, is_end: bool) -> bool {
        is_end == self.is_rtl
    }

    /// The room that the edge on one side takes on the line.
    pub(crate) fn width(&self, is_left: bool) -> f32 {
        if is_left {
            self.margin.left + self.border.left + self.padding.left
        } else {
            self.margin.right + self.border.right + self.padding.right
        }
    }
}

/// The part of a non-atomic inline box on one line.
#[derive(Clone)]
pub struct InlineFragment {
    pub node_id: NodeId,
    /// The index of the line.
    pub line: usize,
    /// Its border box in the coordinates of the text layout, so in device px.
    pub rect: Rect<f32>,
    pub edges: InlineBoxEdges,
    /// Whether the left and right border and padding are on this fragment. The box is only open
    /// where a line break splits it.
    pub has_left_side: bool,
    pub has_right_side: bool,
}

/// The fragments of the boxes that are `wanted`, in the inline formatting context that `root`
/// establishes with the lines of `text`. A box comes before the ones inside it.
pub(crate) fn inline_fragments(
    root: &Node,
    text: &TextLayout,
    container_width: f32,
    wanted: impl Fn(&Node) -> bool,
) -> Vec<InlineFragment> {
    let layout = &text.layout;
    let scale = layout.scale();
    let mut fragments: Vec<InlineFragment> = Vec::new();
    // The boxes around the current item, outermost first, with the index of their fragment
    let mut open: Vec<(NodeId, Option<usize>)> = Vec::new();
    let mut path: Vec<NodeId> = Vec::new();
    // The edges, with the index of their fragment, whether they are end edges and whether on the left
    let mut sides: Vec<(usize, bool, bool)> = Vec::new();
    // The baseline of the boxes with characters directly in them on the current line, and their ascent
    // and descent on any line. The characters can be those that mark an edge.
    let mut baselines: HashMap<NodeId, f32> = HashMap::new();
    let mut metrics: HashMap<NodeId, (f32, f32)> = HashMap::new();

    for (line_index, line) in layout.lines().enumerate() {
        open.clear();
        baselines.clear();
        let first_fragment = fragments.len();
        // The collapsible space that a line wraps after is removed (css-text-3 §4.1.2), but
        // Parley only hangs it.
        let last = line.text_range().end.wrapping_sub(1);
        let wrap_space = (matches!(
            line.break_reason(),
            BreakReason::Regular | BreakReason::Emergency
        ) && text.text.as_bytes().get(last) == Some(&b' ')
            && text.offset_map.is_collapsible_space(last, ' '))
        .then(|| parley::Cluster::from_byte_index(layout, last))
        .flatten()
        .map_or(0.0, |space| space.advance());

        let mut items = line.items().enumerate().peekable();
        while let Some((item_index, item)) = items.next() {
            let (node_id, mut x0, mut x1, edge) = match &item {
                PositionedLayoutItem::GlyphRun(run) => {
                    let brush = run.style().brush;
                    let owner = root.with(brush.id).inline_text_owner().id;
                    if brush.first_letter.is_none() {
                        baselines.entry(owner).or_insert_with(|| run.baseline());
                        metrics.entry(owner).or_insert_with(|| {
                            let metrics = run.span_metrics();
                            (metrics.ascent, metrics.descent)
                        });
                    }
                    // The character that marks an edge can be on the wrong side of it
                    if run.advance() == 0.0 {
                        continue;
                    }
                    let x = run.offset();
                    (owner, x, x + run.advance(), None)
                }
                PositionedLayoutItem::InlineBox(inline_box) => {
                    let edge = text.edge(inline_box.id);
                    let node = root.with(text.inline_box_node(inline_box.id));
                    let Some(owner) = edge.map_or(node.parent, |_| Some(node.id)) else {
                        continue;
                    };
                    let x = inline_box.x;
                    (owner, x, x + inline_box.width, edge)
                }
            };
            if layout.is_rtl() {
                if item_index == 0 {
                    x0 += wrap_space;
                }
            } else if items.peek().is_none() {
                x1 -= wrap_space;
            }

            path.clear();
            collect_path(root, node_id, &mut path);
            let common = path
                .iter()
                .rev()
                .zip(&open)
                .take_while(|(id, (open_id, _))| *id == open_id)
                .count();
            open.truncate(common);
            for &id in path.iter().rev().skip(common) {
                let node = root.with(id);
                let index = wanted(node).then(|| {
                    fragments.push(InlineFragment {
                        node_id: id,
                        line: line_index,
                        rect: Rect {
                            left: x0,
                            right: x1,
                            top: line.metrics().baseline,
                            bottom: line.metrics().baseline,
                        },
                        edges: InlineBoxEdges::new(node, Some(container_width)),
                        has_left_side: false,
                        has_right_side: false,
                    });
                    fragments.len() - 1
                });
                open.push((id, index));
            }
            for (_, index) in &open {
                if let Some(index) = index {
                    fragments[*index].rect.right = x1;
                }
            }

            let Some(&(_, Some(index))) = open.last() else {
                continue;
            };
            let fragment = &mut fragments[index];
            if let Some(edge) = edge {
                let margin = fragment.edges.margin;
                sides.push((index, edge.is_end, edge.is_left));
                if edge.is_left {
                    fragment.rect.left = x0 + margin.left * scale;
                } else {
                    fragment.rect.right = x1 - margin.right * scale;
                }
            }
        }
        for fragment in &mut fragments[first_fragment..] {
            if let Some(&baseline) = baselines.get(&fragment.node_id) {
                (fragment.rect.top, fragment.rect.bottom) = (baseline, baseline);
            }
        }
    }

    close_sides(&mut fragments);
    for (id, ends) in root.split_inlines() {
        for fragment in fragments.iter_mut().filter(|it| it.node_id == id) {
            for (is_end, is_here) in [(false, ends[0]), (true, ends[1])] {
                if fragment.edges.is_left(is_end) {
                    fragment.has_left_side &= is_here;
                } else {
                    fragment.has_right_side &= is_here;
                }
            }
        }
    }
    let left_out = text.edges.iter().filter(|edge| edge.is_left_out);
    move_sides_to_edges(&mut fragments, &sides, left_out.map(|edge| edge.node_id));
    for fragment in &mut fragments {
        let node = root.with(fragment.node_id);
        let (ascent, descent) = metrics
            .get(&fragment.node_id)
            .copied()
            .or_else(|| metrics_without_text(root, node, text))
            .unwrap_or_default();
        let InlineBoxEdges {
            border, padding, ..
        } = fragment.edges;
        fragment.rect.top -= ascent + (border.top + padding.top) * scale;
        fragment.rect.bottom += descent + (border.bottom + padding.bottom) * scale;
    }
    fragments
}

/// The fragments of the boxes with a border or padding.
pub(crate) fn padded_fragments(
    root: &Node,
    text: &TextLayout,
    container_width: f32,
) -> Vec<InlineFragment> {
    let is_padded = |node: &Node| {
        let style = node.inline_box_style();
        let (border, padding) = (style.border(), style.padding());
        [border.left, border.right, border.top, border.bottom]
            .iter()
            .chain([&padding.left, &padding.right, &padding.top, &padding.bottom])
            .any(|side| side.into_raw().is_plain_calc() || side.into_raw().value() != 0.0)
    };
    // Most text has none
    let mut spans = text.layout.styles().iter().map(|style| style.brush.id);
    let has_any = spans.any(|id| {
        let node = root.tree().get(id);
        node.is_some_and(|node| is_inline_box(node) && is_padded(node))
    });
    if !has_any {
        return Vec::new();
    }
    inline_fragments(root, text, container_width, is_padded)
}

/// Whether a node is a non-atomic inline box, split or not
fn is_inline_box(node: &Node) -> bool {
    node.is_non_atomic_inline() || node.is_split_inline()
}

/// The non-atomic inline boxes from `id` up to `root`, innermost first.
fn collect_path(root: &Node, id: NodeId, path: &mut Vec<NodeId>) {
    // The boxes in an anonymous block are descendants of its parent, which can be split itself
    let container = (root.is_anonymous().then_some(root.parent).flatten())
        .map(|id| root.with(id).unsplit_container().id);
    let mut current = Some(id);
    while let Some(id) = current {
        if id == root.id || Some(id) == container {
            return;
        }
        let node = root.with(id);
        if is_inline_box(node) {
            path.push(id);
        }
        current = node.parent;
    }
}

/// Gives each box its start side on its first fragment and its end side on its last one.
fn close_sides(fragments: &mut [InlineFragment]) {
    struct Ends {
        start: usize,
        end: usize,
    }
    let mut ends: HashMap<NodeId, Ends> = HashMap::new();
    for (index, fragment) in fragments.iter().enumerate() {
        ends.entry(fragment.node_id)
            .and_modify(|ends| {
                // With bidirectional text there can be several on a line. Take the outermost ones.
                let line = |i: usize| fragments[i].line;
                if !fragment.edges.is_rtl || line(index) != line(ends.end) {
                    ends.end = index;
                }
                if fragment.edges.is_rtl && line(index) == line(ends.start) {
                    ends.start = index;
                }
            })
            .or_insert(Ends {
                start: index,
                end: index,
            });
    }
    for Ends { start, end } in ends.into_values() {
        for (index, is_end) in [(start, false), (end, true)] {
            let fragment = &mut fragments[index];
            if fragment.edges.is_left(is_end) {
                fragment.has_left_side = true;
            } else {
                fragment.has_right_side = true;
            }
        }
    }
}

/// The direction of the content can put an edge on the other side than that of the box. The side that
/// is drawn has to be where the room for it is. The boxes `left_out` have an edge without any.
fn move_sides_to_edges(
    fragments: &mut [InlineFragment],
    sides: &[(usize, bool, bool)],
    left_out: impl Iterator<Item = NodeId>,
) {
    let is_moved = |&(index, is_end, is_left): &(usize, bool, bool)| {
        let fragment = &fragments[index];
        let has_side = if is_left {
            fragment.has_left_side
        } else {
            fragment.has_right_side
        };
        !has_side || fragment.edges.is_left(is_end) != is_left
    };
    let moved: HashSet<NodeId> = (sides.iter().filter(|side| is_moved(side)))
        .map(|side| fragments[side.0].node_id)
        .chain(left_out)
        .collect();
    if moved.is_empty() {
        return;
    }
    for fragment in fragments.iter_mut() {
        if moved.contains(&fragment.node_id) {
            (fragment.has_left_side, fragment.has_right_side) = (false, false);
        }
    }
    for &(index, _, is_left) in sides {
        let fragment = &mut fragments[index];
        if is_left {
            fragment.has_left_side = true;
        } else {
            fragment.has_right_side = true;
        }
    }
}

/// The ascent and descent of a box without any text directly in it. Parley only tells those of text, so
/// they are scaled from the root box, which most likely has the same font.
fn metrics_without_text(root: &Node, node: &Node, text: &TextLayout) -> Option<(f32, f32)> {
    let metrics = text.layout.root_span_metrics()?;
    let font_size = |node: &Node| {
        let style = node.primary_styles()?;
        Some(style.get_font().font_size.used_size().px())
    };
    let ratio = match (font_size(node), font_size(root)) {
        (Some(size), Some(root_size)) if root_size > 0.0 => size / root_size,
        _ => 1.0,
    };
    Some((
        (metrics.ascent * ratio).round(),
        (metrics.descent * ratio).round(),
    ))
}
