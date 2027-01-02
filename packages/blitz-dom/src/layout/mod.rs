//! Enable the dom to lay itself out using taffy
//!
//! In servo, style and layout happen together during traversal
//! However, in Blitz, we do a style pass then a layout pass.
//! This is slower, yes, but happens fast enough that it's not a huge issue.

#[cfg(feature = "floats")]
use crate::node::NodeFlags;
use crate::node::{ComputedStyleRef, ImageData, ListItemLayout, NodeData, SpecialElementData};
use crate::{document::BaseDocument, dom_node_id, node::Node, taffy_node_id};
use blitz_traits::node_id::NodeId as DomNodeId;
use markup5ever::{LocalName, local_name};
use std::cell::Ref;
use std::ops::{Deref, DerefMut};
use std::sync::Arc;
use style::Atom;
use style::values::computed::length_percentage::CalcLengthPercentage;
use style::values::computed::{CSSPixelLength, ColumnSpan, MaxSize, Size};
use style::values::generics::column::ColumnCount;
use style::values::generics::length::{
    LengthPercentageOrAuto as StyloLengthPercentageOrAuto, LengthPercentageOrNormal,
};
use style::values::specified::box_::{DisplayInside, DisplayOutside};
use stylo_taffy::CopyStyleGetters;
use stylo_taffy::TaffyStyloStyle;
use taffy::{
    AxisStaticEdge, AxisStaticPosition, BlockContext, CalcHandle, CoreStyle as _,
    DetailedLayoutInfo, FlexDirection, FlexboxContainerStyle as _, FlexboxItemStyle as _,
    LayoutContainingBlock, LayoutPartialTree, MaybeMath as _, NodeId, OofCandidate, ResolveOrZero,
    RoundTree, RunMode, TraversePartialTree, TraverseTree, compute_block_layout,
    compute_cached_layout, compute_flexbox_layout, compute_grid_lanes_layout, compute_grid_layout,
    compute_leaf_layout, compute_oof_layout, prelude::*,
};

pub(crate) mod construct;
pub(crate) mod counters;
pub(crate) mod damage;
pub(crate) mod inline;
pub(crate) mod legend;
pub(crate) mod list;
pub(crate) mod multicol;
pub(crate) mod paint_tree;
pub(crate) mod quirks;
pub(crate) mod replaced;
pub(crate) mod round;
pub(crate) mod table;
#[cfg(feature = "writing-mode")]
pub(crate) mod writing_mode;

use self::multicol::{LayoutMulticolContainer, MulticolContainerStyle, compute_multicol_layout};
use self::replaced::{IntrinsicSizes, ReplacedContext, compute_replaced_layout};
use self::table::TableTreeWrapper;

/// The default object size for replaced elements
/// (https://drafts.csswg.org/css-images/#default-object-size).
const DEFAULT_OBJECT_SIZE: taffy::Size<f32> = taffy::Size {
    width: 300.0,
    height: 150.0,
};

/// The size in CSS px of an inline `<svg>` where neither its style nor its `viewBox` says anything: 100% of
/// the viewport for the root element, like in browsers, and the default object size otherwise.
#[cfg(feature = "svg")]
pub(crate) fn default_svg_size(doc: &BaseDocument, node_id: DomNodeId) -> taffy::Size<f32> {
    if !doc.is_root_element(node_id) {
        return DEFAULT_OBJECT_SIZE;
    }
    let size = doc.stylist.device().au_viewport_size();
    taffy::Size {
        width: size.width.to_f32_px(),
        height: size.height.to_f32_px(),
    }
}

/// The intrinsic dimensions and default object size for a replaced element
/// whose intrinsic dimensions are determined by its tag: an image with no
/// loaded resource has no intrinsic dimensions and a zero default object size;
/// a canvas has an intrinsic size and aspect ratio given by its width/height
/// attributes (defaulting to 300x150); other replaced elements (video, iframe,
/// embed) have no intrinsic dimensions and the 300x150 default object size.
fn tag_intrinsic_sizes(
    tag_name: &LocalName,
    attr_size: taffy::Size<Option<f32>>,
) -> (IntrinsicSizes, taffy::Size<f32>) {
    if *tag_name == local_name!("img") || *tag_name == local_name!("svg") {
        return (IntrinsicSizes::default(), taffy::Size::ZERO);
    }
    if *tag_name == local_name!("canvas") {
        let width = attr_size.width.unwrap_or(300.0);
        let height = attr_size.height.unwrap_or(150.0);
        return (
            IntrinsicSizes {
                width: Some(width),
                height: Some(height),
                ratio: Some(width / height),
            },
            DEFAULT_OBJECT_SIZE,
        );
    }
    (IntrinsicSizes::default(), DEFAULT_OBJECT_SIZE)
}

pub(crate) fn resolve_calc_value(calc: CalcHandle, parent_size: f32) -> f32 {
    let calc = unsafe { &*(calc.ptr() as *const CalcLengthPercentage) };
    let result = calc.resolve(CSSPixelLength::new(parent_size));
    result.px()
}

/// See [`LayoutPassState::last_baseline_source`]
#[derive(Clone, Copy, PartialEq)]
enum LastBaseline {
    None,
    First,
    Last,
}

type ChildLayout<'doc> = fn(
    &mut LayoutPassState<'doc>,
    NodeId,
    taffy::LayoutInput,
    Option<&mut BlockContext<'_>>,
) -> taffy::LayoutOutput;

/// Per-pass layout state: wraps the document for the duration of a layout pass and carries
/// the Taffy tree trait implementations. Derefs to [`BaseDocument`].
///
/// Public so that embedders can drive Taffy over a Blitz document themselves (e.g. a
/// custom `LayoutPartialTree` wrapper which intercepts some nodes — multi-column or
/// paginated layout — and delegates everything else to Blitz).
pub struct LayoutPassState<'doc> {
    doc: &'doc mut BaseDocument,
    /// The writing mode of the box whose layout algorithm is currently running (see
    /// `layout::writing_mode`). Child styles read during that algorithm are expressed in its axes.
    #[cfg(feature = "writing-mode")]
    pub(crate) layout_wm: stylo_taffy::WritingMode,
    /// The root element and the writing mode its algorithm runs in (see `BaseDocument::root_layout_wm`).
    #[cfg(feature = "writing-mode")]
    root_id: Option<crate::NodeId>,
    #[cfg(feature = "writing-mode")]
    root_wm: stylo_taffy::WritingMode,
    /// Whether the node whose layout algorithm is running aligns its children's `align-self` in its
    /// inline axis (a column flex container).
    #[cfg(feature = "writing-mode")]
    pub(crate) current_align_axis_is_inline: bool,
    /// The box currently being laid out in an orthogonal flow and its containing block's inline
    /// size, against which its percentage padding resolves (see `layout::writing_mode`).
    #[cfg(feature = "writing-mode")]
    pub(crate) orthogonal_percent_basis: Option<(crate::NodeId, f32)>,
    // Select the cache path once, not at every node in a standards document.
    layout_child: ChildLayout<'doc>,
    quirks_basis: Option<f32>,
    used_quirks_basis: bool,
    quirks_limits: Option<(DomNodeId, Option<f32>, Option<f32>)>,
    /// The innermost fieldset with a rendered legend being laid out (see `layout::legend`)
    fieldset_pass: Option<legend::FieldsetPass>,
}

impl<'doc> LayoutPassState<'doc> {
    /// The containing block's inline size when `dom_id` is the box currently laid out in an orthogonal
    /// flow: its percentage padding resolves against it (see `layout::writing_mode`).
    #[inline]
    fn orthogonal_percent_basis_of(&self, dom_id: crate::NodeId) -> Option<f32> {
        #[cfg(feature = "writing-mode")]
        {
            self.orthogonal_percent_basis
                .filter(|(node, _)| *node == dom_id)
                .map(|(_, basis)| basis)
        }
        #[cfg(not(feature = "writing-mode"))]
        {
            let _ = dom_id;
            None
        }
    }

    /// Start a layout pass over `doc`.
    pub fn new(doc: &'doc mut BaseDocument) -> Self {
        #[cfg(feature = "writing-mode")]
        let root_id = doc.try_root_element().map(|root| root.id);
        let layout_child: ChildLayout<'doc> = if doc.quirks_mode() == crate::QuirksMode::Quirks {
            quirks::Floors::update(doc);
            Self::quirks_layout
        } else {
            Self::cached_layout
        };
        Self {
            #[cfg(feature = "writing-mode")]
            root_wm: root_id.map_or(stylo_taffy::WritingMode::empty(), |id| {
                doc.root_layout_wm(id)
            }),
            doc,
            #[cfg(feature = "writing-mode")]
            root_id,
            #[cfg(feature = "writing-mode")]
            layout_wm: stylo_taffy::WritingMode::empty(),
            #[cfg(feature = "writing-mode")]
            current_align_axis_is_inline: false,
            #[cfg(feature = "writing-mode")]
            orthogonal_percent_basis: None,
            layout_child,
            quirks_basis: None,
            used_quirks_basis: false,
            quirks_limits: None,
            fieldset_pass: None,
        }
    }
}

impl Deref for LayoutPassState<'_> {
    type Target = BaseDocument;
    fn deref(&self) -> &BaseDocument {
        self.doc
    }
}

impl DerefMut for LayoutPassState<'_> {
    fn deref_mut(&mut self) -> &mut BaseDocument {
        self.doc
    }
}

impl BaseDocument {
    /// Recursively clear hoisted child lists for this node and its subtree,
    /// including anonymous blocks and pseudo-elements.
    pub(crate) fn clear_subtree_hoisted_children(&self, node_id: DomNodeId) {
        let Some(node) = self.nodes.get(node_id) else {
            return;
        };
        self.clear_hoisted_children(node);
        for &child in &node.anonymous_blocks {
            self.clear_subtree_hoisted_children(child);
        }
        // Anonymous blocks borrow their children from the DOM tree.
        if !node.is_anonymous() {
            for child in node
                .children
                .iter()
                .copied()
                .chain(node.before())
                .chain(node.after())
            {
                self.clear_subtree_hoisted_children(child);
            }
        }
    }

    pub(crate) fn clear_hoisted_children(&self, containing_block: &Node) {
        let mut hoisted = containing_block.hoisted_children.borrow_mut();
        for &hoisted_id in hoisted.iter() {
            // A box which has since been claimed by another containing block
            // must keep pointing at that one.
            if let Some(node) = self.nodes.get(hoisted_id) {
                if node.oof_containing_block.get() == Some(containing_block.id) {
                    node.oof_containing_block.set(None);
                }
            }
        }
        hoisted.clear();
    }
}

impl LayoutPassState<'_> {
    fn node_from_id(&self, node_id: taffy::prelude::NodeId) -> &Node {
        &self.nodes[dom_node_id(node_id)]
    }
    fn node_from_id_mut(&mut self, node_id: taffy::prelude::NodeId) -> &mut Node {
        &mut self.nodes[dom_node_id(node_id)]
    }

    /// Only the box currently being laid out needs the root, body or cell overrides.
    pub(super) fn apply_quirks_floor(
        &self,
        dom_id: crate::NodeId,
        style: &mut TaffyStyloStyle<ComputedStyleRef<'_>>,
    ) {
        if let Some((id, min, max)) = self.quirks_limits
            && id == dom_id
        {
            style.quirks_min_height = min;
            style.quirks_max_height = max;
        }
    }

    fn cached_layout(
        &mut self,
        node_id: NodeId,
        inputs: taffy::LayoutInput,
        block_ctx: Option<&mut BlockContext<'_>>,
    ) -> taffy::LayoutOutput {
        // Before the cache is asked: this depends on the styles of the cell and the table.
        let inputs = self.scroll_container_in_cell_inputs(node_id, inputs);
        // Floats around a multi-column container do not affect it, so it is cached like any other
        // formatting context. It lays out its content for each measurement.
        #[cfg(feature = "floats")]
        let block_ctx = block_ctx.filter(|_| !self.is_multicol_container(node_id));
        #[cfg(feature = "floats")]
        if let Some(block_ctx) = block_ctx {
            return self.cached_layout_in_outer_bfc(node_id, inputs, block_ctx);
        }
        compute_cached_layout(self, node_id, inputs, |tree, id, inputs| {
            tree.compute_child_layout_internal(id, inputs, block_ctx)
        })
    }

    /// Lay out a box that takes part in the block formatting context of an ancestor. It places its
    /// floats in that context and flows around the ones that are already there, and neither is part
    /// of the cache key or of the output. So only a box away from floats is cached: below them,
    /// unless its content may reach up, and not where they still adjoin its top margin, as they
    /// push down cleared content then even if they have no height.
    #[cfg(feature = "floats")]
    fn cached_layout_in_outer_bfc(
        &mut self,
        node_id: NodeId,
        inputs: taffy::LayoutInput,
        block_ctx: &mut BlockContext<'_>,
    ) -> taffy::LayoutOutput {
        use taffy::CacheTree as _;

        let has_floats = block_ctx.has_floats();
        let beside_floats =
            block_ctx.has_active_floats(0.0) || block_ctx.has_adjoining_float(taffy::Clear::Both);
        let reaches_floats = |state: &Self| {
            let flags = state.nodes[dom_node_id(node_id)].flags;
            beside_floats || (has_floats && flags.contains(NodeFlags::CONTENT_MAY_REACH_UP))
        };
        if !reaches_floats(self)
            && let Some(output) = self.cache_get(node_id, &inputs)
        {
            return output;
        }
        let mark = block_ctx.float_mark();
        let output = self.compute_child_layout_internal(node_id, inputs, Some(&mut *block_ctx));
        let may_reach_up = self.content_may_reach_up(dom_node_id(node_id));
        self.nodes[dom_node_id(node_id)]
            .flags
            .set(NodeFlags::CONTENT_MAY_REACH_UP, may_reach_up);
        if reaches_floats(self) || block_ctx.float_mark() != mark {
            // The descendants no longer have the layout that an older entry stands for
            self.cache_clear(node_id);
        } else {
            self.cache_store(node_id, &inputs, output.clone());
        }
        output
    }

    /// Whether a block that has just been laid out holds a box with a negative margin on its top
    /// or bottom, at any depth in the same block formatting context. Lines never reach up.
    #[cfg(feature = "floats")]
    fn content_may_reach_up(&self, node_id: DomNodeId) -> bool {
        let node = &self.nodes[node_id];
        if node.flags.is_inline_root() {
            return false;
        }
        let children = node.layout_children.borrow();
        children.iter().flatten().any(|&child| {
            let child = &self.nodes[child];
            let margin = self.child_layout_style(child).margin();
            child.flags.contains(NodeFlags::CONTENT_MAY_REACH_UP)
                || [margin.top, margin.bottom].iter().any(|side| {
                    let side = side.into_raw();
                    // The sign of a calc() with percentages depends on the container
                    side.is_plain_calc() || side.value() < 0.0
                })
        })
    }

    /// Run the node's layout algorithm, then lay out the out-of-flow (absolute/fixed)
    /// boxes for which it is the containing block. Must be called inside the layout
    /// cache wrapper so that cache hits do not re-run the out-of-flow pass.
    fn compute_child_layout_internal(
        &mut self,
        node_id: NodeId,
        inputs: taffy::tree::LayoutInput,
        block_ctx: Option<&mut BlockContext<'_>>,
    ) -> taffy::tree::LayoutOutput {
        #[cfg(feature = "writing-mode")]
        {
            self.compute_child_layout_in_own_wm(node_id, inputs, block_ctx)
        }
        #[cfg(not(feature = "writing-mode"))]
        {
            self.compute_child_layout_in_current_wm(node_id, inputs, block_ctx)
        }
    }

    /// Lay out `node_id` in the writing mode of the currently running algorithm (its parent's)
    pub(crate) fn compute_child_layout_in_current_wm(
        &mut self,
        node_id: NodeId,
        inputs: taffy::tree::LayoutInput,
        block_ctx: Option<&mut BlockContext<'_>>,
    ) -> taffy::tree::LayoutOutput {
        if let Some(legend) = self.legend_to_lay_out(dom_node_id(node_id)) {
            return self.compute_fieldset_layout(node_id, legend, inputs);
        }
        let last_baseline = if inputs.requested_baselines.last() {
            self.last_baseline_source(node_id)
        } else {
            LastBaseline::Last
        };
        let mut inner_inputs = inputs;
        if last_baseline != LastBaseline::Last {
            let first = inputs.requested_baselines.first() || last_baseline == LastBaseline::First;
            inner_inputs.requested_baselines = taffy::RequestedBaselines::new(first, false);
        }
        let mut output = self.dispatch_child_layout(node_id, inner_inputs, block_ctx);
        if last_baseline != LastBaseline::Last {
            let first = output.baselines.first();
            let last = first.filter(|_| last_baseline == LastBaseline::First);
            let first = first.filter(|_| inputs.requested_baselines.first());
            output.baselines = taffy::Baselines::new(first, last);
        }
        if inputs.run_mode == RunMode::PerformLayout {
            let in_rows = self.layout_oof_boxes_in_rows(node_id, &mut output);
            let in_spans = self.compute_inline_oof_layout(node_id, &inputs, &mut output);
            // This replaces the list of hoisted children.
            compute_oof_layout(self, node_id, &mut output);
            self.add_hoisted_children(node_id, &in_rows);
            self.add_hoisted_children(node_id, &in_spans);
        }
        output
    }

    /// Which baseline of a node an inline-block around it is aligned by. CSS 2.1 §10.8.1 has the last
    /// line box "in the normal flow". For browsers that leaves out block-level tables, and a
    /// block-level flex or grid container counts with its first baseline.
    fn last_baseline_source(&self, node_id: NodeId) -> LastBaseline {
        let node = &self.nodes[dom_node_id(node_id)];
        let Some(display) = node.display_style() else {
            return LastBaseline::Last;
        };
        if display.outside() != DisplayOutside::Block {
            return LastBaseline::Last;
        }
        match display.inside() {
            DisplayInside::Table => LastBaseline::None,
            DisplayInside::Flex | DisplayInside::Grid | DisplayInside::GridLanes => {
                LastBaseline::First
            }
            _ => LastBaseline::Last,
        }
    }

    /// The style of a node being laid out *by* the node whose algorithm is currently running,
    /// expressed in that node's writing mode (see `layout::writing_mode`).
    #[inline]
    pub(crate) fn child_layout_style<'a>(
        &self,
        node: &'a Node,
    ) -> stylo_taffy::TaffyStyloStyle<ComputedStyleRef<'a>> {
        #[cfg(feature = "writing-mode")]
        let mut style = {
            let mut style = node.layout_style_in(self.layout_wm);
            style.align_axis_is_inline = self.current_align_axis_is_inline;
            style
        };
        #[cfg(not(feature = "writing-mode"))]
        let mut style = node.layout_style();
        if style.overflow().y.is_scroll_container()
            && !node.is_inline_box_element()
            && matches!(
                style.effective_display().inside(),
                DisplayInside::Flow | DisplayInside::FlowRoot
            )
        {
            let flag = stylo_taffy::StyleFlags::LAST_BASELINE_IS_MARGIN_EDGE;
            style.flags.insert(flag);
        }
        if let Some(table) = node.table_context() {
            if table.collapsed {
                style.flags.insert(stylo_taffy::StyleFlags::COLLAPSED_TABLE);
                style.set_quirks_min_height(0.);
            } else if !table.captions.is_empty() || self.parent_measures_table(node) {
                style.flags.insert(stylo_taffy::StyleFlags::TABLE_WRAPPER);
            }
        }
        style
    }

    /// Whether `table` is an item of a flex or grid container that would take the height of its
    /// style as its height, even if the rows need more. The same goes for an out-of-flow table that
    /// needs less, as some of its rows are hidden.
    pub(super) fn parent_measures_table(&self, table: &Node) -> bool {
        let context = table.table_context();
        if table.is_out_of_flow() && context.is_some_and(|it| it.hidden_tracks.is_some()) {
            return true;
        }
        let Some(parent) = table.layout_parent.get().map(|id| &self.nodes[id]) else {
            return false;
        };
        match parent.taffy_display() {
            Display::Grid => true,
            // In a column the height only counts if the flex basis is `auto`.
            Display::Flex => {
                let direction = parent.layout_style().flex_direction();
                matches!(direction, FlexDirection::Row | FlexDirection::RowReverse)
                    || table.layout_style().flex_basis().is_auto()
            }
            _ => false,
        }
    }

    fn dispatch_child_layout(
        &mut self,
        node_id: NodeId,
        inputs: taffy::tree::LayoutInput,
        block_ctx: Option<&mut BlockContext<'_>>,
    ) -> taffy::tree::LayoutOutput {
        let orthogonal_percent_basis = self.orthogonal_percent_basis_of(dom_node_id(node_id));
        #[cfg(feature = "svg")]
        let root_svg_size = {
            let dom_id = dom_node_id(node_id);
            let is_svg = self.nodes[dom_id]
                .data
                .is_element_with_tag_name(&local_name!("svg"));
            (is_svg && self.doc.is_root_element(dom_id)).then(|| default_svg_size(self.doc, dom_id))
        };
        let node = &mut self.nodes[dom_node_id(node_id)];

        let font_styles = node.primary_styles().map(|style| {
            use style::values::computed::font::LineHeight;

            let font_size = style.slow_clone_font_size().used_size().px();
            let line_height = match style.clone_line_height() {
                LineHeight::Normal => font_size * 1.2,
                LineHeight::Number(num) => font_size * num.0,
                LineHeight::Length(value) => value.0.px(),
            };

            (font_size, line_height)
        });
        #[cfg(feature = "svg")]
        let zoom = node
            .primary_styles()
            .map_or(1.0, |style| style.effective_zoom.value());
        let font_size = font_styles.map(|s| s.0);
        let resolved_line_height = font_styles.map(|s| s.1);
        let is_replaced = node.is_replaced_element();

        match &mut node.data {
            NodeData::Text(data) => {
                // With the new "inline context" architecture all text nodes should be wrapped in an "inline layout context"
                // and should therefore never be measured individually.
                #[cfg(feature = "tracing")]
                tracing::error!(
                    node_id = ?dom_node_id(node_id),
                    data = ?data,
                    "Tried to lay out text node individually",
                );

                #[cfg(not(feature = "tracing"))]
                let _ = data;

                taffy::LayoutOutput::HIDDEN
                // unreachable!();

                // compute_leaf_layout(inputs, &node.style, |known_dimensions, available_space| {
                //     let context = TextContext {
                //         text_content: &data.content.trim(),
                //         writing_mode: WritingMode::Horizontal,
                //     };
                //     let font_metrics = FontMetrics {
                //         char_width: 8.0,
                //         char_height: 16.0,
                //     };
                //     text_measure_function(
                //         known_dimensions,
                //         available_space,
                //         &context,
                //         &font_metrics,
                //     )
                // })
            }
            NodeData::Element(element_data) | NodeData::AnonymousBlock(element_data) => {
                let multiline = element_data.name.local == local_name!("textarea");
                if multiline || element_data.is_text_input() {
                    let rows = if multiline {
                        element_data
                            .attr(local_name!("rows"))
                            .and_then(|val| val.parse::<f32>().ok())
                            .unwrap_or(2.0)
                    } else {
                        1.0
                    };

                    let width = if multiline {
                        element_data
                            .attr(local_name!("cols"))
                            .and_then(|val| val.parse::<f32>().ok())
                            .map(|cols| cols * font_size.unwrap_or(16.0) * 0.6)
                            .unwrap_or(300.0)
                    } else {
                        match inputs.available_space.width {
                            AvailableSpace::Definite(limit) => limit.min(300.0),
                            AvailableSpace::MinContent => 0.0,
                            AvailableSpace::MaxContent => 300.0,
                        }
                    };

                    let output = compute_leaf_layout(
                        inputs,
                        &node.layout_style(),
                        resolve_calc_value,
                        |_known_size, _available_space| taffy::Size {
                            width,
                            height: resolved_line_height.unwrap_or(16.0) * rows,
                        },
                    );
                    if inputs.run_mode == RunMode::PerformLayout {
                        let pb = {
                            let style = node.layout_style();
                            style
                                .padding()
                                .resolve_or_zero(inputs.parent_size.width, resolve_calc_value)
                                + style
                                    .border()
                                    .resolve_or_zero(inputs.parent_size.width, resolve_calc_value)
                        };
                        let content_width = (output.size.width - pb.horizontal_axis_sum()).max(0.0);
                        let doc = &mut *self.doc;
                        let node = &mut doc.nodes[dom_node_id(node_id)];
                        if let Some(input) = node
                            .data
                            .downcast_element_mut()
                            .and_then(|el| el.text_input_data_mut())
                        {
                            input.set_wrap_width(Some(content_width));
                            input.refresh_layout(
                                &mut doc.font_ctx.lock().unwrap(),
                                &mut doc.layout_ctx,
                            );
                        }
                    }
                    return output;
                }

                if *element_data.name.local == *"input" {
                    match element_data.input_type() {
                        // if the input type is hidden, hide it
                        Some("hidden") => {
                            return taffy::LayoutOutput::HIDDEN;
                        }
                        Some(kind @ ("checkbox" | "radio")) => {
                            // Flex and grid containers can stretch it, so this is not in its style
                            let size = if kind == "radio" { 18.0 } else { 20.0 };
                            return compute_leaf_layout(
                                inputs,
                                &node.layout_style(),
                                resolve_calc_value,
                                |_known_size, _available_space| taffy::Size {
                                    width: size,
                                    height: size,
                                },
                            );
                        }
                        _ => {}
                    }
                }

                if is_replaced {
                    // Width/height attributes are presentational hints mapped to the CSS
                    // width/height properties by
                    // `synthesize_presentational_hints_for_legacy_attributes`, so they
                    // are already part of the style. They are only read here for the
                    // elements whose attributes determine their *intrinsic* size
                    // (canvas, and custom widgets on canvas tags).
                    let attr_size = taffy::Size {
                        width: element_data
                            .attr(local_name!("width"))
                            .and_then(|val| val.parse::<f32>().ok()),
                        height: element_data
                            .attr(local_name!("height"))
                            .and_then(|val| val.parse::<f32>().ok()),
                    };

                    // Get the element's intrinsic dimensions and default object size
                    let (intrinsic_sizes, default_object_size) = match &element_data.special_data {
                        // An `<svg>` as the root element fills the viewport in each axis
                        // without a size, whatever its `viewBox`
                        #[cfg(feature = "svg")]
                        SpecialElementData::Image(_) | SpecialElementData::None
                            if root_svg_size.is_some() =>
                        {
                            (IntrinsicSizes::default(), root_svg_size.unwrap())
                        }
                        #[cfg(feature = "svg")]
                        SpecialElementData::Image(_) | SpecialElementData::None
                            if element_data.name.local == local_name!("svg") =>
                        {
                            let font_size = font_size.unwrap_or(16.0);
                            let (width, height, ratio) =
                                crate::node::inline_svg_sizes(element_data, font_size, zoom);
                            (
                                IntrinsicSizes {
                                    width,
                                    height,
                                    ratio,
                                },
                                DEFAULT_OBJECT_SIZE.map(|it| it * zoom),
                            )
                        }
                        SpecialElementData::Image(image_data) => match &**image_data {
                            ImageData::Raster(image) => {
                                let (width, height) = (image.width as f32, image.height as f32);
                                (
                                    IntrinsicSizes {
                                        width: Some(width),
                                        height: Some(height),
                                        ratio: Some(width / height),
                                    },
                                    DEFAULT_OBJECT_SIZE,
                                )
                            }
                            #[cfg(feature = "svg")]
                            ImageData::Svg(svg) => {
                                let mut width = svg.intrinsic_width();
                                let mut height = svg.intrinsic_height();
                                // An SVG with no declared dimensions and no viewBox has no
                                // intrinsic dimensions per CSS, but usvg still resolves a
                                // concrete size; use it in place of the default object size.
                                if width.is_none()
                                    && height.is_none()
                                    && svg.viewbox_aspect_ratio().is_none()
                                {
                                    let size = svg.tree.size();
                                    width = Some(size.width());
                                    height = Some(size.height());
                                }
                                (
                                    IntrinsicSizes {
                                        width,
                                        height,
                                        ratio: Some(svg.aspect_ratio()),
                                    },
                                    DEFAULT_OBJECT_SIZE,
                                )
                            }
                            ImageData::None => (IntrinsicSizes::default(), taffy::Size::ZERO),
                        },
                        SpecialElementData::Canvas(_)
                        | SpecialElementData::SubDocument(_)
                        | SpecialElementData::None => {
                            tag_intrinsic_sizes(&element_data.name.local, attr_size)
                        }
                        #[cfg(feature = "custom-widget")]
                        SpecialElementData::CustomWidget(widget_data) => {
                            let (fallback, default_object_size) =
                                tag_intrinsic_sizes(&element_data.name.local, attr_size);
                            // A canvas's content attributes determine its intrinsic size,
                            // overriding the widget-reported one; the widget-reported size
                            // in turn overrides the tag's fallback.
                            let attr_intrinsic =
                                if *element_data.name.local == local_name!("canvas") {
                                    attr_size
                                } else {
                                    taffy::Size::NONE
                                };
                            let attr_ratio = match (attr_intrinsic.width, attr_intrinsic.height) {
                                (Some(w), Some(h)) => Some(w / h),
                                _ => None,
                            };
                            let widget_sizes = widget_data.widget.intrinsic_sizes();
                            (
                                IntrinsicSizes {
                                    width: attr_intrinsic
                                        .width
                                        .or(widget_sizes.width)
                                        .or(fallback.width),
                                    height: attr_intrinsic
                                        .height
                                        .or(widget_sizes.height)
                                        .or(fallback.height),
                                    ratio: attr_ratio.or(widget_sizes.ratio).or(fallback.ratio),
                                },
                                default_object_size,
                            )
                        }
                        _ => unreachable!(),
                    };

                    #[cfg(feature = "writing-mode")]
                    let (intrinsic_sizes, default_object_size) =
                        if node.writing_mode().is_vertical() {
                            // Intrinsic sizes are physical; the element's algorithm runs in its own writing mode
                            (
                                crate::layout::replaced::IntrinsicSizes {
                                    width: intrinsic_sizes.height,
                                    height: intrinsic_sizes.width,
                                    ratio: intrinsic_sizes.ratio.map(|ratio| 1.0 / ratio),
                                },
                                default_object_size.transpose(),
                            )
                        } else {
                            (intrinsic_sizes, default_object_size)
                        };

                    let replaced_context = ReplacedContext {
                        intrinsic_sizes,
                        default_object_size,
                    };

                    let mut style = node.layout_style();
                    style.set_percent_basis(orthogonal_percent_basis);
                    return compute_replaced_layout(
                        inputs,
                        &style,
                        resolve_calc_value,
                        &replaced_context,
                    );
                }

                if node.flags.is_table_root() {
                    // The space available to an absolutely positioned table never exceeds
                    // the size of its containing block (less the table's margins), even
                    // when negative insets would otherwise add to it
                    // (https://drafts.csswg.org/css-tables-3/#abspos).
                    let mut inputs = inputs;
                    if self.nodes[dom_node_id(node_id)].is_out_of_flow() {
                        let margin = self.nodes[dom_node_id(node_id)]
                            .layout_style()
                            .margin()
                            .resolve_or_zero(inputs.parent_size.width, resolve_calc_value);
                        let max_available_space = inputs
                            .parent_size
                            .maybe_sub(margin.sum_axes())
                            .maybe_max(taffy::Size::ZERO);
                        inputs.available_space =
                            inputs.available_space.maybe_min(max_available_space);
                    }

                    let SpecialElementData::TableRoot(context) = &self.nodes[dom_node_id(node_id)]
                        .data
                        .downcast_element()
                        .unwrap()
                        .special_data
                    else {
                        panic!("Node marked as table root but doesn't have TableContext");
                    };
                    let context = Arc::clone(context);

                    let is_measured_by_parent =
                        self.parent_measures_table(&self.nodes[dom_node_id(node_id)]);
                    let mut table_wrapper = TableTreeWrapper {
                        doc: self,
                        ctx: context,
                        grid_offset: 0.,
                        is_measured_by_parent,
                        style_override: None,
                        cell_candidates: Vec::new(),
                        moved_overflow: None,
                        full_grid: None,
                        keeps_width: false,
                    };
                    let mut output = table_wrapper.layout(node_id, inputs);

                    // Absolutely positioned children take no part in the table grid. Their
                    // static position is the top-left of the table's content box.
                    let moved_overflow = table_wrapper.moved_overflow;
                    let context = table_wrapper.ctx;
                    if inputs.run_mode == RunMode::PerformLayout && !context.oof_children.is_empty()
                    {
                        let style = &context.style;
                        let parent_width = inputs.parent_size.width;
                        let padding = style
                            .padding
                            .resolve_or_zero(parent_width, resolve_calc_value);
                        let border = style
                            .border
                            .resolve_or_zero(parent_width, resolve_calc_value);
                        let static_position = taffy::Point {
                            x: padding.left + border.left,
                            y: table_wrapper.grid_offset + padding.top + border.top,
                        }
                        .map(|pos| AxisStaticPosition::from_edge(pos, AxisStaticEdge::Start));
                        let in_flow_count = context.cells.len() + context.captions.len();
                        for (idx, (child_id, position)) in context.oof_children.iter().enumerate() {
                            output.oof_candidates.push(OofCandidate {
                                node: taffy_node_id(*child_id),
                                order: (in_flow_count + idx) as u32,
                                position: *position,
                                static_position,
                            });
                        }
                    }

                    // HACK: Cap scrollable overflow at node size to prevent scrolling
                    let overflow = output.scrollable_overflow_rect;
                    let mut rect = taffy::Rect {
                        left: 0.0,
                        top: 0.0,
                        right: overflow.right().min(output.size.width),
                        bottom: overflow.bottom().min(output.size.height),
                    };
                    if let Some(moved) = moved_overflow
                        && !self.is_scroll_container(dom_node_id(node_id))
                    {
                        rect = rect.union(moved);
                    }
                    output.scrollable_overflow_rect = taffy::ScrollableOverflow::new(
                        rect,
                        output.scrollable_overflow_rect.is_reversed(),
                    );

                    return output;
                }

                if node.flags.is_inline_root() {
                    return self.compute_inline_layout(dom_node_id(node_id), inputs, block_ctx);
                }

                // The default CSS file will set
                match node.taffy_display() {
                    display @ (Display::Block | Display::FlowRoot) => {
                        if self.is_multicol_container(node_id) {
                            compute_multicol_layout(self, node_id, inputs)
                        } else {
                            // A flow-root does not participate in its parent's block context
                            let block_ctx = block_ctx.filter(|_| display == Display::Block);
                            let marker = (self.nodes[dom_node_id(node_id)].list_item())
                                .and_then(ListItemLayout::outside_line);
                            match marker {
                                Some(line) => {
                                    self.compute_list_item_layout(node_id, inputs, block_ctx, line)
                                }
                                None => compute_block_layout(self, node_id, inputs, block_ctx),
                            }
                        }
                    }
                    Display::Flex => {
                        #[cfg(feature = "writing-mode")]
                        {
                            self.current_align_axis_is_inline = node.is_column_flex_container();
                        }
                        compute_flexbox_layout(self, node_id, inputs)
                    }
                    Display::Grid => compute_grid_layout(self, node_id, inputs),
                    Display::GridLanes => compute_grid_lanes_layout(self, node_id, inputs),
                    Display::None => taffy::LayoutOutput::HIDDEN,
                }
            }
            NodeData::Document(_) => compute_block_layout(self, node_id, inputs, None),

            _ => taffy::LayoutOutput::HIDDEN,
        }
    }
}

impl TraversePartialTree for LayoutPassState<'_> {
    type ChildIter<'a>
        = RefCellChildIter<'a>
    where
        Self: 'a;

    fn child_ids(&self, node_id: NodeId) -> Self::ChildIter<'_> {
        let layout_children = self.node_from_id(node_id).layout_children.borrow(); //.unwrap().as_ref();
        RefCellChildIter::new(Ref::map(layout_children, |children| {
            let children = children.as_ref().map(|c| c.as_slice()).unwrap_or(&[]);
            self.part_of_children(dom_node_id(node_id), children)
        }))
    }

    fn child_count(&self, node_id: NodeId) -> usize {
        self.node_from_id(node_id)
            .layout_children
            .borrow()
            .as_ref()
            .map(|c| self.part_of_children(dom_node_id(node_id), c).len())
            .unwrap_or(0)
    }

    fn get_child_id(&self, node_id: NodeId, index: usize) -> NodeId {
        let children = self.node_from_id(node_id).layout_children.borrow();
        let children = children.as_ref().unwrap();
        taffy_node_id(self.part_of_children(dom_node_id(node_id), children)[index])
    }
}
impl TraverseTree for LayoutPassState<'_> {}

impl LayoutPartialTree for LayoutPassState<'_> {
    type CoreContainerStyle<'a>
        = TaffyStyloStyle<ComputedStyleRef<'a>>
    where
        Self: 'a;

    type CustomIdent = Atom;

    fn get_core_container_style(&self, node_id: NodeId) -> Self::CoreContainerStyle<'_> {
        #[cfg(feature = "writing-mode")]
        {
            // Container styles are read by the node's own algorithm (or, for the containing block
            // of an out-of-flow box, by that box's algorithm) and are expressed in the node's writing mode.
            let dom_id = dom_node_id(node_id);
            let mut style = self.nodes[dom_id].layout_style_in(self.layout_wm_of(dom_id));
            style.set_percent_basis(self.orthogonal_percent_basis_of(dom_id));
            self.apply_quirks_floor(dom_id, &mut style);
            style.legend_space = self.legend_space(dom_id);
            style
        }
        #[cfg(not(feature = "writing-mode"))]
        {
            let dom_id = dom_node_id(node_id);
            let mut style = self.node_from_id(node_id).layout_style();
            self.apply_quirks_floor(dom_id, &mut style);
            style.legend_space = self.legend_space(dom_id);
            style
        }
    }

    fn set_unrounded_layout(&mut self, node_id: NodeId, layout: &Layout) {
        *self.node_from_id_mut(node_id).unrounded_layout_mut() = *layout;
    }

    fn resolve_calc_value(&self, calc: CalcHandle, parent_size: f32) -> f32 {
        resolve_calc_value(calc, parent_size)
    }

    #[inline(always)]
    fn compute_child_layout(
        &mut self,
        node_id: NodeId,
        inputs: taffy::LayoutInput,
    ) -> taffy::LayoutOutput {
        (self.layout_child)(self, node_id, inputs, None)
    }
}

impl LayoutContainingBlock for LayoutPassState<'_> {
    type OofItemStyle<'a>
        = TaffyStyloStyle<ComputedStyleRef<'a>>
    where
        Self: 'a;

    fn get_oof_item_style(&self, node_id: NodeId) -> Self::OofItemStyle<'_> {
        self.child_layout_style(self.node_from_id(node_id))
    }

    fn clear_hoisted_children(&mut self, node_id: NodeId) {
        self.doc.clear_hoisted_children(self.node_from_id(node_id));
    }

    fn add_hoisted_children(&mut self, node_id: NodeId, hoisted: &[NodeId]) {
        let containing_block = dom_node_id(node_id);
        let node = self.node_from_id(node_id);
        node.hoisted_children
            .borrow_mut()
            .extend(hoisted.iter().copied().map(dom_node_id));
        for &hoisted_id in hoisted {
            self.node_from_id(hoisted_id)
                .oof_containing_block
                .set(Some(containing_block));
        }
    }

    fn get_detailed_layout_info(&self, node_id: NodeId) -> &DetailedLayoutInfo<Atom> {
        self.node_from_id(node_id)
            .element_data()
            .map(|element| &element.detailed_layout_info)
            .unwrap_or(&DetailedLayoutInfo::None)
    }
}

impl LayoutPassState<'_> {
    /// The inputs to look a measured size up by. The parent's height only matters to a box that
    /// resolves a percentage against it. For any other box it would just split the cache, which
    /// nested flex containers pay for many times over.
    fn measure_key(&self, node: &crate::Node, inputs: &taffy::LayoutInput) -> taffy::LayoutInput {
        let mut inputs = *inputs;
        if inputs.run_mode == taffy::RunMode::ComputeSize
            && inputs.parent_size.height.is_some()
            && !self.uses_parent_height(node)
        {
            inputs.parent_size.height = None;
        }
        inputs
    }

    fn uses_parent_height(&self, node: &crate::Node) -> bool {
        // An anonymous block hands the height on to its content, as does an inline box that is split.
        if matches!(node.data, NodeData::AnonymousBlock(_)) || node.is_split_inline() {
            return true;
        }
        let Some(style) = node.primary_styles() else {
            return true;
        };
        // In a vertical writing mode, of the box or of its parent, the block axis is the other one.
        #[cfg(feature = "writing-mode")]
        if style.writing_mode.is_vertical() || self.layout_wm.is_vertical() {
            return true;
        }
        let position = style.get_position();
        let fixed = |size: &Size| match size {
            Size::Auto => true,
            Size::LengthPercentage(size) => !size.0.has_percentage(),
            _ => false,
        };
        !(fixed(&position.height)
            && fixed(&position.min_height)
            && match &position.max_height {
                MaxSize::None => true,
                MaxSize::LengthPercentage(size) => !size.0.has_percentage(),
                _ => false,
            })
    }
}

impl taffy::CacheTree for LayoutPassState<'_> {
    #[inline]
    fn cache_get(
        &self,
        node_id: NodeId,
        inputs: &taffy::LayoutInput,
    ) -> Option<taffy::LayoutOutput> {
        let node = self.node_from_id(node_id);
        let cache = &node.try_layout_data()?.cache;
        cache.get(&self.measure_key(node, inputs))
    }

    #[inline]
    fn cache_store(
        &mut self,
        node_id: NodeId,
        inputs: &taffy::LayoutInput,
        layout_output: taffy::LayoutOutput,
    ) {
        let inputs = self.measure_key(self.node_from_id(node_id), inputs);
        self.node_from_id_mut(node_id)
            .cache_mut()
            .store(&inputs, layout_output);
    }

    #[inline]
    fn cache_clear(&mut self, node_id: NodeId) {
        self.node_from_id_mut(node_id).clear_layout_cache();
    }
}

impl taffy::LayoutBlockContainer for LayoutPassState<'_> {
    type BlockContainerStyle<'a>
        = TaffyStyloStyle<ComputedStyleRef<'a>>
    where
        Self: 'a;

    type BlockItemStyle<'a>
        = TaffyStyloStyle<ComputedStyleRef<'a>>
    where
        Self: 'a;

    fn get_block_container_style(&self, node_id: NodeId) -> Self::BlockContainerStyle<'_> {
        self.get_core_container_style(node_id)
    }

    fn get_block_child_style(&self, child_node_id: NodeId) -> Self::BlockItemStyle<'_> {
        self.child_layout_style(self.node_from_id(child_node_id))
    }

    #[inline(always)]
    fn compute_block_child_layout(
        &mut self,
        node_id: NodeId,
        inputs: taffy::LayoutInput,
        block_ctx: Option<&mut BlockContext<'_>>,
    ) -> taffy::LayoutOutput {
        (self.layout_child)(self, node_id, inputs, block_ctx)
    }

    #[cfg(feature = "floats")]
    fn margins_collapse_through_own_content(&self, node_id: NodeId) -> Option<bool> {
        let node = self.node_from_id(node_id);
        let element = node.element_data()?;
        if node.flags.is_inline_root() {
            let inline = element.inline_layout_data.as_ref()?;
            return Some(
                inline.text.is_empty()
                    && inline.layout.inline_boxes().len() == 0
                    && node.list_item().is_none(),
            );
        }
        let holds_no_blocks = element.text_input_data().is_some()
            || element.checkbox_input_checked().is_some()
            || self.is_multicol_container(node_id);
        holds_no_blocks.then_some(false)
    }
}

impl MulticolContainerStyle for TaffyStyloStyle<ComputedStyleRef<'_>> {
    fn column_count(&self) -> Option<u16> {
        match self.style.get_column().column_count {
            ColumnCount::Integer(count) => Some(count.0.clamp(1, u16::MAX as i32) as u16),
            ColumnCount::Auto => None,
        }
    }

    fn column_width(&self) -> Option<f32> {
        match self.style.get_column().column_width {
            StyloLengthPercentageOrAuto::LengthPercentage(width) => Some(width.0.px()),
            StyloLengthPercentageOrAuto::Auto => None,
        }
    }

    fn column_gap(&self) -> taffy::LengthPercentage {
        match &self.style.get_position().column_gap {
            LengthPercentageOrNormal::LengthPercentage(gap) => {
                stylo_taffy::convert::length_percentage(&gap.0)
            }
            // The used value of `column-gap: normal` is `1em` in multi-column layout
            LengthPercentageOrNormal::Normal => taffy::LengthPercentage::length(
                self.style.get_font().font_size.computed_size().px(),
            ),
        }
    }
}

impl LayoutMulticolContainer for LayoutPassState<'_> {
    type MulticolContainerStyle<'a>
        = TaffyStyloStyle<ComputedStyleRef<'a>>
    where
        Self: 'a;

    fn get_multicol_container_style(&self, node_id: NodeId) -> Self::MulticolContainerStyle<'_> {
        self.get_core_container_style(node_id)
    }
}

impl LayoutPassState<'_> {
    /// Whether a block container is laid out as a multi-column container. Containers with a
    /// `column-span: all` child are not, as spanners are not supported: laying them out as a
    /// single column keeps the spanner at its full width.
    fn is_multicol_container(&self, node_id: NodeId) -> bool {
        let node = self.node_from_id(node_id);
        let is_multicol = node
            .primary_styles()
            .is_some_and(|styles| styles.get_column().is_multicol());
        is_multicol
            && !node.is_split_inline()
            && !node.layout_children.borrow().iter().flatten().any(|id| {
                self.nodes[*id]
                    .primary_styles()
                    .is_some_and(|styles| styles.get_column().column_span == ColumnSpan::All)
                    && node.rendered_legend() != Some(*id)
            })
    }
}

impl taffy::LayoutFlexboxContainer for LayoutPassState<'_> {
    type FlexboxContainerStyle<'a>
        = TaffyStyloStyle<ComputedStyleRef<'a>>
    where
        Self: 'a;

    type FlexboxItemStyle<'a>
        = TaffyStyloStyle<ComputedStyleRef<'a>>
    where
        Self: 'a;

    fn get_flexbox_container_style(&self, node_id: NodeId) -> Self::FlexboxContainerStyle<'_> {
        self.get_core_container_style(node_id)
    }

    fn get_flexbox_child_style(&self, child_node_id: NodeId) -> Self::FlexboxItemStyle<'_> {
        self.child_layout_style(self.node_from_id(child_node_id))
    }
}

impl taffy::LayoutGridContainer for LayoutPassState<'_> {
    type GridContainerStyle<'a>
        = TaffyStyloStyle<ComputedStyleRef<'a>>
    where
        Self: 'a;

    type GridItemStyle<'a>
        = TaffyStyloStyle<ComputedStyleRef<'a>>
    where
        Self: 'a;

    fn get_grid_container_style(&self, node_id: NodeId) -> Self::GridContainerStyle<'_> {
        self.get_core_container_style(node_id)
    }

    fn get_grid_child_style(&self, child_node_id: NodeId) -> Self::GridItemStyle<'_> {
        self.child_layout_style(self.node_from_id(child_node_id))
    }

    fn get_subgrid_container_style(
        &self,
        child_node_id: NodeId,
    ) -> Option<Self::GridContainerStyle<'_>> {
        let node = self.node_from_id(child_node_id);
        // TODO: support subgrids in an orthogonal flow
        #[cfg(feature = "writing-mode")]
        {
            let node_wm = node.writing_mode();
            if node_wm.is_vertical() != self.layout_wm.is_vertical()
                || node_wm.is_vertical_lr() != self.layout_wm.is_vertical_lr()
            {
                return None;
            }
        }
        node.can_be_subgrid().then(|| self.child_layout_style(node))
    }

    fn compute_subgrid_layout(
        &mut self,
        node_id: NodeId,
        inputs: taffy::LayoutInput,
        subgrid: taffy::SubgridContext<'_, Atom>,
    ) -> taffy::LayoutOutput {
        #[cfg(feature = "writing-mode")]
        let parent_wm = {
            let node_wm = self.layout_wm_of(dom_node_id(node_id));
            core::mem::replace(&mut self.layout_wm, node_wm)
        };
        let mut output = taffy::compute_subgrid_layout(self, node_id, inputs, subgrid);
        compute_oof_layout(self, node_id, &mut output);
        #[cfg(feature = "writing-mode")]
        {
            self.layout_wm = parent_wm;
        }
        // The layout depends on the surrounding grids, which aren't part of the cache key
        self.node_from_id_mut(node_id).cache_mut().clear_entries();
        output
    }

    fn set_detailed_grid_info(
        &mut self,
        node_id: NodeId,
        detailed_grid_info: taffy::DetailedGridInfo<Atom>,
    ) {
        let node = self.node_from_id_mut(node_id);
        if let Some(element) = node.element_data_mut() {
            element.detailed_layout_info = DetailedLayoutInfo::Grid(Box::new(detailed_grid_info));
        }
    }

    fn set_detailed_grid_lanes_info(
        &mut self,
        node_id: NodeId,
        detailed_grid_lanes_info: taffy::DetailedGridLanesInfo<Atom>,
    ) {
        let node = self.node_from_id_mut(node_id);
        if let Some(element) = node.element_data_mut() {
            element.detailed_layout_info =
                DetailedLayoutInfo::GridLanes(Box::new(detailed_grid_lanes_info));
        }
    }
}

impl RoundTree for LayoutPassState<'_> {
    fn get_unrounded_layout(&self, node_id: NodeId) -> Layout {
        *self.node_from_id(node_id).unrounded_layout()
    }

    fn set_final_layout(&mut self, node_id: NodeId, layout: &Layout) {
        *self.node_from_id_mut(node_id).final_layout_mut() = *layout;
        self.clamp_node_scroll_offset(dom_node_id(node_id));
    }

    fn is_out_of_flow(&self, node_id: NodeId) -> bool {
        self.node_from_id(node_id)
            .out_of_flow
            .load(core::sync::atomic::Ordering::Relaxed)
    }

    fn hoisted_child_count(&self, node_id: NodeId) -> usize {
        self.node_from_id(node_id).hoisted_children.borrow().len()
    }

    fn get_hoisted_child_id(&self, node_id: NodeId, index: usize) -> NodeId {
        taffy_node_id(self.node_from_id(node_id).hoisted_children.borrow()[index])
    }
}

pub(crate) struct TaffyDebugTree<'doc>(pub(crate) &'doc BaseDocument);

impl TaffyDebugTree<'_> {
    fn node_from_id(&self, node_id: NodeId) -> &Node {
        &self.0.nodes[dom_node_id(node_id)]
    }
}

impl TraversePartialTree for TaffyDebugTree<'_> {
    type ChildIter<'a>
        = RefCellChildIter<'a>
    where
        Self: 'a;

    fn child_ids(&self, node_id: NodeId) -> Self::ChildIter<'_> {
        let layout_children = self.node_from_id(node_id).layout_children.borrow();
        RefCellChildIter::new(Ref::map(layout_children, |children| {
            children.as_ref().map(|c| c.as_slice()).unwrap_or(&[])
        }))
    }

    fn child_count(&self, node_id: NodeId) -> usize {
        self.node_from_id(node_id)
            .layout_children
            .borrow()
            .as_ref()
            .map(|c| c.len())
            .unwrap_or(0)
    }

    fn get_child_id(&self, node_id: NodeId, index: usize) -> NodeId {
        taffy_node_id(
            self.node_from_id(node_id)
                .layout_children
                .borrow()
                .as_ref()
                .unwrap()[index],
        )
    }
}

impl TraverseTree for TaffyDebugTree<'_> {}

impl PrintTree for TaffyDebugTree<'_> {
    fn get_debug_label(&self, node_id: NodeId) -> &'static str {
        let node = &self.node_from_id(node_id);

        match node.data {
            NodeData::Document(_) => "DOCUMENT",
            // NodeData::Doctype { .. } => return "DOCTYPE",
            NodeData::Text { .. } => node.node_debug_str().leak(),
            NodeData::Comment { .. } => "COMMENT",
            NodeData::AnonymousBlock(_) => "ANONYMOUS BLOCK",
            NodeData::Element(_) => {
                let style = node.layout_style();
                let display = match node.taffy_display() {
                    Display::Flex => match taffy::FlexboxContainerStyle::flex_direction(&style) {
                        FlexDirection::Row | FlexDirection::RowReverse => "FLEX ROW",
                        FlexDirection::Column | FlexDirection::ColumnReverse => "FLEX COL",
                    },
                    Display::Grid => "GRID",
                    Display::GridLanes => "GRID LANES",
                    Display::Block => "BLOCK",
                    Display::FlowRoot => "FLOW ROOT",
                    Display::None => "NONE",
                };
                format!("{} ({})", node.node_debug_str(), display).leak()
            } // NodeData::ProcessingInstruction { .. } => return "PROCESSING INSTRUCTION",
        }
    }

    fn get_final_layout(&self, node_id: NodeId) -> Layout {
        *self.node_from_id(node_id).final_layout()
    }
}

// pub struct ChildIter<'a>(std::slice::Iter<'a, usize>);
// impl<'a> Iterator for ChildIter<'a> {
//     type Item = NodeId;
//     fn next(&mut self) -> Option<Self::Item> {
//         self.0.next().copied().map(NodeId::from)
//     }
// }

pub struct RefCellChildIter<'a> {
    items: Ref<'a, [crate::NodeId]>,
    idx: usize,
}
impl<'a> RefCellChildIter<'a> {
    fn new(items: Ref<'a, [crate::NodeId]>) -> RefCellChildIter<'a> {
        RefCellChildIter { items, idx: 0 }
    }
}

impl Iterator for RefCellChildIter<'_> {
    type Item = NodeId;
    fn next(&mut self) -> Option<Self::Item> {
        self.items.get(self.idx).map(|id| {
            self.idx += 1;
            taffy_node_id(*id)
        })
    }
}
