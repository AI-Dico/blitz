//! The rendered legend of a `<fieldset>`:
//! <https://html.spec.whatwg.org/multipage/rendering.html#the-fieldset-and-legend-elements>
//!
//! The specification puts everything but the legend in an anonymous box. There is no such box here.
//! The layout algorithm of the fieldset runs without the legend, and as if its border at the
//! block-start side were as thick as the space that the legend takes. The legend is the first
//! layout child. It is laid out by block layout, as if it were the only child.

use blitz_traits::node_id::NodeId;
use markup5ever::local_name;
use stylo_taffy::{CopyStyleGetters, LegendSpace};
use taffy::{
    BoxSizing, CoreStyle as _, Dimension, Layout, LayoutContainingBlock as _, LayoutInput,
    LayoutOutput, LayoutPartialTree as _, Line, MaybeResolve as _, OofPositioningArea, Point, Rect,
    RequestedAxis, RequestedBaselines, ResolveOrZero as _, RunMode, ScrollableOverflow, Size,
    compute_block_layout, compute_block_layout_with_children, compute_oof_layout_for_area,
};

use super::construct::in_flow;
use super::damage::ALL_DAMAGE;
use super::{LayoutPassState, resolve_calc_value};
use crate::node::SpecialElementData;
use crate::{BaseDocument, Node, dom_node_id, taffy_node_id};

/// What a fieldset knows about its rendered legend
#[derive(Clone, Copy, Debug)]
pub struct RenderedLegend {
    node: NodeId,
    /// The shift by `position: relative`, which the gap in the border does not follow. It is in the
    /// axes of the fieldset's writing mode.
    relative_offset: Point<f32>,
}

/// Where a fieldset with a rendered legend is painted, in CSS pixels and physical directions
#[derive(Clone, Copy, Debug)]
pub struct LegendGeometry {
    /// The distances from the border box of the fieldset to the box that is painted
    pub border_inset: Rect<f32>,
    /// The part without a border, as edges relative to the border box
    pub gap: Rect<f32>,
    /// The space between the border and the content
    pub content_inset: Rect<f32>,
}

/// The fieldset that is being laid out
pub(super) struct FieldsetPass {
    fieldset: NodeId,
    space: LegendSpace,
}

impl Node {
    pub(crate) fn is_fieldset(&self) -> bool {
        self.data.is_element_with_tag_name(&local_name!("fieldset"))
    }

    /// The rendered legend of this fieldset, as of the last box construction
    pub fn rendered_legend(&self) -> Option<NodeId> {
        match self.element_data()?.special_data {
            SpecialElementData::Fieldset(legend) => Some(legend.node),
            _ => None,
        }
    }

    /// Whether this is the rendered legend of a fieldset. Looks at the DOM as well, as a legend can
    /// have been moved since.
    pub(crate) fn is_rendered_legend(&self) -> bool {
        if !self.data.is_element_with_tag_name(&local_name!("legend")) {
            return false;
        }
        let mut parent = self.parent;
        while let Some(node) = parent.and_then(|id| self.tree().get(id)) {
            if let Some(legend) = node.rendered_legend() {
                return legend == self.id;
            }
            let style = node.primary_styles();
            if !style.is_some_and(|style| style.clone_display().is_contents()) {
                return false;
            }
            parent = node.parent;
        }
        false
    }

    /// Whether the box of `id`, a descendant of this fieldset, belongs to its rendered legend
    pub fn rendered_legend_contains(&self, mut id: NodeId) -> bool {
        let Some(legend) = self.rendered_legend() else {
            return false;
        };
        while id != legend {
            match self
                .tree()
                .get(id)
                .and_then(|node| node.layout_parent.get())
            {
                Some(parent) if parent != self.id => id = parent,
                _ => return false,
            }
        }
        true
    }

    /// The scroll offset of the fieldset for boxes that are placed by it but belong to its legend,
    /// as only the content scrolls.
    pub(crate) fn fixed_legend_offset(&self) -> crate::Point<f64> {
        let hoisted = self.oof_containing_block.get();
        if hoisted.is_none() && !self.data.is_element_with_tag_name(&local_name!("legend")) {
            return crate::Point::ZERO;
        }
        match self.containing_block().and_then(|id| self.tree().get(id)) {
            Some(fieldset) if fieldset.rendered_legend_contains(self.id) => {
                *fieldset.scroll_offset()
            }
            _ => crate::Point::ZERO,
        }
    }

    /// The distances from the border box to what `overflow` clips and scrolls: the borders and, for a
    /// fieldset, the space of its rendered legend.
    pub(crate) fn scrollport_inset(&self) -> Rect<f32> {
        let border = self.final_layout().border;
        self.legend_geometry()
            .map_or(border, |legend| border + legend.content_inset)
    }

    /// Where to paint this fieldset, if it has a rendered legend
    pub fn legend_geometry(&self) -> Option<LegendGeometry> {
        let SpecialElementData::Fieldset(data) = self.element_data()?.special_data else {
            return None;
        };
        let fieldset = self.final_layout();
        let legend = self.tree().get(data.node)?.final_layout();
        #[cfg(feature = "writing-mode")]
        let wm = self.layout_data().writing_mode;
        #[cfg(not(feature = "writing-mode"))]
        let wm = stylo_taffy::WritingMode::empty();
        let is_vertical_rl = wm.is_vertical() && !wm.is_vertical_lr();

        let Point { x, y } = data.relative_offset;
        let start = legend.location;
        let (left, top) = match (wm.is_vertical(), is_vertical_rl) {
            (false, _) => (start.x - x, start.y - y),
            (true, false) => (start.x - y, start.y - x),
            (true, true) => (start.x + y, start.y - x),
        };
        let mut gap = Rect {
            left,
            top,
            right: left + legend.size.width,
            bottom: top + legend.size.height,
        };
        // Along the block axis: the size of the legend, its margins, its end and the border
        let (legend_size, before, after, legend_end, border) = if !wm.is_vertical() {
            let Rect { top, bottom, .. } = legend.margin;
            (
                gap.bottom - gap.top,
                top,
                bottom,
                gap.bottom,
                fieldset.border.top,
            )
        } else if is_vertical_rl {
            let Rect { left, right, .. } = legend.margin;
            let end = fieldset.size.width - gap.left;
            (legend.size.width, right, left, end, fieldset.border.right)
        } else {
            let Rect { left, right, .. } = legend.margin;
            (
                legend.size.width,
                left,
                right,
                gap.right,
                fieldset.border.left,
            )
        };
        let margin_box = before + legend_size + after;
        // The border is centered on the border box of the legend, but it does not leave its margin box
        let centered = before + (legend_size - border) / 2.0;
        let border_start = centered.min(margin_box - border).max(0.0);
        let depth = legend_end.max(border_start + border);
        let at_start = |value: f32| {
            let mut rect = Rect::ZERO;
            if !wm.is_vertical() {
                rect.top = value;
            } else if is_vertical_rl {
                rect.right = value;
            } else {
                rect.left = value;
            }
            rect
        };
        if !wm.is_vertical() {
            (gap.top, gap.bottom) = (0.0, depth);
        } else if is_vertical_rl {
            (gap.left, gap.right) = (fieldset.size.width - depth, fieldset.size.width);
        } else {
            (gap.left, gap.right) = (0.0, depth);
        }
        Some(LegendGeometry {
            border_inset: at_start(border_start),
            gap,
            content_inset: at_start((margin_box - border).max(0.0)),
        })
    }
}

impl BaseDocument {
    /// Find the rendered legend of the fieldset `id`, before the boxes of its children are built.
    pub(super) fn update_rendered_legend(&mut self, id: NodeId) -> Option<NodeId> {
        let node = &self.nodes[id];
        if !node.is_fieldset() {
            return None;
        }
        let old = node.rendered_legend();
        let legend = if node.has_boxes() {
            self.first_legend_child(id)
        } else {
            None
        };
        if old != legend {
            self.nodes[id].element_data_mut()?.special_data = match legend {
                Some(node) => SpecialElementData::Fieldset(RenderedLegend {
                    node,
                    relative_offset: Point::ZERO,
                }),
                None => SpecialElementData::None,
            };
            // Only the rendered legend is blockified and a formatting context of its own
            for id in [old, legend].into_iter().flatten() {
                if let Some(node) = self.nodes.get_mut(id) {
                    node.insert_damage(ALL_DAMAGE);
                    node.invalidate_layout_cache();
                }
            }
        }
        legend
    }

    fn first_legend_child(&self, parent: NodeId) -> Option<NodeId> {
        self.nodes[parent].children.iter().find_map(|&id| {
            let node = &self.nodes[id];
            let display = node.primary_styles()?.clone_display();
            if display.is_contents() {
                return self.first_legend_child(id);
            }
            let is_legend = node.data.is_element_with_tag_name(&local_name!("legend"));
            (is_legend && !display.is_none() && in_flow(node)).then_some(id)
        })
    }
}

impl LayoutPassState<'_> {
    /// The children that the running algorithm of `id` is to see
    pub(super) fn part_of_children<'a>(&self, id: NodeId, children: &'a [NodeId]) -> &'a [NodeId] {
        match &self.fieldset_pass {
            Some(pass) if pass.fieldset == id && !children.is_empty() => {
                let (legend, content) = children.split_at(1);
                if pass.space.is_for_legend {
                    legend
                } else {
                    content
                }
            }
            _ => children,
        }
    }

    pub(super) fn legend_space(&self, id: NodeId) -> LegendSpace {
        match &self.fieldset_pass {
            Some(pass) if pass.fieldset == id => pass.space,
            _ => LegendSpace::default(),
        }
    }

    /// The rendered legend of `id`, unless the layout of that fieldset is already under way
    pub(super) fn legend_to_lay_out(&self, id: NodeId) -> Option<NodeId> {
        let legend = self.nodes[id].rendered_legend()?;
        let under_way = self.fieldset_pass.as_ref();
        under_way
            .is_none_or(|pass| pass.fieldset != id)
            .then_some(legend)
    }

    /// Lay out a fieldset with a rendered legend: the legend, and then the content below it.
    pub(super) fn compute_fieldset_layout(
        &mut self,
        node_id: taffy::NodeId,
        legend: NodeId,
        inputs: LayoutInput,
    ) -> LayoutOutput {
        let outer = self.fieldset_pass.replace(FieldsetPass {
            fieldset: dom_node_id(node_id),
            space: LegendSpace::default(),
        });
        let output = self.compute_legend_and_content(node_id, legend, inputs);
        self.fieldset_pass = outer;
        output
    }

    fn set_part(&mut self, space: LegendSpace) {
        if let Some(pass) = &mut self.fieldset_pass {
            pass.space = space;
        }
        // Set by the algorithm of a column flex container. It does not place the legend.
        #[cfg(feature = "writing-mode")]
        {
            self.current_align_axis_is_inline = false;
        }
    }

    fn compute_legend_and_content(
        &mut self,
        node_id: taffy::NodeId,
        legend: NodeId,
        mut inputs: LayoutInput,
    ) -> LayoutOutput {
        let is_measurement = inputs.run_mode == RunMode::ComputeSize;

        // The fieldset is as wide as the wider one of the two, unless it has a width. In that case
        // the measurements agree.
        if inputs.known_dimensions.width.is_none() {
            let measure = LayoutInput {
                run_mode: RunMode::ComputeSize,
                axis: RequestedAxis::Horizontal,
                requested_baselines: RequestedBaselines::NONE,
                ..inputs
            };
            let content = self.compute_child_layout_in_current_wm(node_id, measure, None);
            self.set_part(LegendSpace {
                is_for_legend: true,
                ..Default::default()
            });
            let legend = compute_block_layout(self, node_id, measure, None);
            inputs.known_dimensions.width = Some(content.size.width.max(legend.size.width));
        }
        if let (true, RequestedAxis::Horizontal, Some(width)) =
            (is_measurement, inputs.axis, inputs.known_dimensions.width)
        {
            return LayoutOutput::from_outer_size(Size { width, height: 0.0 });
        }

        self.set_part(LegendSpace {
            is_for_legend: true,
            ..Default::default()
        });
        let legend_inputs = LayoutInput {
            axis: RequestedAxis::Both,
            // Keeps Taffy from leaving out the child if the size of the fieldset is given
            requested_baselines: RequestedBaselines::FIRST,
            vertical_margins_are_collapsible: Line::FALSE,
            ..inputs
        };
        let (mut legend_output, children) =
            compute_block_layout_with_children(self, node_id, legend_inputs);
        let mut layout = children
            .first()
            .map(|child| child.layout)
            .unwrap_or_default();

        // The border box of the legend is centered on the border, as far as its margin box stays in
        // it. A larger margin box starts where the fieldset starts.
        let style = self.get_core_container_style(node_id);
        let parent_size = inputs.parent_size;
        let padding = style
            .padding()
            .resolve_or_zero(parent_size.width, resolve_calc_value);
        let border = style
            .border()
            .resolve_or_zero(parent_size.width, resolve_calc_value);
        let margin_box = layout.size.height + layout.margin.vertical_axis_sum();
        let free_space = border.top - margin_box;
        let mut start = layout.margin.top;
        if free_space >= 0.0 {
            let centered = (border.top - layout.size.height) / 2.0;
            start += (centered - start).clamp(0.0, free_space);
        }
        let mut space = LegendSpace {
            block_start: (-free_space).max(0.0),
            ..Default::default()
        };
        // A given height includes that space, but the content has at least no height
        if space.block_start > 0.0 && style.box_sizing() == BoxSizing::ContentBox {
            let content_height = |size: Size<Dimension>| {
                let size = size
                    .maybe_resolve(parent_size, resolve_calc_value)
                    .maybe_apply_aspect_ratio(style.aspect_ratio());
                size.height
                    .map(|height| (height - space.block_start).max(0.0))
            };
            let (height, min, max) = (
                content_height(style.size()),
                content_height(style.min_size()),
                content_height(style.max_size()),
            );
            (space.height, space.min_height, space.max_height) = (height, min, max);
        }
        let overflow = style.overflow();
        let is_scroll_container =
            overflow.x.is_scroll_container() || overflow.y.is_scroll_container();
        let (direction, claims) = (style.direction(), style.is_containing_block());
        drop(style);

        let content_width =
            inputs.known_dimensions.width.unwrap_or(0.0) - (padding + border).horizontal_axis_sum();
        let relative_offset = Point {
            x: self.relative_inline_offset(legend, content_width, direction.is_rtl()),
            y: layout.location.y - border.top - padding.top - layout.margin.top,
        };
        let shift = start + relative_offset.y - layout.location.y;
        layout.location.y += shift;
        if !is_measurement {
            self.set_unrounded_layout(taffy_node_id(legend), &layout);
            if let Some(el) = self.nodes[dom_node_id(node_id)].element_data_mut() {
                el.special_data = SpecialElementData::Fieldset(RenderedLegend {
                    node: legend,
                    relative_offset,
                });
            }
        }

        self.set_part(space);
        let mut output = self.compute_child_layout_in_current_wm(node_id, inputs, None);
        if is_measurement {
            return output;
        }

        // The algorithm measured the overflow from the end of the space for the legend
        let content_overflow = output.scrollable_overflow_rect;
        let mut rect = content_overflow.rect();
        rect.bottom += space.block_start;
        if !content_overflow.is_reversed().y {
            rect.top = (rect.top + space.block_start).min(0.0);
        }
        if !is_scroll_container {
            rect = rect.union(self.legend_overflow(legend, &layout, border));
        }

        // What is positioned in the legend refers to the padding box of the fieldset, and not to
        // the box of the content.
        if !legend_output.oof_candidates.is_empty() {
            legend_output
                .oof_candidates
                .translate(Point { x: 0.0, y: shift });
            let area = OofPositioningArea {
                size: output.size - border.sum_axes(),
                offset: Point {
                    x: border.left,
                    y: border.top,
                },
            };
            let candidates = legend_output.oof_candidates.take();
            let candidates = candidates.as_slice();
            let mut result = compute_oof_layout_for_area(
                self, node_id, candidates, area, direction, claims, area,
            );
            self.add_hoisted_children(node_id, &result.hoisted);
            result.unclaimed.append(&mut output.oof_candidates);
            output.oof_candidates = result.unclaimed;
            if !is_scroll_container {
                rect = rect.union(result.scrollable_overflow_rect);
            }
        }
        output.scrollable_overflow_rect =
            ScrollableOverflow::new(rect, content_overflow.is_reversed());
        output
    }

    /// The part of the position of the legend that is due to `position: relative`
    fn relative_inline_offset(&self, legend: NodeId, content_width: f32, is_rtl: bool) -> f32 {
        // Only `position: relative` has these here
        let inset = self.child_layout_style(&self.nodes[legend]).inset();
        let left = inset.left.maybe_resolve(content_width, resolve_calc_value);
        let right = inset.right.maybe_resolve(content_width, resolve_calc_value);
        let right = right.map(|right| -right);
        let offset = if is_rtl {
            right.or(left)
        } else {
            left.or(right)
        };
        offset.unwrap_or(0.0)
    }

    /// The overflow area of the legend, relative to the padding box of the fieldset
    fn legend_overflow(&self, legend: NodeId, layout: &Layout, border: Rect<f32>) -> Rect<f32> {
        let mut rect = Rect {
            left: 0.0,
            top: 0.0,
            right: layout.size.width,
            bottom: layout.size.height,
        };
        let overflow = self.child_layout_style(&self.nodes[legend]).overflow();
        let shifted = |rect: Rect<f32>, x: f32, y: f32| Rect {
            left: rect.left + x,
            right: rect.right + x,
            top: rect.top + y,
            bottom: rect.bottom + y,
        };
        if overflow.x == taffy::Overflow::Visible && overflow.y == taffy::Overflow::Visible {
            let inner = layout.scrollable_overflow_rect.rect();
            rect = rect.union(shifted(inner, layout.border.left, layout.border.top));
        }
        let Point { x, y } = layout.location;
        shifted(rect, x - border.left, y - border.top)
    }
}
