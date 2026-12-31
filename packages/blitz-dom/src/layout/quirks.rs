//! Quirks Standard §§3.5-7 and 3.13. Taffy works in logical axes: height is the block size,
//! including when the root takes its writing mode from the body. Resolve the two
//! floors with the same style getters and percentage bases as the layout itself.

use blitz_traits::node_id::NodeId;
use markup5ever::{local_name, ns};
use style::values::computed::ColumnSpan;
use style::values::specified::box_::{DisplayInside, DisplayOutside};
use stylo_taffy::CopyStyleGetters;
use taffy::{
    BoxSizing, CompactLength, CoreStyle, KeywordLimits, LayoutInput, MaybeMath, MaybeResolve,
    ResolveOrZero, Size,
};

use super::{LayoutPassState, resolve_calc_value};
use crate::quirks::body_of;
use crate::{BaseDocument, dom_node_id};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Floors {
    pub(super) root: Option<(NodeId, f32)>,
    pub(super) body: Option<(NodeId, f32)>,
}

/// Both rules compare border boxes, but Taffy's minimum is in box-sizing units.
struct Edges {
    margin: Size<f32>,
    padding_border: Size<f32>,
    adjustment: Size<f32>,
    min: Size<Option<f32>>,
}

impl Edges {
    fn new(style: &impl CoreStyle, parent: Size<f32>) -> Self {
        let inline = Some(parent.width);
        let margin = style
            .margin()
            .resolve_or_zero(inline, resolve_calc_value)
            .sum_axes();
        let padding = style.padding().resolve_or_zero(inline, resolve_calc_value);
        let border = style.border().resolve_or_zero(inline, resolve_calc_value);
        let padding_border = (padding + border).sum_axes();
        let adjustment = if style.box_sizing() == BoxSizing::ContentBox {
            padding_border
        } else {
            Size::ZERO
        };
        let min = style
            .min_size()
            .maybe_resolve(parent.map(Some), resolve_calc_value);
        Self {
            margin,
            padding_border,
            adjustment,
            min,
        }
    }

    fn floor(&self, block: f32) -> f32 {
        (block - self.margin.height - self.adjustment.height).max(self.min.height.unwrap_or(0.))
    }
}

impl Floors {
    fn for_document(doc: &BaseDocument) -> Self {
        let mut floors = Self::default();
        let Some(root) = doc.try_root_element() else {
            return floors;
        };
        if !root
            .element_data()
            .is_some_and(|el| el.name.ns == ns!(html) && el.name.local == local_name!("html"))
            || root.primary_styles().is_none()
        {
            return floors;
        }
        let viewport = doc.stylist.device().au_viewport_size();
        let viewport = Size {
            width: viewport.width.to_f32_px(),
            height: viewport.height.to_f32_px(),
        };
        #[cfg(feature = "writing-mode")]
        let (style, viewport) = {
            let wm = doc.root_layout_wm(root.id);
            (
                root.layout_style_in(wm),
                if wm.is_vertical() {
                    viewport.transpose()
                } else {
                    viewport
                },
            )
        };
        #[cfg(not(feature = "writing-mode"))]
        let style = root.layout_style();

        let edges = Edges::new(&style, viewport);
        let size = style.size();
        let max = style
            .max_size()
            .maybe_resolve(viewport.map(Some), resolve_calc_value);
        let specified = size.maybe_resolve(viewport.map(Some), resolve_calc_value);
        let stretch = viewport - edges.margin - edges.adjustment;
        let used = specified.unwrap_or(stretch).maybe_clamp(edges.min, max) + edges.adjustment;
        let mut content = (used - edges.padding_border).map(|v| v.max(0.));
        if size.height.is_auto() {
            let floor = edges.floor(viewport.height);
            floors.root = Some((root.id, floor));
            content.height =
                (floor + edges.adjustment.height - edges.padding_border.height).max(0.);
        }

        let Some(body) = body_of(root) else {
            return floors;
        };
        let Some(computed) = body.primary_styles() else {
            return floors;
        };
        let body_style = body.layout_style();
        if !body_style.size().height.is_auto()
            || body_style.position().is_out_of_flow()
            || computed.clone_float() != style::values::computed::Float::None
            || computed.clone_display().outside() != DisplayOutside::Block
            || (computed.get_column().column_span == ColumnSpan::All
                && style.style.get_column().is_multicol())
        {
            return floors;
        }
        let edges = Edges::new(&body_style, content);
        #[cfg(feature = "writing-mode")]
        let content =
            if doc.root_layout_wm(root.id).is_vertical() != body.writing_mode().is_vertical() {
                content.transpose()
            } else {
                content
            };
        floors.body = Some((body.id, edges.floor(content.height)));
        floors
    }

    pub(super) fn update(doc: &mut BaseDocument) {
        let floors = Self::for_document(doc);
        let old = std::mem::replace(&mut doc.quirks_floors, floors);
        if old != floors {
            // Neither floor is part of Taffy's input key. The former body may
            // still be in the tree after a different body became the first.
            for (id, _) in [old.root, old.body, floors.root, floors.body]
                .into_iter()
                .flatten()
            {
                let mut next = Some(id);
                while let Some(node) = next.and_then(|id| doc.nodes.get_mut(id)) {
                    node.clear_layout_cache();
                    next = node.layout_parent.get();
                }
            }
        }
    }

    pub(super) fn minimum(&self, id: NodeId) -> Option<f32> {
        self.root
            .filter(|(node, _)| *node == id)
            .or_else(|| self.body.filter(|(node, _)| *node == id))
            .map(|(_, value)| value)
    }
}

impl LayoutPassState<'_> {
    pub(super) fn quirks_layout(
        &mut self,
        node_id: taffy::NodeId,
        mut inputs: LayoutInput,
        block_ctx: Option<&mut taffy::BlockContext<'_>>,
    ) -> taffy::LayoutOutput {
        let id = dom_node_id(node_id);
        let parent_height = inputs.parent_size.height;
        let given_height = inputs.known_dimensions.height;
        let (basis, mut depends) = self.percentage_basis(id, &mut inputs);
        let inherited = self.quirks_basis;
        // Taffy keys a measured size by the parent's width alone, so the parent's height has
        // to be compared here as well. Only a definite one resolves min-height and max-height.
        let given = parent_height.or(inherited);
        let key = (parent_height.is_some(), given);
        if let Some(&cached) = self.quirks_bases.get(&id) {
            if cached != key {
                self.nodes[id].clear_layout_cache();
                self.quirks_bases.remove(&id);
            } else {
                depends = true;
            }
        }
        // Tables use a prebuilt grid rather than the core style. Preserve the
        // author's minimum in case this box is no longer the body next time.
        let floor = self.quirks_floors.minimum(id);
        let old_min = floor.and_then(|floor| {
            Some(std::mem::replace(
                self.table_minimum(id)?,
                taffy::Dimension::length(floor),
            ))
        });
        let used = std::mem::take(&mut self.used_quirks_basis);
        // §3.13. Taffy has one box-sizing for both axes. Keep the inline axis
        // untouched and express the cell's border-box heights in content units.
        let previous = self.quirks_limits;
        self.quirks_limits = floor.map(|h| (id, Some(h), None));
        if self.nodes[id].display_constructed_as().inside() == DisplayInside::TableCell {
            let style = self.nodes[id].layout_style();
            if style.box_sizing() == BoxSizing::ContentBox {
                let parent = inputs.parent_size;
                let padding = style
                    .padding()
                    .resolve_or_zero(parent.width, resolve_calc_value);
                let border = style
                    .border()
                    .resolve_or_zero(parent.width, resolve_calc_value);
                let extra = (padding + border).sum_axes().height;
                let [height, min, max] = [
                    style
                        .size()
                        .height
                        .maybe_resolve(parent.height, resolve_calc_value),
                    style
                        .min_size()
                        .height
                        .maybe_resolve(parent.height, resolve_calc_value),
                    style
                        .max_size()
                        .height
                        .maybe_resolve(parent.height, resolve_calc_value),
                ];
                // A cell outside a table is laid out by a flow container, which
                // otherwise passes a known height including the edges twice.
                if inputs.sizing_mode == taffy::SizingMode::InherentSize
                    && (inputs.known_dimensions.height.is_none()
                        || !self.nodes[id]
                            .layout_parent
                            .get()
                            .is_some_and(|p| self.nodes[p].flags.is_table_root()))
                {
                    inputs.known_dimensions.height =
                        height.map(|h| h.maybe_clamp(min, max).max(extra));
                }
                let content = |h: f32| (h - extra).max(0.);
                drop(style);
                self.quirks_limits = Some((id, min.map(content), max.map(content)));
            }
        }
        self.quirks_basis = basis;
        // The parent took this height for an automatic one, so it has not applied keyword limits.
        if inputs.sizing_mode == taffy::SizingMode::KeywordLimited
            && given_height.is_none()
            && inputs.known_dimensions.both_axis_defined()
        {
            let style = self.child_layout_style(&self.nodes[id]);
            let limits = KeywordLimits::new(&style, inputs.parent_size, resolve_calc_value);
            drop(style);
            if let Some(limits) = limits {
                let width = inputs.available_space.width;
                limits.apply(self, &mut inputs, width, Size::NONE, |state, inputs| {
                    state.cached_layout(node_id, inputs, None)
                });
            }
        }
        let output = self.cached_layout(node_id, inputs, block_ctx);
        self.quirks_limits = previous;
        self.quirks_basis = inherited;
        if let Some(min) = old_min {
            *self.table_minimum(id).unwrap() = min;
        }
        // Record a dependency only on the path back up to the containing block.
        depends |= self.used_quirks_basis && basis == given;
        if depends {
            self.quirks_bases.insert(id, key);
        }
        self.used_quirks_basis = used || (depends && parent_height.is_none());
        output
    }

    fn table_minimum(&mut self, id: NodeId) -> Option<&mut taffy::Dimension> {
        let crate::node::SpecialElementData::TableRoot(ctx) =
            &mut self.nodes[id].element_data_mut()?.special_data
        else {
            return None;
        };
        Some(&mut std::sync::Arc::get_mut(ctx)?.style.min_size.height)
    }

    /// §3.5: only a percentage block size can use the more distant containing
    /// block. Auto flow boxes pass the fallback down without becoming definite.
    fn percentage_basis(&self, id: NodeId, inputs: &mut LayoutInput) -> (Option<f32>, bool) {
        let node = &self.nodes[id];
        let Some(computed) = node.primary_styles() else {
            return (None, false);
        };
        let display = computed.clone_display();
        let position = stylo_taffy::convert::position(computed.get_box().position);
        #[cfg(feature = "writing-mode")]
        if self.layout_wm_of(id).is_vertical() != self.layout_wm.is_vertical() {
            return (None, false);
        }
        #[cfg(feature = "writing-mode")]
        let style = node.layout_style_in(self.layout_wm_of(id));
        #[cfg(not(feature = "writing-mode"))]
        let style = node.layout_style();
        let height = style.size().height;
        if height.is_auto()
            && position != taffy::Position::Absolute
            && matches!(
                display.inside(),
                DisplayInside::Flow | DisplayInside::FlowRoot
            )
        {
            // The height of a cell is only for its children, not for theirs.
            if self.cell_around(node).is_some() {
                return (None, false);
            }
            return (inputs.parent_size.height.or(self.quirks_basis), false);
        }
        if inputs.parent_size.height.is_none()
            && inputs.known_dimensions.height.is_none()
            && !position.is_out_of_flow()
            && height.into_raw().tag() == CompactLength::PERCENT_TAG
            && display.outside() != DisplayOutside::TableCaption
            && !matches!(
                display.inside(),
                DisplayInside::TableRow
                    | DisplayInside::TableRowGroup
                    | DisplayInside::TableHeaderGroup
                    | DisplayInside::TableFooterGroup
                    | DisplayInside::TableCell
            )
        {
            // The containing block is another one, so min-height and max-height use it too
            // (https://github.com/whatwg/quirks/issues/95).
            if let Some(value) = height.maybe_resolve(self.quirks_basis, resolve_calc_value) {
                let inline = inputs.parent_size.width;
                let padding = style.padding().resolve_or_zero(inline, resolve_calc_value);
                let border = style.border().resolve_or_zero(inline, resolve_calc_value);
                let pb = (padding + border).sum_axes().height;
                let min = style
                    .min_size()
                    .height
                    .maybe_resolve(self.quirks_basis, resolve_calc_value);
                let max = style
                    .max_size()
                    .height
                    .maybe_resolve(self.quirks_basis, resolve_calc_value);
                let adjustment = if style.box_sizing() == BoxSizing::ContentBox {
                    pb
                } else {
                    0.
                };
                inputs.known_dimensions.height =
                    Some((value.maybe_clamp(min, max) + adjustment).max(pb));
            }
            return (None, true);
        }
        (None, false)
    }
}
