//! Non-atomic inline boxes as the containing block of absolutely positioned boxes
//! (<https://www.w3.org/TR/CSS2/visudet.html#containing-block-details>). They have no layout
//! node, so their inline root lays these boxes out and is the parent of their layout.

use blitz_traits::node_id::NodeId;
use std::collections::HashMap;
use style::values::specified::box_::{DisplayInside, DisplayOutside};
use stylo_taffy::{CopyStyleGetters as _, StyleFlags};
use taffy::{
    ContainingBlockClaims, CoreStyle as _, LayoutInput, LayoutOutput, LayoutPartialTree as _,
    OofPositioningArea, Point, Position, Rect, ResolveOrZero as _, Size,
    compute_oof_layout_for_area,
};

use crate::layout::{LayoutPassState, resolve_calc_value};
use crate::{BaseDocument, Node};

/// The parts of an inline box on the first and on the last of its lines, as `(line, box)`
type EndFragments = [(usize, Rect<f32>); 2];

fn claims_of(node: &Node) -> Option<ContainingBlockClaims> {
    let style = node.primary_styles()?;
    let display = style.clone_display();
    (display.outside() == DisplayOutside::Inline && display.inside() == DisplayInside::Flow)
        .then(|| stylo_taffy::convert::inline_containing_block_claims(&style))
}

impl BaseDocument {
    /// The inline boxes around `id` that belong to the inline root `root`, from the inside out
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

    /// The inline box in `root` that is the containing block of `id`, a box with this `position`
    fn inline_containing_block(
        &self,
        root: &Node,
        id: NodeId,
        position: Position,
    ) -> Option<NodeId> {
        self.inline_ancestors(root, id)
            .find(|node| claims_of(node).is_some_and(|claims| claims.for_position(position)))
            .map(|node| node.id)
    }

    /// The areas that the inline boxes `spans` in `root` are as containing blocks. `origin` is the
    /// position of the first line in `root`.
    fn inline_containing_block_areas(
        &self,
        root: &Node,
        origin: Point<f32>,
        spans: impl Iterator<Item = NodeId>,
    ) -> HashMap<NodeId, OofPositioningArea> {
        let mut found: HashMap<NodeId, Option<EndFragments>> =
            spans.map(|span| (span, None)).collect();
        let Some(inline) = root
            .element_data()
            .and_then(|el| el.inline_layout_data.as_deref())
            .filter(|_| !found.is_empty())
        else {
            return HashMap::new();
        };
        let mut add = |id: NodeId, line: usize, rect: Rect<f32>| {
            let own = self.nodes.get(id).into_iter();
            for node in own.chain(self.inline_ancestors(root, id)) {
                let Some(ends) = found.get_mut(&node.id) else {
                    continue;
                };
                let ends = ends.get_or_insert([(line, rect); 2]);
                for (end_line, end) in ends.iter_mut() {
                    if *end_line == line {
                        *end = end.union(rect);
                    }
                }
                if ends[1].0 != line {
                    ends[1] = (line, rect);
                }
            }
        };
        // The same boxes as those of `Node::inline_fragment_boxes`, in one pass for all spans
        for (index, line) in inline.layout.lines().enumerate() {
            let metrics = line.metrics();
            for item in line.items() {
                match item {
                    parley::PositionedLayoutItem::GlyphRun(run) => {
                        let rect = Rect {
                            left: run.offset(),
                            right: run.offset() + run.advance(),
                            top: metrics.block_min_coord,
                            bottom: metrics.block_max_coord,
                        };
                        add(run.style().brush.id, index, rect);
                    }
                    parley::PositionedLayoutItem::InlineBox(ibox) => {
                        let rect = Rect {
                            left: ibox.x,
                            right: ibox.x + ibox.width,
                            top: ibox.y,
                            bottom: ibox.y + ibox.height,
                        };
                        add(NodeId::from_u64(ibox.id), index, rect);
                    }
                }
            }
        }
        // An inline box without content is where the first box in it would be
        if found.values().any(Option::is_none) {
            for ibox in &inline.boxes {
                for node in self.inline_ancestors(root, ibox.node_id) {
                    if let Some(ends @ None) = found.get_mut(&node.id)
                        && let Some((line, x)) = inline.layout.primary_caret(ibox.text_index)
                    {
                        let rect = Rect {
                            left: x,
                            right: x,
                            top: line.metrics().block_min_coord,
                            bottom: line.metrics().block_max_coord,
                        };
                        *ends = Some([(0, rect); 2]);
                    }
                }
            }
        }

        let scale = inline.layout.scale();
        let area = |(span, ends): (NodeId, Option<EndFragments>)| {
            let [(_, first), (_, last)] = ends?;
            let is_rtl = self.nodes[span].layout_style().direction().is_rtl();
            // The end is before the start if the last line ends there
            let (left, right) = if is_rtl {
                (last.left.min(first.right), first.right)
            } else {
                (first.left, last.right.max(first.left))
            };
            let area = OofPositioningArea {
                size: Size {
                    width: (right - left) / scale,
                    height: (last.bottom - first.top).max(0.0) / scale,
                },
                offset: Point {
                    x: origin.x + left / scale,
                    y: origin.y + first.top / scale,
                },
            };
            Some((span, area))
        };
        found.into_iter().filter_map(area).collect()
    }

    /// The area that the insets of `node` refer to, relative to the box that is the parent of its
    /// layout, if its containing block is an inline box.
    pub(crate) fn inline_containing_block_area(&self, node: &Node) -> Option<OofPositioningArea> {
        let root = self.nodes.get(node.oof_containing_block.get()?)?;
        let inline = root.element_data()?.inline_layout_data.as_deref()?;
        if !root.flags.is_inline_root() {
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
        let origin = Point {
            x: layout.border.left + layout.padding.left,
            y: layout.border.top + layout.padding.top + inline.block_offset,
        };
        self.inline_containing_block_areas(root, origin, std::iter::once(span))
            .remove(&span)
    }
}

impl LayoutPassState<'_> {
    /// Lay out the boxes whose containing block is an inline box in the inline root `node_id`, and
    /// take them out of `output`. Returns them: they belong to the hoisted children of the root.
    pub(crate) fn compute_inline_oof_layout(
        &mut self,
        node_id: taffy::NodeId,
        inputs: &LayoutInput,
        output: &mut LayoutOutput,
    ) -> Vec<taffy::NodeId> {
        let root_id = crate::dom_node_id(node_id);
        let root = &self.nodes[root_id];
        let inline = root
            .element_data()
            .and_then(|el| el.inline_layout_data.as_deref());
        let (Some(inline), Some(padding_box)) = (inline, output.oof_positioning_area) else {
            return Vec::new();
        };
        let span_flags = StyleFlags::SPAN_ABSOLUTE_CB | StyleFlags::SPAN_FIXED_CB;
        if output.oof_candidates.is_empty()
            || !root.flags.is_inline_root()
            || !inline.span_cb_flags.intersects(span_flags)
        {
            return Vec::new();
        }

        let style = self.get_core_container_style(node_id);
        let padding = style
            .padding()
            .resolve_or_zero(inputs.parent_size.width, resolve_calc_value);
        drop(style);
        let origin = Point {
            x: padding_box.offset.x + padding.left,
            y: padding_box.offset.y + padding.top + inline.block_offset,
        };

        let candidates = output.oof_candidates.take();
        let mut work: Vec<_> = candidates
            .iter()
            .map(|candidate| {
                let id = crate::dom_node_id(candidate.node);
                let span = self.inline_containing_block(root, id, candidate.position);
                (*candidate, span)
            })
            .collect();
        let spans = work.iter().filter_map(|(_, span)| *span);
        let mut areas = self.inline_containing_block_areas(root, origin, spans);

        let mut hoisted = Vec::new();
        let mut hoisted_overflow: Option<Rect<f32>> = None;
        let mut index = 0;
        while let Some(&(candidate, span)) = work.get(index) {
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
            let result =
                compute_oof_layout_for_area(self, node_id, &[candidate], area, direction, claims);
            hoisted.extend(result.hoisted);

            let offset = Point {
                x: area.offset.x - padding_box.offset.x,
                y: area.offset.y - padding_box.offset.y,
            };
            let rect = result.scrollable_overflow_rect;
            let rect = Rect {
                left: rect.left + offset.x,
                right: rect.right + offset.x,
                top: rect.top + offset.y,
                bottom: rect.bottom + offset.y,
            };
            hoisted_overflow = Some(hoisted_overflow.map_or(rect, |all| all.union(rect)));

            // A box of an outer inline box can come up from within the box
            for candidate in result.unclaimed.iter() {
                let root = &self.nodes[root_id];
                let id = crate::dom_node_id(candidate.node);
                let span = self.inline_containing_block(root, id, candidate.position);
                if let Some(span) = span.filter(|span| !areas.contains_key(span)) {
                    let spans = std::iter::once(span);
                    areas.extend(self.inline_containing_block_areas(root, origin, spans));
                }
                work.push((*candidate, span));
            }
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
