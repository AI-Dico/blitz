//! Non-atomic inline boxes as the containing block of absolutely positioned boxes
//! (<https://www.w3.org/TR/CSS2/visudet.html#containing-block-details>). They have no layout
//! node, so their inline root lays these boxes out and is the parent of their layout.

use blitz_traits::node_id::NodeId;
use std::collections::{HashMap, HashSet};
use style::values::specified::box_::{DisplayInside, DisplayOutside};
use stylo_taffy::{CopyStyleGetters as _, StyleFlags};
use taffy::{
    ContainingBlockClaims, CoreStyle as _, LayoutInput, LayoutOutput, LayoutPartialTree as _,
    OofPositioningArea, Point, Position, Rect, ResolveOrZero as _, Size,
    compute_oof_layout_for_area,
};

use super::fragments::{InlineFragment, inline_fragments};
use crate::layout::construct::in_flow;
use crate::layout::{LayoutPassState, resolve_calc_value};
use crate::{BaseDocument, Node};

/// The padding boxes of the parts of an inline box on the first and on the last of its lines
type EndFragments = [Rect<f32>; 2];

fn claims_of(node: &Node) -> Option<ContainingBlockClaims> {
    let style = node.primary_styles()?;
    let display = style.clone_display();
    (display.outside() == DisplayOutside::Inline && display.inside() == DisplayInside::Flow)
        .then(|| stylo_taffy::convert::inline_containing_block_claims(&style))
}

/// Collects the ends of the boxes that `fragments` belong to. These are in line order, and with
/// bidirectional text a box can have several on a line.
fn end_fragments(fragments: Vec<InlineFragment>, scale: f32) -> HashMap<NodeId, EndFragments> {
    let mut ends: HashMap<NodeId, ([usize; 2], EndFragments)> = HashMap::new();
    for fragment in fragments {
        let InlineFragment { rect, line, .. } = fragment;
        let border = fragment.edges.border;
        let side = |is_here: bool, border: f32| if is_here { border * scale } else { 0.0 };
        let rect = Rect {
            left: rect.left + side(fragment.has_left_side, border.left),
            right: rect.right - side(fragment.has_right_side, border.right),
            top: rect.top + border.top * scale,
            bottom: rect.bottom - border.bottom * scale,
        };
        let (lines, rects) = ends
            .entry(fragment.node_id)
            .or_insert(([line; 2], [rect; 2]));
        for (end_line, end) in lines.iter().zip(rects.iter_mut()) {
            if *end_line == line {
                *end = end.union(rect);
            }
        }
        if lines[1] != line {
            (lines[1], rects[1]) = (line, rect);
        }
    }
    ends.into_iter()
        .map(|(id, (_, rects))| (id, rects))
        .collect()
}

/// The area from the start edge of the first part of `span` to the end edge of the last one
fn area_between(span: &Node, [first, last]: EndFragments) -> OofPositioningArea {
    // The end is before the start if the last line ends there
    let (left, right) = if span.layout_style().direction().is_rtl() {
        (last.left.min(first.right), first.right)
    } else {
        (first.left, last.right.max(first.left))
    };
    OofPositioningArea {
        size: Size {
            width: right - left,
            height: (last.bottom - first.top).max(0.0),
        },
        offset: Point {
            x: left,
            y: first.top,
        },
    }
}

/// `rect` in the coordinates of a text layout, relative to the box with its lines instead
fn from_text(rect: Rect<f32>, origin: Point<f32>, scale: f32) -> Rect<f32> {
    Rect {
        left: origin.x + rect.left / scale,
        right: origin.x + rect.right / scale,
        top: origin.y + rect.top / scale,
        bottom: origin.y + rect.bottom / scale,
    }
}

impl BaseDocument {
    /// The inline boxes around `id` that belong to the inline root `root`, from the inside out.
    /// Inline boxes that are split have a box of their own, which is not in `root` but around it.
    fn inline_ancestors<'a>(
        &'a self,
        root: &'a Node,
        id: NodeId,
    ) -> impl Iterator<Item = &'a Node> + 'a {
        // The inline boxes of an anonymous root are descendants of its parent
        let end = if root.is_anonymous() {
            root.parent
        } else {
            Some(root.id)
        };
        let parent = move |node: &Node| node.parent.filter(|id| Some(*id) != end);
        let first = self.nodes.get(id).and_then(parent);
        std::iter::successors(first.map(|id| &self.nodes[id]), move |node| {
            parent(node).map(|id| &self.nodes[id])
        })
    }

    /// The inline box that is the containing block of `id`, a box with this `position`: one in the
    /// lines of `root`, or `root` itself if it is split.
    fn inline_containing_block(
        &self,
        root: &Node,
        id: NodeId,
        position: Position,
    ) -> Option<NodeId> {
        let claims = |node: &&Node| claims_of(node).is_some_and(|it| it.for_position(position));
        if root.is_split_inline() {
            return Some(root).filter(claims).map(|root| root.id);
        }
        self.inline_ancestors(root, id)
            .find(claims)
            .map(|node| node.id)
    }

    /// The areas that the inline boxes `spans` in `root` are as containing blocks. `origin` is the
    /// position of the first line in `root`, and `width` that of its content box.
    fn inline_containing_block_areas(
        &self,
        root: &Node,
        origin: Point<f32>,
        width: f32,
        spans: impl Iterator<Item = NodeId>,
    ) -> HashMap<NodeId, OofPositioningArea> {
        let spans: HashSet<NodeId> = spans.collect();
        if spans.is_empty() {
            return HashMap::new();
        }
        if root.is_split_inline() {
            let area = area_between(root, self.split_inline_ends(root, width));
            return HashMap::from([(root.id, area)]);
        }
        let Some(inline) = root
            .element_data()
            .and_then(|el| el.inline_layout_data.as_deref())
        else {
            return HashMap::new();
        };
        let layout = &inline.layout;
        let is_wanted = |node: &Node| spans.contains(&node.id);
        let fragments = inline_fragments(root, inline, width, is_wanted);
        let mut found = end_fragments(fragments, layout.scale());
        // An inline box without content or edges is where the first box in it would be
        if found.len() < spans.len() {
            for ibox in &inline.boxes {
                for node in self.inline_ancestors(root, ibox.node_id) {
                    if !spans.contains(&node.id) || found.contains_key(&node.id) {
                        continue;
                    }
                    let Some((line, x)) = layout.primary_caret(ibox.text_index) else {
                        continue;
                    };
                    let metrics = layout.root_span_metrics();
                    let (ascent, descent) = metrics.map_or((0.0, 0.0), |m| (m.ascent, m.descent));
                    let baseline = line.metrics().baseline;
                    let rect = Rect {
                        left: x,
                        right: x,
                        top: baseline - ascent,
                        bottom: baseline + descent,
                    };
                    found.insert(node.id, [rect; 2]);
                }
            }
        }
        let area = |(span, ends): (NodeId, EndFragments)| {
            let ends = ends.map(|rect| from_text(rect, origin, layout.scale()));
            (span, area_between(&self.nodes[span], ends))
        };
        found.into_iter().map(area).collect()
    }

    /// The ends of an inline box that is split by blocks, relative to its own box: the start of its
    /// first anonymous block and the end of its last one that it has a part in. The blocks do not
    /// count. `width` is that of the box, which is not stored yet during its layout.
    fn split_inline_ends(&self, span: &Node, width: f32) -> EndFragments {
        let [first, last] =
            [false, true].map(|is_last| self.split_inline_end(span, span, Point::ZERO, is_last));
        let is_rtl = span.layout_style().direction().is_rtl();
        let first = first.unwrap_or_else(|top| {
            // Nothing of it is before the first block
            let x = if is_rtl { width } else { 0.0 };
            Rect {
                left: x,
                right: x,
                top,
                bottom: top,
            }
        });
        [first, last.unwrap_or(first)]
    }

    /// The part of `span` at its start or end. `container` is `span` or an inline box in it that is
    /// split as well, at `offset`. Without a part, this is where the box at that end is.
    fn split_inline_end(
        &self,
        span: &Node,
        container: &Node,
        offset: Point<f32>,
        is_last: bool,
    ) -> Result<Rect<f32>, f32> {
        let children = container.layout_children.borrow();
        let mut boxes = children.iter().flatten().filter_map(|id| {
            let child = self.nodes.get(*id)?;
            let has_box = child
                .display_style()
                .is_none_or(|display| !display.is_none());
            (has_box && in_flow(child)).then_some(child)
        });
        let part = |child: &Node| {
            let location = child.unrounded_layout().location;
            let offset = Point {
                x: offset.x + location.x,
                y: offset.y + location.y,
            };
            if child.is_split_inline() {
                return self.split_inline_end(span, child, offset, is_last);
            }
            let inline = child
                .element_data()
                .and_then(|el| el.inline_layout_data.as_deref())
                .filter(|_| child.is_anonymous())
                .ok_or(offset.y)?;
            let scale = inline.layout.scale();
            let fragments = child.inline_fragments(|node| node.id == span.id);
            let ends = end_fragments(fragments, scale)
                .remove(&span.id)
                .ok_or(offset.y)?;
            let origin = Point {
                x: offset.x,
                y: offset.y + inline.block_offset,
            };
            Ok(from_text(ends[usize::from(is_last)], origin, scale))
        };
        if is_last {
            boxes
                .rev()
                .find_map(|child| part(child).ok())
                .ok_or(offset.y)
        } else {
            boxes.next().map_or(Err(offset.y), part)
        }
    }

    /// The area that the insets of `node` refer to, relative to the box that is the parent of its
    /// layout, if its containing block is an inline box.
    pub(crate) fn inline_containing_block_area(&self, node: &Node) -> Option<OofPositioningArea> {
        let root = self.nodes.get(node.oof_containing_block.get()?)?;
        if !root.flags.is_inline_root() && !root.is_split_inline() {
            return None;
        }
        // The lines are in the coordinates of the writing mode
        #[cfg(feature = "writing-mode")]
        if root.writing_mode().is_vertical() {
            return None;
        }
        let position = stylo_taffy::convert::position(node.primary_styles()?.clone_position());
        let span = self.inline_containing_block(root, node.id, position)?;
        let layout = root.unrounded_layout();
        let inline = root.element_data()?.inline_layout_data.as_deref();
        let origin = Point {
            x: layout.border.left + layout.padding.left,
            y: layout.border.top
                + layout.padding.top
                + inline.map_or(0.0, |inline| inline.block_offset),
        };
        let edges = (layout.border + layout.padding).horizontal_axis_sum();
        let width = layout.size.width - edges - layout.scrollbar_size.width;
        self.inline_containing_block_areas(root, origin, width, std::iter::once(span))
            .remove(&span)
    }
}

impl LayoutPassState<'_> {
    /// Lay out the boxes whose containing block is an inline box in the inline root `node_id`, or
    /// `node_id` itself if that is a split inline box. Takes them out of `output` and returns them:
    /// they belong to the hoisted children of `node_id`.
    pub(crate) fn compute_inline_oof_layout(
        &mut self,
        node_id: taffy::NodeId,
        inputs: &LayoutInput,
        output: &mut LayoutOutput,
    ) -> Vec<taffy::NodeId> {
        let root_id = crate::dom_node_id(node_id);
        let root = &self.nodes[root_id];
        let Some(padding_box) = output
            .oof_positioning_area
            .filter(|_| !output.oof_candidates.is_empty())
        else {
            return Vec::new();
        };
        let mut block_offset = 0.0;
        if !root.is_split_inline() {
            let span_flags = StyleFlags::SPAN_ABSOLUTE_CB | StyleFlags::SPAN_FIXED_CB;
            let Some(inline) = root
                .element_data()
                .and_then(|el| el.inline_layout_data.as_deref())
                .filter(|_| root.flags.is_inline_root())
                .filter(|inline| inline.span_cb_flags.intersects(span_flags))
            else {
                return Vec::new();
            };
            block_offset = inline.block_offset;
        }

        let style = self.get_core_container_style(node_id);
        let padding = style
            .padding()
            .resolve_or_zero(inputs.parent_size.width, resolve_calc_value);
        drop(style);
        let origin = Point {
            x: padding_box.offset.x + padding.left,
            y: padding_box.offset.y + padding.top + block_offset,
        };
        let width = padding_box.size.width - padding.horizontal_axis_sum();

        let candidates = output.oof_candidates.take();
        // With the inline box that contains the fixed boxes in the candidate. They only come up when
        // it is laid out, but each search for areas goes through all lines, so there is only one.
        let mut work: Vec<_> = candidates
            .iter()
            .map(|candidate| {
                let id = crate::dom_node_id(candidate.node);
                let fixed = self.inline_containing_block(root, id, Position::Fixed);
                let span = match candidate.position {
                    Position::Fixed => fixed,
                    position => self.inline_containing_block(root, id, position),
                };
                (*candidate, span, fixed)
            })
            .collect();
        let spans = work.iter().flat_map(|&(_, span, fixed)| [span, fixed]);
        let areas = self.inline_containing_block_areas(root, origin, width, spans.flatten());

        let mut hoisted = Vec::new();
        let mut hoisted_overflow: Option<Rect<f32>> = None;
        let mut index = 0;
        while let Some(&(candidate, span, fixed)) = work.get(index) {
            index += 1;
            let span = span.and_then(|span| {
                let node = &self.nodes[span];
                let direction = self.child_layout_style(node).direction();
                Some((*areas.get(&span)?, direction, claims_of(node)?))
            });
            let Some((area, direction, claims)) = span else {
                output.oof_candidates.push(candidate);
                continue;
            };
            let result = compute_oof_layout_for_area(
                self,
                node_id,
                &[candidate],
                area,
                direction,
                claims,
                padding_box,
            );
            hoisted.extend(result.hoisted);
            let rect = result.scrollable_overflow_rect;
            hoisted_overflow = Some(hoisted_overflow.map_or(rect, |all| all.union(rect)));
            // An absolutely positioned box is the containing block of all others in it
            let unclaimed = result.unclaimed.iter();
            work.extend(unclaimed.map(|candidate| (*candidate, fixed, fixed)));
        }

        if let Some(hoisted_overflow) = hoisted_overflow {
            let old = output.scrollable_overflow_rect;
            let rect = old.rect().union(hoisted_overflow);
            output.scrollable_overflow_rect =
                taffy::ScrollableOverflow::new(rect, old.is_reversed());
        }
        hoisted
    }
}
