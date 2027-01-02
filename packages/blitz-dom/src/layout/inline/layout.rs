use blitz_traits::node_id::NodeId;
use parley::{AlignmentOptions, BreakReason, IndentOptions};
use smallvec::SmallVec;
use style::values::specified::box_::{DisplayInside, DisplayOutside};
use style::values::{
    computed::{BaselineSource, CSSPixelLength, Contain},
    generics::text::GenericTextIndent,
};
use stylo_taffy::CopyStyleGetters;
use taffy::{
    AvailableSpace, AxisStaticPosition, BlockContainerStyle, BlockContext, BlockFormattingContext,
    BoxSizing, CollapsibleMarginSet, CompactLength, CoreStyle, Direction, KeywordLimits,
    LayoutInput, LayoutOutput, LayoutPartialTree as _, MaybeMath as _, MaybeResolve as _,
    OofCandidate, OofCandidates, OofItemStyle, OofPositioningArea, Overflow, Point, RequestedAxis,
    RequestedBaselines, ResolveOrZero as _, RunMode, Size, SizingMode, own_limits,
};

#[cfg(feature = "floats")]
use parley::{BreakLines, BreakerState, LineBreakData, YieldData};
#[cfg(feature = "floats")]
use taffy::{BlockItemStyle as _, Clear, ContentSlot, Float, FloatInsets};

use stylo_taffy::StyleFlags;

use super::fragments::InlineBoxEdges;
#[cfg(feature = "floats")]
use super::fragments::padded_fragments;
use crate::layout::LayoutPassState;
use crate::layout::resolve_calc_value;
use crate::node::{InlineEdge, InlineLayoutBoxKind, ListItemLayout};
#[cfg(feature = "floats")]
use crate::node::{TextBrush, TextLayout};
use crate::text::parley::stylo_to_parley;

// §3.8. Break a scratch layout at every opportunity, then join the fragments
// on either side of images. Keep interior spaces, but not the final hanging
// advance. Never change line breaking in the layout used for paint.
fn image_minimum(nodes: &crate::NodeTree, text: &crate::node::TextLayout) -> Option<f32> {
    let images: SmallVec<[usize; 4]> = text
        .layout
        .inline_boxes()
        .filter_map(|b| {
            let node = nodes.get(NodeId::from_u64(b.id))?;
            (node.element_data().is_some_and(|e| {
                e.name.ns == markup5ever::ns!(html)
                    && e.name.local == markup5ever::local_name!("img")
            }) && node.is_replaced_element()
                && node.display_style()?.outside() == DisplayOutside::Inline)
                .then_some(b.index)
        })
        .collect();
    if images.is_empty() {
        return None;
    }
    let mut probe = text.layout.clone();
    probe.break_all_lines(Some(0.));
    let mut largest = 0f32;
    let mut fragment = None;
    for line in probe.lines() {
        let m = line.metrics();
        let width = fragment.unwrap_or(m.indent) + m.advance;
        let end = line.text_range().end;
        let touches_image = images.binary_search(&end).is_ok()
            || end
                .checked_sub(parley_web::INLINE_BOX_CHAR.len_utf8())
                .is_some_and(|i| images.binary_search(&i).is_ok());
        let explicit = || {
            // A break after white space belongs to the space, not the image.
            text.text[..end].ends_with([' ', '\t', '\u{3000}', '\u{200b}'])
                || text.text[end..].starts_with('\u{200b}')
                || text.offset_map.empty_nodes_at(end).any(|node| {
                    nodes[NodeId::from_u64(node)]
                        .data
                        .is_element_with_tag_name(&markup5ever::local_name!("wbr"))
                })
        };
        let join = match line.break_reason() {
            BreakReason::Regular => touches_image && !explicit(),
            BreakReason::Emergency => {
                touches_image
                    || !parley::layout::Cluster::from_byte_index(&probe, end)
                        .and_then(|cluster| nodes[cluster.style().brush.id].primary_styles())
                        .is_some_and(|style| {
                            stylo_to_parley::overflow_wrap(&style) == parley::OverflowWrap::Anywhere
                        })
            }
            _ => false,
        };
        if join {
            fragment = Some(width);
        } else {
            largest = largest.max(width - m.hanging_advance);
            fragment = None;
        }
    }
    Some(largest)
}

/// Subtract a child's margins from the definite axes of the available space it is laid out in.
/// Taffy's convention is that the parent subtracts a child's margins from the available space
/// before passing it to the child, and that the child does not subtract them again.
fn subtract_margins(mut child_inputs: LayoutInput, margin: taffy::Rect<f32>) -> LayoutInput {
    child_inputs.available_space = child_inputs
        .available_space
        .maybe_sub(margin.sum_axes())
        .maybe_max(Size::ZERO);
    child_inputs
}

/// The offset of a relatively positioned box from its place in the flow (CSS2 §9.4.3). It is zero
/// for static and sticky boxes, as their insets read as `auto`. Percentages are of
/// `container_size`, the content box of the containing block, and are `auto` if that is unknown.
fn relative_offset(
    style: &impl CoreStyle,
    container_size: Size<Option<f32>>,
    container_direction: Direction,
) -> Point<f32> {
    let inset = style.inset();
    let left = inset
        .left
        .maybe_resolve(container_size.width, resolve_calc_value);
    let right = inset
        .right
        .maybe_resolve(container_size.width, resolve_calc_value)
        .map(|x| -x);
    let top = inset
        .top
        .maybe_resolve(container_size.height, resolve_calc_value);
    let bottom = inset
        .bottom
        .maybe_resolve(container_size.height, resolve_calc_value)
        .map(|y| -y);
    let x = if container_direction == Direction::Rtl {
        right.or(left)
    } else {
        left.or(right)
    };
    Point {
        x: x.unwrap_or(0.0),
        y: top.or(bottom).unwrap_or(0.0),
    }
}

/// The scrollable overflow that a float adds to that of its container: its border box and the
/// overflow which it does not clip or contain, relative to the border box of the container
/// (css-overflow-3 §2.2). Taffy does the same for the floats of block layout.
#[cfg(feature = "floats")]
fn float_overflow_contribution(
    layout: &taffy::Layout,
    overflow: Point<Overflow>,
    contain: taffy::Contain,
) -> taffy::Rect<f32> {
    let content = layout.scrollable_overflow_rect.rect();
    let mut rect = taffy::Rect {
        left: 0.0,
        right: layout.size.width,
        top: 0.0,
        bottom: layout.size.height,
    };
    // `visible` computes to `auto` if the other axis scrolls
    if !contain.contains_scrollable_overflow() {
        if overflow.x == Overflow::Visible {
            rect.left = rect.left.min(layout.border.left + content.left);
            rect.right = rect.right.max(layout.border.left + content.right);
        }
        if overflow.y == Overflow::Visible {
            rect.top = rect.top.min(layout.border.top + content.top);
            rect.bottom = rect.bottom.max(layout.border.top + content.bottom);
        }
    }
    if rect.right <= 0.0 || rect.bottom <= 0.0 {
        return taffy::Rect::zero();
    }
    taffy::Rect {
        left: rect.left + layout.location.x,
        right: rect.right + layout.location.x,
        top: rect.top + layout.location.y,
        bottom: rect.bottom + layout.location.y,
    }
}

/// Layout inputs for a float in an inline formatting context, from `child_inputs`, those of the
/// pass: sized in the containing block's inline room less its margins, with any sizing keyword on
/// its size style resolved, and otherwise as tall as it needs.
#[cfg(feature = "floats")]
fn float_box_inputs(
    size_style: Size<taffy::Dimension>,
    margin: taffy::Rect<f32>,
    child_inputs: LayoutInput,
) -> LayoutInput {
    let mut inputs = inline_box_inputs(size_style.width, margin, child_inputs);
    inputs.available_space.height = AvailableSpace::MaxContent;
    if size_style.height.is_stretch() {
        inputs.known_dimensions.height = child_inputs
            .parent_size
            .height
            .map(|height| (height - margin.vertical_axis_sum()).max(0.0));
    }
    inputs
}

/// Layout inputs for an atomic inline box, with any sizing keyword on its `width` style
/// (`min-content`, `max-content`, `fit-content`, `fit-content(...)`, `stretch`) resolved
/// into the available space or known width the box is measured with.
fn inline_box_inputs(
    width_style: taffy::Dimension,
    margin: taffy::Rect<f32>,
    child_inputs: LayoutInput,
) -> LayoutInput {
    let mut inputs = subtract_margins(child_inputs, margin);
    let stretch_width = inputs.available_space.width.into_option();
    let percent_basis = child_inputs.parent_size.width;

    match width_style.tag() {
        CompactLength::MIN_CONTENT_TAG => inputs.available_space.width = AvailableSpace::MinContent,
        CompactLength::MAX_CONTENT_TAG => inputs.available_space.width = AvailableSpace::MaxContent,
        CompactLength::FIT_CONTENT_PX_TAG => {
            inputs.available_space.width = AvailableSpace::Definite(width_style.value())
        }
        CompactLength::FIT_CONTENT_PERCENT_TAG => {
            if let Some(basis) = percent_basis {
                inputs.available_space.width =
                    AvailableSpace::Definite(basis * width_style.value());
            }
        }
        CompactLength::FIT_CONTENT_KEYWORD_TAG => {
            if let Some(width) = stretch_width {
                inputs.available_space.width = AvailableSpace::Definite(width);
            }
        }
        _ if width_style.is_fit_content_calc() => {
            if let Some(basis) = percent_basis {
                inputs.available_space.width =
                    AvailableSpace::Definite(resolve_calc_value(width_style.calc_value(), basis));
            }
        }
        CompactLength::STRETCH_TAG => {
            if let Some(width) = stretch_width {
                inputs.known_dimensions.width = Some(width);
                inputs.available_space.width = AvailableSpace::Definite(width);
            }
        }
        _ => {}
    }
    inputs
}

/// Inline-box metrics saved across a horizontal `ComputeSize` pass so the fast
/// path can restore them without cloning the full `parley::Layout`.
#[derive(Clone, Copy)]
struct InlineBoxMetrics {
    width: f32,
    height: f32,
    baseline: Option<f32>,
}

/// A float met mid-line, laid out but not yet placed in the block formatting context
#[cfg(feature = "floats")]
struct PendingFloat {
    node_id: NodeId,
    /// The index of the float within the floats of the inline content
    index: usize,
    output: LayoutOutput,
    margin: taffy::Rect<f32>,
    direction: taffy::FloatDirection,
    clear: Clear,
    /// How far `position: relative` moves the float once it is placed
    offset: Point<f32>,
}

/// Tolerance (in CSS px) for content fitting into a slot
#[cfg(feature = "floats")]
const FIT_TOLERANCE: f32 = 0.001;

/// The advance that a line in `slot` can have (in device px)
#[cfg(feature = "floats")]
fn slot_advance(state: &BreakerState, slot: &ContentSlot, scale: f32, slack: f32) -> f32 {
    // With huge insets, f32 rounding can make the slot slightly wider than the layout
    (slot.width * scale + slack).min(state.layout_max_advance())
}

/// Lay out the next line into `slot` (content-box relative, in CSS px)
#[cfg(feature = "floats")]
fn set_line_slot(state: &mut BreakerState, slot: &ContentSlot, scale: f32, slack: f32) {
    state.set_line_max_advance(slot_advance(state, slot, scale, slack));
    state.set_line_x(slot.x * scale);
    state.set_line_y((slot.y * scale) as f64);
}

/// The start of the line that is being broken, to lay the line out again
#[cfg(feature = "floats")]
struct LineStart {
    state: BreakerState,
    slot: ContentSlot,
    /// The index of the next float
    first_float: usize,
    /// The floats before the first one that was placed beside content of the line, and the number of
    /// out-of-flow candidates then
    before_floats: Option<(taffy::SavedFloats, usize)>,
    /// How far the content reaches before a break from which on floats move on with the content around
    /// them, and the index of the first of these
    end: Option<(f32, usize)>,
}

#[cfg(feature = "floats")]
impl LineStart {
    /// Make the line end at the known break once no more floats precede that
    fn limit_line(&self, state: &mut BreakerState, next_float: usize) {
        if let Some((advance, _)) = self.end.filter(|(_, first)| next_float >= *first) {
            state.set_line_max_advance(advance);
        }
    }
}

/// How a just-broken line doesn't fit the slot it was laid out into
#[cfg(feature = "floats")]
struct LineMisfit {
    line_height: f32,
    /// Whether it is too wide, and not just too tall
    is_too_wide: bool,
}

/// Whether and how a just-broken line doesn't fit its slot (CSS 2.1 §9.5): a line taller than its slot is
/// retried in the slot narrowed by the floats beside its full height, and a line whose content
/// overflows its slot is moved down to the next slot (or below the floats if there is none). Like
/// browsers, content that can't wrap (`text-wrap-mode: nowrap`) is left to overflow its slot
/// instead of being moved down.
#[cfg(feature = "floats")]
fn line_misfit(
    block_ctx: &BlockContext,
    slot: &ContentSlot,
    line: &LineBreakData,
    wraps: bool,
    scale: f32,
) -> Option<LineMisfit> {
    slot.segment_id?;
    let line_y = (line.line_y_start / scale as f64) as f32;
    let line_height = ((line.line_y_end - line.line_y_start) / scale as f64) as f32;
    let advance = (line.metrics.advance - line.metrics.hanging_advance) / scale;

    // A slot beside a float wider than the container has a negative width, which content
    // with no advance still fits in
    if wraps && advance > slot.width.max(0.0) + FIT_TOLERANCE {
        return Some(LineMisfit {
            line_height,
            is_too_wide: true,
        });
    }

    if line_height <= slot.height {
        return None;
    }
    let narrowed_slot = block_ctx.find_content_slot(line_y, line_height, Clear::None, None);
    let narrowed = narrowed_slot.x > slot.x + FIT_TOLERANCE
        || narrowed_slot.width < slot.width - FIT_TOLERANCE;
    narrowed.then_some(LineMisfit {
        line_height,
        is_too_wide: false,
    })
}

/// The negative end margins of inline boxes, by the indices of their two floated boxes: the one after the
/// margin, and the one before the text that is in one piece with it.
#[cfg(feature = "floats")]
fn negative_end_margins(text: &TextLayout) -> Vec<(usize, usize)> {
    let mut is_negative = vec![false; text.edges.len()];
    for inline_box in text.layout.inline_boxes() {
        if let Some(index) = InlineEdge::index(inline_box.id) {
            is_negative[index] = inline_box.width < 0.0;
        }
    }
    let mut unit_starts = vec![None; text.edges.len()];
    let mut margins = Vec::new();
    for (index, float) in text.layout.floated_boxes().enumerate() {
        if let Some(edge) = InlineEdge::index(float.id).filter(|&edge| is_negative[edge]) {
            match unit_starts[edge] {
                Some(start) => margins.push((index, start)),
                None => unit_starts[edge] = Some(index),
            }
        }
    }
    margins
}

/// Lays out lines whose content only fits because of a negative end margin after it. Parley finds that a
/// line is too long before it gets to that. So when a line breaks before or in the text that is in one
/// piece with such a margin, it is laid out again without a limit up to the margin, which the line
/// breaker stops at as if it were a float.
#[cfg(feature = "floats")]
struct NegativeEdges {
    /// See [`negative_end_margins`]
    margins: Vec<(usize, usize)>,
    /// The last margin that a line has been laid out again for, and how long the content from the
    /// start of the current line to it is about. A long word that is broken anywhere can have many
    /// lines before the margin, which are not all tried.
    tried: Option<usize>,
    needed: f32,
    /// The start of the line, or a margin that it has got past, and the number of floats before that
    start: BreakerState,
    first_float: usize,
    /// Whether the line has the additional room now
    has_room: bool,
    /// Whether the line has to do without it
    failed: bool,
}

#[cfg(feature = "floats")]
impl NegativeEdges {
    fn start_at(&mut self, state: &BreakerState, first_float: usize) {
        self.start.clone_from(state);
        self.first_float = first_float;
        self.has_room = false;
        self.failed = false;
    }

    /// Whether to lay out the line that has just been broken again. It has met this number of floats.
    fn retry(
        &mut self,
        breaker: &mut BreakLines<'_, TextBrush>,
        line: &LineBreakData,
        met_floats: usize,
    ) -> bool {
        if self.has_room {
            self.needed = f32::INFINITY;
            self.give_up(breaker);
            return true;
        }
        let next = self.margins.partition_point(|margin| margin.0 < met_floats);
        let is_near = self
            .margins
            .get(next)
            .is_some_and(|margin| margin.1 < met_floats)
            && (self.tried != Some(next) || self.needed <= 2.0 * self.start.line_max_advance());
        let wraps = matches!(line.reason, BreakReason::Regular | BreakReason::Emergency);
        if self.failed || !wraps || !is_near {
            self.needed -= line.metrics.advance;
            return false;
        }
        self.tried = Some(next);
        breaker.revert_to(self.start.clone());
        let state = breaker.state_mut();
        state.set_layout_max_advance(f32::MAX);
        state.set_line_max_advance(f32::MAX);
        self.has_room = true;
        true
    }

    fn give_up(&mut self, breaker: &mut BreakLines<'_, TextBrush>) {
        breaker.revert_to(self.start.clone());
        self.has_room = false;
        self.failed = true;
    }

    /// The line has got to the margin with this index, after which its content is `advance` long.
    /// Returns whether it goes on from there.
    fn pass(
        &mut self,
        breaker: &mut BreakLines<'_, TextBrush>,
        index: usize,
        advance: f32,
        is_last_in_place: bool,
    ) -> bool {
        let max_advance = self.start.line_max_advance();
        if advance <= max_advance {
            let layout_max_advance = self.start.layout_max_advance();
            let state = breaker.state_mut();
            state.set_layout_max_advance(layout_max_advance);
            state.set_line_max_advance(max_advance);
            self.start_at(state, index + 1);
        } else if self.has_room && is_last_in_place {
            self.needed = advance;
            self.give_up(breaker);
            return false;
        }
        true
    }
}

impl LayoutPassState<'_> {
    /// Place a float laid out by inline layout at or below `min_y` (content-box relative)
    #[cfg(feature = "floats")]
    fn place_inline_float(
        &mut self,
        block_ctx: &mut BlockContext,
        float: PendingFloat,
        min_y: f32,
        container_pb: taffy::Rect<f32>,
        oof_candidates: &mut OofCandidates,
        perform_layout: bool,
    ) {
        let PendingFloat {
            node_id,
            index: _,
            mut output,
            margin,
            direction,
            clear,
            offset,
        } = float;

        // Note: `pos` is content-box relative
        let pos = block_ctx.place_floated_box(
            crate::taffy_node_id(node_id).into(),
            output.size + margin.sum_axes(),
            min_y,
            direction,
            clear,
            false,
        );

        if perform_layout {
            let location = taffy::Point {
                x: pos.x + margin.left + container_pb.left + offset.x,
                y: pos.y + margin.top + container_pb.top + offset.y,
            };
            let layout = self.nodes[node_id].unrounded_layout_mut();
            layout.size = output.size;
            layout.scrollable_overflow_rect = output.scrollable_overflow_rect;
            layout.location = location;
            layout.margin = margin;

            // Translate anchors from item-relative to container-relative
            // coordinates and collect candidates bubbled from the float's subtree
            if !output.oof_candidates.is_empty() {
                output.oof_candidates.translate(location);
                oof_candidates.append(&mut output.oof_candidates);
            }
        }
    }

    pub(crate) fn compute_inline_layout(
        &mut self,
        node_id: NodeId,
        inputs: taffy::tree::LayoutInput,
        block_ctx: Option<&mut BlockContext<'_>>,
    ) -> taffy::LayoutOutput {
        let LayoutInput {
            known_dimensions,
            parent_size,
            run_mode,
            ..
        } = inputs;
        let mut style = self.nodes[node_id].layout_style();
        self.apply_quirks_floor(node_id, &mut style);

        // Pull these out earlier to avoid borrowing issues
        let is_scroll_container =
            style.overflow().x.is_scroll_container() || style.overflow().y.is_scroll_container();
        let padding = style
            .padding()
            .resolve_or_zero(parent_size.width, resolve_calc_value);
        let border = style
            .border()
            .resolve_or_zero(parent_size.width, resolve_calc_value);
        let padding_border_size = (padding + border).sum_axes();
        let box_sizing_adjustment = if style.box_sizing() == BoxSizing::ContentBox {
            padding_border_size
        } else {
            Size::ZERO
        };

        // Resolve node's preferred/min/max sizes (width/heights) against the available space (percentages resolve to pixel values)
        // For ContentSize mode, we pretend that the node has no size styles as these should be ignored.
        let (clamped_style_size, min_size, max_size, _aspect_ratio) = match inputs.sizing_mode {
            SizingMode::ContentSize => {
                let node_size = known_dimensions;
                let node_min_size = Size::NONE;
                let node_max_size = Size::NONE;
                (node_size, node_min_size, node_max_size, None)
            }
            SizingMode::InherentSize | SizingMode::KeywordLimited => {
                let aspect_ratio = style.aspect_ratio();
                let specified_size = style.size().maybe_resolve(parent_size, resolve_calc_value);
                let style_size = specified_size
                    .maybe_apply_aspect_ratio(aspect_ratio)
                    .maybe_add(box_sizing_adjustment);
                let style_min_size = style
                    .min_size()
                    .maybe_resolve(parent_size, resolve_calc_value);
                let style_min_size =
                    taffy::transfer_limit(style_min_size, aspect_ratio, specified_size)
                        .maybe_add(box_sizing_adjustment);
                let style_max_size = style
                    .max_size()
                    .maybe_resolve(parent_size, resolve_calc_value)
                    .maybe_add(box_sizing_adjustment);

                if inputs.sizing_mode == SizingMode::KeywordLimited {
                    let (min_size, max_size) = own_limits(
                        inputs.sizing_mode,
                        known_dimensions,
                        &style,
                        style_min_size,
                        style_max_size,
                    );
                    // A known height is not one that the ratio gives
                    let aspect_ratio = aspect_ratio.filter(|_| known_dimensions.height.is_none());
                    (known_dimensions, min_size, max_size, aspect_ratio)
                } else {
                    let node_size =
                        known_dimensions.or(style_size.maybe_clamp(style_min_size, style_max_size));
                    (node_size, style_min_size, style_max_size, aspect_ratio)
                }
            }
        };

        // If both min and max in a given axis are set and max <= min then this determines the size in that axis
        let min_max_definite_size = min_size.zip_map(max_size, |min, max| match (min, max) {
            (Some(min), Some(max)) if max <= min => Some(min),
            _ => None,
        });

        let styled_based_known_dimensions = known_dimensions
            .or(min_max_definite_size)
            .or(clamped_style_size)
            .maybe_max(padding_border_size);

        // Short-circuit layout if the container's size is fully determined by the container's size and the run mode
        // is ComputeSize (and thus the container's size is all that we're interested in). Its floats also count
        // for the height of the formatting context around it.
        #[cfg(feature = "floats")]
        let has_outer_floats = block_ctx.is_some()
            && !is_scroll_container
            && inputs.axis != RequestedAxis::Horizontal
            && self.nodes[node_id]
                .element_data()
                .and_then(|element| element.inline_layout_data.as_ref())
                .is_some_and(|inline| inline.floats().next().is_some());
        #[cfg(not(feature = "floats"))]
        let has_outer_floats = false;
        if run_mode == RunMode::ComputeSize
            && inputs.requested_baselines.is_empty()
            && !has_outer_floats
        {
            if let Size {
                width: Some(width),
                height: Some(height),
            } = styled_based_known_dimensions
            {
                return LayoutOutput::from_outer_size(Size { width, height });
            }
        }

        // Only two kinds of inline contexts need quirks during measurement.
        // Dispatch once, leaving the normal inner loop free of quirk checks.
        let layout = if style
            .flags
            .intersects(StyleFlags::SPAN_PERCENT_EDGES | StyleFlags::CELL_IMAGE_MINIMUM)
        {
            Self::compute_inline_layout_inner::<true>
        } else {
            Self::compute_inline_layout_inner::<false>
        };
        drop(style);
        // Unwrap the block formatting context if one was passed, or else create a new one
        match block_ctx {
            Some(inherited_bfc) if !is_scroll_container => layout(
                self,
                node_id,
                LayoutInput {
                    known_dimensions: styled_based_known_dimensions,
                    ..inputs
                },
                inherited_bfc,
            ),
            _ => {
                let mut root_bfc = BlockFormattingContext::new();
                let mut root_ctx = root_bfc.root_block_context();
                layout(
                    self,
                    node_id,
                    LayoutInput {
                        known_dimensions: styled_based_known_dimensions,
                        ..inputs
                    },
                    &mut root_ctx,
                )
            }
        }
    }

    /// The out-of-flow positions for which an inline span between the inline box `box_id` and its
    /// inline root `root_id` is a containing block (as `SPAN_*_CB` flags)
    fn inline_span_cb_flags(&self, root_id: NodeId, box_id: NodeId) -> StyleFlags {
        let root = &self.nodes[root_id];
        // The spans of an anonymous inline root are descendants of its parent
        let root_parent = root.is_anonymous().then_some(root.parent).flatten();

        let mut flags = StyleFlags::empty();
        let mut current = self.nodes[box_id].parent;
        while let Some(id) = current {
            if id == root_id || Some(id) == root_parent {
                return flags;
            }
            let ancestor = &self.nodes[id];
            if let Some(style) = ancestor.primary_styles() {
                let display = style.clone_display();
                if display.outside() == DisplayOutside::Inline
                    && display.inside() == DisplayInside::Flow
                {
                    let claims = stylo_taffy::convert::inline_containing_block_claims(&style);
                    if claims.absolute {
                        flags |= StyleFlags::SPAN_ABSOLUTE_CB;
                    }
                    if claims.fixed {
                        flags |= StyleFlags::SPAN_FIXED_CB;
                    }
                }
            }
            current = ancestor.parent;
        }
        StyleFlags::empty()
    }

    fn has_percentage_margin(&self, box_id: u64) -> bool {
        let margin = self
            .child_layout_style(&self.nodes[NodeId::from_u64(box_id)])
            .margin();
        [margin.left, margin.right, margin.top, margin.bottom]
            .iter()
            .any(|side| side.into_raw().uses_percentage())
    }

    /// Whether the margins or the size of an atomic inline or a float depend on the width of the
    /// container in a way that does not count for that width
    fn depends_on_container_width(&self, box_id: u64) -> bool {
        let node = &self.nodes[NodeId::from_u64(box_id)];
        let style = self.child_layout_style(node);
        self.has_percentage_margin(box_id)
            || (node.table_context()).is_some_and(|table| table.has_hidden_columns())
            || (KeywordLimits::applies_to(&style)
                && (style.min_size().width.is_stretch() || style.max_size().width.is_stretch()))
    }

    /// The inputs to measure an atomic inline or a float with, for its part in the intrinsic width
    /// of the container. If its margins or its size depend on that width then it is laid out again with other
    /// inputs, so only its width is measured: two layouts per level take exponential time.
    fn intrinsic_width_inputs(&self, box_id: u64, child_inputs: LayoutInput) -> LayoutInput {
        if !self.depends_on_container_width(box_id) {
            return child_inputs;
        }
        LayoutInput {
            run_mode: RunMode::ComputeSize,
            axis: RequestedAxis::Horizontal,
            ..child_inputs
        }
    }

    /// `inputs`, which are for an atomic inline or a float, with its size limited by the sizing
    /// keywords in its `min-width`, `max-width`, `min-height` and `max-height`. `child_inputs`
    /// are those of the pass, and `container_width` is the width of the container if that has been
    /// computed.
    fn keyword_limited_inputs(
        &mut self,
        box_id: u64,
        margin: taffy::Rect<f32>,
        container_width: Option<f32>,
        child_inputs: &LayoutInput,
        mut inputs: LayoutInput,
    ) -> LayoutInput {
        let style = self.child_layout_style(&self.nodes[NodeId::from_u64(box_id)]);
        // Tables limit their own width
        if taffy::BlockItemStyle::is_table(&style) {
            return inputs;
        }
        let limits = KeywordLimits::new(&style, inputs.parent_size, resolve_calc_value);
        drop(style);
        if let Some(limits) = limits {
            let container_size = Size {
                width: container_width,
                height: child_inputs.parent_size.height,
            };
            let stretch_size = container_size
                .maybe_sub(margin.sum_axes())
                .maybe_max(Size::ZERO);
            let fit_space = subtract_margins(*child_inputs, margin)
                .available_space
                .width;
            limits.apply(
                self,
                &mut inputs,
                fit_space,
                stretch_size,
                |state, inputs| state.compute_child_layout(taffy::NodeId::from(box_id), inputs),
            );
        }
        inputs
    }

    fn edge_width(&self, edge: &InlineEdge, container_width: Option<f32>) -> f32 {
        InlineBoxEdges::new(&self.nodes[edge.node_id], container_width).width(edge.is_left)
    }

    /// Lay out an atomic inline and set the space it takes on its line. `margin_basis` is what
    /// its percentage margins are fractions of.
    fn measure_inline_box(
        &mut self,
        ibox: &mut parley::InlineBox,
        margin_basis: Option<f32>,
        child_inputs: LayoutInput,
        scale: f32,
    ) {
        let style = self.child_layout_style(&self.nodes[NodeId::from_u64(ibox.id)]);
        let margin = style
            .margin()
            .resolve_or_zero(margin_basis, resolve_calc_value);

        // `baseline-source: auto` selects the last baseline for inline-blocks and the first
        // for other atomic inlines. A block-axis scroll-container inline-block (except buttons)
        // instead uses its bottom margin edge, but only with `auto` (css-align-3 §9.1).
        // `overflow: clip` is not a scroll container. Exported scroll-container baselines
        // are clamped to the border box.
        // A layout-contained box is treated as having no baseline (css-contain-1 §3.3).
        let overflow = style.overflow();
        let box_style = style.style.get_box();
        let is_flow = matches!(
            style.effective_display().inside(),
            DisplayInside::Flow | DisplayInside::FlowRoot
        );
        let baseline_source = box_style.slow_clone_baseline_source();
        let uses_last_baseline = match baseline_source {
            BaselineSource::Auto => is_flow,
            BaselineSource::First => false,
            BaselineSource::Last => true,
        };
        let is_scroll_container = !matches!(overflow.y, Overflow::Visible | Overflow::Clip);
        let is_block_axis_scroll_container = is_flow
            && is_scroll_container
            && !style
                .flags
                .intersects(StyleFlags::IS_BUTTON | StyleFlags::IS_BUTTON_INPUT);
        let contain_layout = box_style.slow_clone_contain().contains(Contain::LAYOUT);
        let exports_baseline = !(contain_layout
            || (baseline_source == BaselineSource::Auto && is_block_axis_scroll_container));
        // The baseline is only needed for the height of the lines
        let only_width = child_inputs.run_mode == RunMode::ComputeSize
            && child_inputs.axis == RequestedAxis::Horizontal;
        let box_inputs = inline_box_inputs(style.size().width, margin, child_inputs);
        drop(style);
        let mut box_inputs =
            self.keyword_limited_inputs(ibox.id, margin, margin_basis, &child_inputs, box_inputs);

        box_inputs.requested_baselines = if !exports_baseline || only_width {
            RequestedBaselines::NONE
        } else if uses_last_baseline {
            RequestedBaselines::LAST
        } else {
            RequestedBaselines::FIRST
        };
        let output = self.compute_child_layout(taffy::NodeId::from(ibox.id), box_inputs);
        ibox.width = (margin.left + margin.right + output.size.width) * scale;
        ibox.baseline = if exports_baseline {
            let baseline = output.baselines.get(uses_last_baseline);
            baseline.map(|baseline| {
                let baseline = if is_scroll_container {
                    baseline.clamp(0.0, output.size.height)
                } else {
                    baseline
                };
                (margin.top + baseline) * scale
            })
        } else {
            None
        };
        // Vertical margins adjust the space the box reserves in the line. A box with a
        // baseline splits that space into ascent (`margin.top + baseline`) and descent
        // (`margin.bottom + height - baseline`), either of which may be negative. A box
        // without a baseline sits on the baseline and cannot reserve negative space.
        // Kept finite: huge author lengths can sum to infinity, which is taller than
        // the line breaker's `f32::MAX` height limit, and it then yields
        // `MaxHeightExceeded` for this box forever without advancing.
        let margin_box_height = margin.top + margin.bottom + output.size.height;
        ibox.height = if ibox.baseline.is_some() {
            (margin_box_height * scale).min(f32::MAX)
        } else {
            (margin_box_height.max(0.0) * scale).min(f32::MAX)
        };
    }

    fn compute_inline_layout_inner<const QUIRKS: bool>(
        &mut self,
        node_id: NodeId,
        inputs: taffy::tree::LayoutInput,
        block_ctx: &mut BlockContext<'_>,
    ) -> taffy::LayoutOutput {
        let LayoutInput {
            known_dimensions,
            parent_size,
            available_space,
            sizing_mode,
            ..
        } = inputs;

        // Take inline layout to satisfy borrow checker
        let mut inline_layout = self.nodes[node_id]
            .data
            .downcast_element_mut()
            .unwrap()
            .take_inline_layout()
            .unwrap();
        let scale = inline_layout.layout.scale();

        let mut style = self.nodes[node_id].layout_style();
        self.apply_quirks_floor(node_id, &mut style);

        // Note: both horizontal and vertical percentage padding/borders are resolved against the container's inline size (i.e. width).
        // This is not a bug, but is how CSS is specified (see: https://developer.mozilla.org/en-US/docs/Web/CSS/padding#values)
        let padding = style
            .padding()
            .resolve_or_zero(parent_size.width, resolve_calc_value);
        let border = style
            .border()
            .resolve_or_zero(parent_size.width, resolve_calc_value);
        let container_pb = padding + border;
        let pb_sum = container_pb.sum_axes();
        let box_sizing_adjustment = if style.box_sizing() == BoxSizing::ContentBox {
            pb_sum
        } else {
            Size::ZERO
        };

        // Scrollbar gutters are reserved when the `overflow` property is set to `Overflow::Scroll`.
        // However, the axis are switched (transposed) because a node that scrolls vertically needs
        // *horizontal* space to be reserved for a scrollbar
        let scrollbar_gutter = style.overflow().transpose().map(|overflow| match overflow {
            Overflow::Scroll => style.scrollbar_width(),
            _ => 0.0,
        });
        // TODO: make side configurable based on the `direction` property
        let mut content_box_inset = container_pb;
        content_box_inset.right += scrollbar_gutter.x;
        content_box_inset.bottom += scrollbar_gutter.y;

        let has_styles_preventing_being_collapsed_through = !style.is_block()
            || style.overflow().x.is_scroll_container()
            || style.overflow().y.is_scroll_container()
            || style.position().is_out_of_flow()
            || padding.top > 0.0
            || padding.bottom > 0.0
            || border.top > 0.0
            || border.bottom > 0.0;
        // || matches!(node_size.height, Some(h) if h > 0.0)
        // || matches!(node_min_size.height, Some(h) if h > 0.0)
        // || !inline_layout.text.is_empty();
        // || inline_layout.layout.inline_boxes().len() > 0;

        // Resolve node's preferred/min/max sizes (width/heights) against the available space (percentages resolve to pixel values)
        // For ContentSize mode, we pretend that the node has no size styles as these should be ignored.
        let (node_size, node_min_size, node_max_size, aspect_ratio) = match sizing_mode {
            SizingMode::ContentSize => {
                let node_size = known_dimensions;
                let node_min_size = Size::NONE;
                let node_max_size = Size::NONE;
                (node_size, node_min_size, node_max_size, None)
            }
            SizingMode::InherentSize | SizingMode::KeywordLimited => {
                let aspect_ratio = style.aspect_ratio();
                let specified_size = style.size().maybe_resolve(parent_size, resolve_calc_value);
                let style_size = specified_size
                    .maybe_apply_aspect_ratio(aspect_ratio)
                    .maybe_add(box_sizing_adjustment);
                let style_min_size = style
                    .min_size()
                    .maybe_resolve(parent_size, resolve_calc_value);
                let style_min_size =
                    taffy::transfer_limit(style_min_size, aspect_ratio, specified_size)
                        .maybe_add(box_sizing_adjustment);
                let style_max_size = style
                    .max_size()
                    .maybe_resolve(parent_size, resolve_calc_value)
                    .maybe_add(box_sizing_adjustment);

                if sizing_mode == SizingMode::KeywordLimited {
                    let (min_size, max_size) = own_limits(
                        sizing_mode,
                        known_dimensions,
                        &style,
                        style_min_size,
                        style_max_size,
                    );
                    // A known height is not one that the ratio gives
                    let aspect_ratio = aspect_ratio.filter(|_| known_dimensions.height.is_none());
                    (known_dimensions, min_size, max_size, aspect_ratio)
                } else {
                    let node_size =
                        known_dimensions.or(style_size.maybe_clamp(style_min_size, style_max_size));
                    (node_size, style_min_size, style_max_size, aspect_ratio)
                }
            }
        };

        // The basis for the percentage heights of the content. The height that keyword limits give the
        // box is only one if it does not come from the content. Otherwise the specified height is.
        let percentage_height = if sizing_mode == SizingMode::KeywordLimited {
            let height = known_dimensions
                .height
                .filter(|_| inputs.known_dimensions_are_definite.height)
                .or(style
                    .size()
                    .height
                    .maybe_resolve(parent_size.height, resolve_calc_value)
                    .maybe_add(box_sizing_adjustment.height));
            height.map(|height| (height - content_box_inset.vertical_axis_sum()).max(0.0))
        } else {
            None
        };

        let suppresses_baseline = style.contain().suppresses_baseline();
        let overflow = style.overflow();
        let is_scroll_container =
            overflow.x.is_scroll_container() || overflow.y.is_scroll_container();
        drop(style);

        let marker_line = (self.nodes[node_id].list_item()).and_then(ListItemLayout::outside_line);

        // Empty content still contributes the box's preferred and minimum sizes.
        if !has_styles_preventing_being_collapsed_through
            && node_size == Size::NONE
            && node_min_size == Size::NONE
            && aspect_ratio.is_none()
            && inline_layout.text.is_empty()
            && inline_layout.boxes.is_empty()
            && marker_line.is_none()
            && (!QUIRKS
                || !inline_layout
                    .span_cb_flags
                    .contains(StyleFlags::SPAN_PERCENT_EDGES))
        {
            // Put layout back
            self.nodes[node_id]
                .data
                .downcast_element_mut()
                .unwrap()
                .inline_layout_data = Some(inline_layout);
            return LayoutOutput::from_outer_size(
                Size::ZERO.maybe_max(container_pb.sum_axes().map(Some)),
            );
        }

        // Compute available space
        let available_space = Size {
            width: known_dimensions
                .width
                .map(AvailableSpace::from)
                .unwrap_or(available_space.width)
                .maybe_set(known_dimensions.width)
                .maybe_set(node_size.width)
                .map_definite_value(|size| {
                    (size.maybe_clamp(node_min_size.width, node_max_size.width)
                        - content_box_inset.horizontal_axis_sum())
                    .max(0.0)
                }),
            height: known_dimensions
                .height
                .map(AvailableSpace::from)
                .unwrap_or(available_space.height)
                .maybe_set(known_dimensions.height)
                .maybe_set(node_size.height)
                .map_definite_value(|size| {
                    (size.maybe_clamp(node_min_size.height, node_max_size.height)
                        - content_box_inset.vertical_axis_sum())
                    .max(0.0)
                }),
        };

        // Compute size of inline boxes
        let child_inputs = taffy::tree::LayoutInput {
            known_dimensions: Size::NONE,
            available_space,
            sizing_mode: SizingMode::InherentSize,
            requested_baselines: RequestedBaselines::NONE,
            parent_size: Size {
                width: available_space.width.into_option(),
                // Anonymous blocks do not establish the containing block for percentages.
                height: if self.nodes[node_id].is_anonymous() {
                    parent_size.height
                } else if sizing_mode == SizingMode::KeywordLimited {
                    percentage_height
                } else {
                    available_space.height.into_option()
                },
            },
            // Atomic inlines (e.g. inline-block) establish independent formatting
            // contexts: their margins never collapse with their children's margins.
            vertical_margins_are_collapsible: taffy::Line::FALSE,
            ..inputs
        };

        let perform_layout = inputs.run_mode == RunMode::PerformLayout;
        let horizontal_measure = !perform_layout && inputs.axis == RequestedAxis::Horizontal;

        // Update inline boxes
        let inline_box_count = inline_layout.layout.inline_boxes().len();

        // Measure passes must not leave measure-time state (inline box sizes, line breaks)
        // in the persistent inline layout: painting uses that state, and a cache hit on a
        // later full layout pass would not recompute it. Horizontal measures don't break
        // lines, so they only need to save and restore inline-box metrics; vertical/both
        // measures snapshot the full layout. Before the first layout pass there are no
        // lines to preserve.
        let needs_restore = !perform_layout && !inline_layout.layout.is_empty();
        let saved_layout =
            (needs_restore && !horizontal_measure).then(|| inline_layout.layout.clone());
        let saved_inline_boxes: SmallVec<[InlineBoxMetrics; 4]> =
            if needs_restore && horizontal_measure && inline_box_count > 0 {
                inline_layout
                    .layout
                    .inline_boxes()
                    .map(|ibox| InlineBoxMetrics {
                        width: ibox.width,
                        height: ibox.height,
                        baseline: ibox.baseline,
                    })
                    .collect()
            } else {
                SmallVec::new()
            };
        // Percentage margins count as zero in intrinsic widths (css-sizing-3 §5.2.1).
        for index in 0..inline_box_count {
            inline_layout.layout.edit_inline_box(index, |ibox| {
                if let Some(edge) = InlineEdge::index(ibox.id).map(|i| inline_layout.edges[i]) {
                    ibox.width = self.edge_width(&edge, None) * scale;
                    return;
                }
                let box_inputs = self.intrinsic_width_inputs(ibox.id, child_inputs);
                self.measure_inline_box(ibox, None, box_inputs, scale)
            });
        }

        let text_indent = self.nodes[node_id]
            .primary_styles()
            .map(|s| s.slow_clone_text_indent())
            .unwrap_or_else(GenericTextIndent::zero);
        let indent_options = IndentOptions {
            each_line: text_indent.each_line,
            hanging: text_indent.hanging,
        };
        // Percentage indents do not contribute to intrinsic widths.
        inline_layout.layout.set_text_indent(
            text_indent.length.resolve(CSSPixelLength::new(0.0)).px() * scale,
            indent_options,
        );

        let pbw = container_pb.horizontal_components().sum();
        let width = known_dimensions
            .width
            .map(|border_box_width| border_box_width - pbw)
            .unwrap_or_else(|| {
                // TODO: Cache content widths.
                //
                // This is a little tricky as the size of the inline boxes may depend on whether we are sizing under
                // and a min-content or max-content constraint. So if we want to compute both widths in one pass then
                // we need to store both a min-content and max-content size on each box.
                let content_sizes = inline_layout.layout.calculate_content_widths();
                let mut min_content_width = content_sizes.min / scale;
                if QUIRKS
                    && available_space.width == AvailableSpace::MinContent
                    && inline_box_count > 0
                    && inline_layout
                        .span_cb_flags
                        .contains(StyleFlags::CELL_IMAGE_MINIMUM)
                    && let Some(width) = image_minimum(&self.nodes, &inline_layout)
                {
                    min_content_width = min_content_width.max(width / scale);
                }
                let max_content_width = content_sizes.max / scale;

                #[cfg(feature = "floats")]
                let float_width = match available_space.width {
                    AvailableSpace::MinContent => {
                        let mut width: f32 = 0.0;
                        for ibox in inline_layout.floats() {
                            let (size_style, margin) = {
                                let style =
                                    self.child_layout_style(&self.nodes[NodeId::from_u64(ibox.id)]);
                                (
                                    style.size(),
                                    style
                                        .margin()
                                        .resolve_or_zero(None::<f32>, resolve_calc_value),
                                )
                            };

                            let box_inputs = self.intrinsic_width_inputs(ibox.id, child_inputs);
                            let float_inputs = self.keyword_limited_inputs(
                                ibox.id,
                                margin,
                                None,
                                &box_inputs,
                                float_box_inputs(size_style, margin, box_inputs),
                            );
                            let output = self
                                .compute_child_layout(taffy::NodeId::from(ibox.id), float_inputs);
                            width = width.max(output.size.width + margin.left + margin.right);
                        }

                        width
                    }
                    // A definite available width only occurs here when shrink-to-fit sizing,
                    // which needs the max-content contribution of the floats.
                    AvailableSpace::MaxContent | AvailableSpace::Definite(_) => {
                        // When computing a max-content size the available width is effectively
                        // infinite, so floats never wrap onto a new "band" due to a lack of
                        // horizontal space. They only move below preceding floats when the `clear`
                        // property forces them to.
                        //
                        // Floats that share a band sit side-by-side and so their widths sum, whereas
                        // floats pushed onto a new band (via `clear`) stack vertically and so we
                        // take the maximum extent across bands rather than summing.
                        let mut left_band: f32 = 0.0;
                        let mut right_band: f32 = 0.0;
                        let mut width: f32 = 0.0;
                        for ibox in inline_layout.floats() {
                            let (float, clear, size_style, margin) = {
                                let style =
                                    self.child_layout_style(&self.nodes[NodeId::from_u64(ibox.id)]);
                                (
                                    style.float(),
                                    style.clear(),
                                    style.size(),
                                    style
                                        .margin()
                                        .resolve_or_zero(None::<f32>, resolve_calc_value),
                                )
                            };

                            if matches!(clear, Clear::Left | Clear::Both) {
                                left_band = 0.0;
                            }
                            if matches!(clear, Clear::Right | Clear::Both) {
                                right_band = 0.0;
                            }

                            let box_inputs = self.intrinsic_width_inputs(ibox.id, child_inputs);
                            let float_inputs = self.keyword_limited_inputs(
                                ibox.id,
                                margin,
                                None,
                                &box_inputs,
                                float_box_inputs(size_style, margin, box_inputs),
                            );
                            let output = self
                                .compute_child_layout(taffy::NodeId::from(ibox.id), float_inputs);
                            let box_width = output.size.width + margin.left + margin.right;

                            match float {
                                Float::Left => left_band += box_width,
                                Float::Right => right_band += box_width,
                                Float::None => {}
                            }
                            width = width.max(left_band + right_band);
                        }

                        width
                    }
                };

                #[cfg(not(feature = "floats"))]
                let float_width = 0.0;

                let computed_width = match available_space.width {
                    AvailableSpace::MinContent => min_content_width.max(float_width),
                    AvailableSpace::MaxContent => max_content_width + float_width,
                    AvailableSpace::Definite(limit) => limit
                        .min(max_content_width + float_width)
                        .max(min_content_width),
                };

                node_size
                    .width
                    .unwrap_or(computed_width + pbw)
                    .max(computed_width)
                    .maybe_clamp(node_min_size.width, node_max_size.width)
                    - pbw
            });

        #[cfg(not(feature = "floats"))]
        let _ = block_ctx; // Suppress unused variable warning

        // Set block context width if this is a block context root
        #[cfg(feature = "floats")]
        let is_bfc_root = block_ctx.is_bfc_root();
        #[cfg(feature = "floats")]
        if is_bfc_root {
            block_ctx.set_width(width + pbw);
        }

        // Create sub-context to account for the inline layout's padding/border
        #[cfg(feature = "floats")]
        let outer_block_ctx = block_ctx;
        #[cfg(feature = "floats")]
        let mut block_ctx = outer_block_ctx.sub_context(
            container_pb.top,
            FloatInsets::new(container_pb.left, container_pb.right),
        );
        // block_ctx.apply_content_box_inset([container_pb.left, container_pb.right]);

        if horizontal_measure {
            // Restore the pre-measure inline-box metrics and put the layout back
            for (index, saved) in saved_inline_boxes.into_iter().enumerate() {
                inline_layout.layout.edit_inline_box(index, |ibox| {
                    ibox.width = saved.width;
                    ibox.height = saved.height;
                    ibox.baseline = saved.baseline;
                });
            }
            self.nodes[node_id]
                .data
                .downcast_element_mut()
                .unwrap()
                .inline_layout_data = Some(inline_layout);

            let measured_size = inputs.known_dimensions.unwrap_or(taffy::Size {
                width,
                // Height is ignored if RequestedAxis if Horizontal
                height: 0.0,
            });

            let clamped_size = inputs
                .known_dimensions
                .or(node_size)
                .unwrap_or(measured_size + content_box_inset.sum_axes())
                .maybe_clamp(node_min_size, node_max_size)
                .maybe_max(container_pb.sum_axes().map(Some));

            return LayoutOutput::from_outer_size(clamped_size);
        }

        let container_direction = self.nodes[node_id].layout_style().direction();

        // Percentage margins on all four sides resolve against the content width (CSS2 §8.3)
        let margin_basis = Some(width.max(0.0));
        // The box then has to fit into what they leave of that width. All other boxes have been
        // measured in the space that is available to the container.
        let mut percentage_margin_inputs = child_inputs;
        percentage_margin_inputs.available_space.width = AvailableSpace::Definite(width.max(0.0));
        for index in 0..inline_box_count {
            inline_layout.layout.edit_inline_box(index, |ibox| {
                if let Some(edge) = InlineEdge::index(ibox.id).map(|i| inline_layout.edges[i]) {
                    ibox.width = self.edge_width(&edge, margin_basis) * scale;
                } else if self.depends_on_container_width(ibox.id) {
                    self.measure_inline_box(ibox, margin_basis, percentage_margin_inputs, scale);
                }
            });
        }

        // §3.3 depends on *used* padding. Only a percentage or calc can
        // require a second build once the containing width is known.
        let mut saved_text = None;
        if QUIRKS
            && inline_layout
                .span_cb_flags
                .contains(StyleFlags::SPAN_PERCENT_EDGES)
        {
            let mut rebuilt = Box::new(crate::node::TextLayout::new());
            let doc = &mut *self.doc;
            let mode = doc.quirks_mode();
            super::build::build_with_width::<true>(
                &doc.nodes,
                &mut doc.layout_ctx,
                &mut doc.font_ctx.lock().unwrap(),
                &mut doc.inline_scratch,
                &mut rebuilt,
                (scale, Some(width.max(0.)), mode, false),
                node_id,
            );
            for (index, old) in inline_layout.layout.inline_boxes().enumerate() {
                rebuilt.layout.edit_inline_box(index, |b| {
                    b.width = old.width;
                    b.height = old.height;
                    b.baseline = old.baseline;
                });
            }
            let old = std::mem::replace(&mut inline_layout, rebuilt);
            if needs_restore {
                saved_text = Some(old);
            }
        }

        let resolved_text_indent = text_indent
            .length
            .resolve(CSSPixelLength::new(width.max(0.0)))
            .px();
        inline_layout
            .layout
            .set_text_indent(resolved_text_indent * scale, indent_options);

        // Content sized to fit exactly (e.g. shrink-to-fit) can end up a few ulps wider than
        // `width`: the width goes through round trips in CSS px, and the line breaker sums
        // advances in a different order to `calculate_content_widths`. Give the line breaker a
        // few ulps of slack in that case so that the content doesn't wrap.
        let device_width = width * scale;
        let max_advance = {
            let max_content_width = inline_layout.layout.calculate_content_widths().max;
            let fit_width = device_width.max(max_content_width);
            let rounding_error = (fit_width + pbw * scale).abs() * 8.0 * f32::EPSILON;
            if (max_content_width - device_width).abs() <= rounding_error {
                fit_width + rounding_error
            } else {
                device_width
            }
        };
        #[cfg(feature = "floats")]
        let slack = max_advance - device_width;

        let (alignment, last_line_alignment) = self.nodes[node_id]
            .primary_styles()
            .map(|s| {
                (
                    stylo_to_parley::text_align(s.clone_text_align()),
                    stylo_to_parley::text_align_last(s.clone_text_align_last()),
                )
            })
            .unwrap_or((parley::layout::Alignment::Start, None));

        inline_layout.layout.set_alignment(
            alignment,
            AlignmentOptions {
                align_when_overflowing: false,
                last_line_alignment,
            },
        );

        #[cfg(not(feature = "floats"))]
        {
            inline_layout.layout.break_all_lines(Some(max_advance));
        }

        // Out-of-flow candidates bubbled up from this container and its in-flow subtree.
        // These are laid out by the out-of-flow positioning pass (`compute_oof_layout`).
        let mut oof_candidates = OofCandidates::new();

        // The bottoms of the last two line boxes (indexed by line index % 2), including any
        // space skipped to move them down past floats. Only the last counted line is read, which
        // is at most one line before the last.
        #[cfg(feature = "floats")]
        let mut line_bottoms = [0.0f64; 2];
        #[cfg(feature = "floats")]
        let mut line_count_so_far = 0usize;

        // Perform inline layout
        #[cfg(feature = "floats")]
        {
            let wraps = self.nodes[node_id].primary_styles().is_none_or(|s| {
                s.clone_text_wrap_mode() == stylo_to_parley::stylo::TextWrapMode::Wrap
            });
            let float_count = inline_layout.layout.floated_boxes().count();
            let has_edges = (inline_layout.layout.floated_boxes())
                .any(|float| InlineEdge::index(float.id).is_some());
            let negative_margins = has_edges.then(|| negative_end_margins(&inline_layout));
            let inline_edges = &inline_layout.edges;
            let is_margin: Vec<bool> = (inline_layout.layout.floated_boxes())
                .map(|float| {
                    InlineEdge::index(float.id).is_some_and(|index| {
                        inline_edges[index].text_index + InlineEdge::TEXT_LEN == float.index
                    })
                })
                .collect();
            let mut breaker = inline_layout.layout.break_lines();
            let mut line_slot = block_ctx.find_content_slot(0.0, 0.0, Clear::None, None);
            let mut has_active_floats = line_slot.segment_id.is_some();
            let mut pending_floats: Vec<PendingFloat> = Vec::new();
            // The number of floats before the current position, and how far the content reaches before the
            // last ones that have been met in the current line
            let mut met_floats = 0;
            let mut met_advance = 0.0f32;
            let state = breaker.state_mut();
            state.set_layout_max_advance(max_advance);
            set_line_slot(state, &line_slot, scale, slack);

            // The start of the current line, to lay it out again lower down (or narrower) to avoid
            // floats, or without the floats that a break before them moves on to the next line.
            // `None` if there is no float for that.
            let start_line = |state: &BreakerState, slot: ContentSlot, first_float| {
                (first_float < float_count || slot.segment_id.is_some()).then(|| LineStart {
                    state: state.clone(),
                    slot,
                    first_float,
                    before_floats: None,
                    end: None,
                })
            };
            let mut line_start = start_line(breaker.state(), line_slot, met_floats);
            let mut negative_edges = negative_margins.map(|margins| NegativeEdges {
                margins,
                tried: None,
                needed: 0.0,
                start: breaker.state().clone(),
                first_float: 0,
                has_room: false,
                failed: false,
            });

            while let Some(yield_data) = breaker.break_next() {
                match yield_data {
                    YieldData::LineBreak(line_break_data) => {
                        if let Some(edges) = &mut negative_edges
                            && edges.retry(&mut breaker, &line_break_data, met_floats)
                        {
                            met_floats = edges.first_float;
                            continue;
                        }
                        // The line can end at an opportunity before a float that has been met, which the
                        // breaker then yields again. Look ahead for the first float to come, in
                        // a line that is long enough so that nothing wraps before a repeated one.
                        // It has a limit because the line may have to be laid out many times.
                        let has_placed_float = (line_start.as_ref())
                            .is_some_and(|start| start.before_floats.is_some());
                        let mut next_float = met_floats;
                        if (has_placed_float || !pending_floats.is_empty()) && !breaker.is_done() {
                            let next_line_state = breaker.state().clone();
                            let state = breaker.state_mut();
                            let look_ahead =
                                2.0 * met_advance + max_advance.max(0.0) + 1000.0 * scale;
                            state.set_layout_max_advance(look_ahead);
                            state.set_line_max_advance(look_ahead);
                            while let Some(YieldData::FloatedBox(next)) = breaker.break_next() {
                                if InlineEdge::index(next.id).is_none() {
                                    next_float = next.index;
                                    break;
                                }
                            }
                            breaker.revert_to(next_line_state);
                        }

                        if let Some(mut start) = line_start.take() {
                            let first_pending = pending_floats
                                .first()
                                .map_or(met_floats, |float| float.index);
                            let moves_float_on = has_placed_float && next_float < first_pending;
                            let misfit = if moves_float_on {
                                // The slot was too narrow
                                None
                            } else {
                                line_misfit(&block_ctx, &line_slot, &line_break_data, wraps, scale)
                                    // Nothing changes lower down if only its own floats are beside it
                                    .filter(|misfit| {
                                        !misfit.is_too_wide || start.slot.segment_id.is_some()
                                    })
                            };
                            if moves_float_on || misfit.is_some() {
                                // Floats of this attempt will be encountered again
                                pending_floats.clear();
                                met_floats = start.first_float;
                                if let Some((floats, candidate_count)) = start.before_floats.take()
                                {
                                    block_ctx.restore_floats(floats);
                                    oof_candidates.truncate(candidate_count);
                                }
                                breaker.revert_to(start.state.clone());
                                let state = breaker.state_mut();
                                if let Some(misfit) = misfit {
                                    let y = (line_break_data.line_y_start / scale as f64) as f32;
                                    let height = misfit.line_height;
                                    let after =
                                        start.slot.segment_id.filter(|_| misfit.is_too_wide);
                                    start.slot =
                                        block_ctx.find_content_slot(y, height, Clear::None, after);
                                    if start.slot.segment_id.is_none() {
                                        start.slot = block_ctx.find_content_slot(
                                            y,
                                            height,
                                            Clear::Both,
                                            None,
                                        );
                                    }
                                    set_line_slot(state, &start.slot, scale, slack);
                                    start.state = state.clone();
                                } else {
                                    let metrics = &line_break_data.metrics;
                                    let advance =
                                        metrics.indent + metrics.advance - metrics.hanging_advance;
                                    let rounding_error = advance.abs() * 8.0 * f32::EPSILON;
                                    start.end = Some((advance + rounding_error, next_float));
                                    start.limit_line(state, met_floats);
                                }
                                line_slot = start.slot;
                                has_active_floats = line_slot.segment_id.is_some();
                                line_start = Some(start);
                                if let Some(edges) = &mut negative_edges {
                                    edges.start_at(breaker.state(), met_floats);
                                }
                                continue;
                            }
                            if start.end.is_some() {
                                // The line is aligned in all of its slot
                                let advance =
                                    slot_advance(breaker.state(), &line_slot, scale, slack);
                                breaker.set_prior_line_width(advance);
                            }
                        }
                        line_bottoms[line_count_so_far % 2] = line_break_data.line_y_end;
                        line_count_so_far += 1;
                        pending_floats.retain(|float| float.index < next_float);
                        met_floats = met_floats.min(next_float);

                        let state = breaker.state_mut();

                        if !pending_floats.is_empty() {
                            let min_y = state.line_y() as f32 / scale;
                            for float in pending_floats.drain(..) {
                                self.place_inline_float(
                                    &mut block_ctx,
                                    float,
                                    min_y,
                                    container_pb,
                                    &mut oof_candidates,
                                    perform_layout,
                                );
                            }
                            has_active_floats = true;
                        }

                        if has_active_floats {
                            let min_y = state.line_y() / scale as f64;
                            line_slot =
                                block_ctx.find_content_slot(min_y as f32, 0.0, Clear::None, None);
                            has_active_floats = line_slot.segment_id.is_some();
                            set_line_slot(state, &line_slot, scale, slack);
                        } else {
                            state.set_line_x(0.0);
                            state.set_line_max_advance(max_advance);
                        }

                        line_start = start_line(breaker.state(), line_slot, met_floats);
                        if let Some(edges) = &mut negative_edges {
                            edges.start_at(breaker.state(), met_floats);
                        }
                        met_advance = 0.0;
                        continue;
                    }
                    YieldData::MaxHeightExceeded(_data) => {
                        // TODO
                        continue;
                    }
                    YieldData::FloatedBox(box_break_data) => {
                        if let Some(edges) = &mut negative_edges {
                            if let Some(index) = InlineEdge::index(box_break_data.id) {
                                if !is_margin[box_break_data.index] {
                                    met_floats = box_break_data.index + 1;
                                    continue;
                                }
                                let next = inline_edges.get(index + 1);
                                let end = inline_edges[index].text_index + InlineEdge::TEXT_LEN;
                                let goes_on = edges.pass(
                                    &mut breaker,
                                    box_break_data.index,
                                    box_break_data.advance,
                                    next.is_none_or(|next| !next.is_end || next.text_index != end),
                                );
                                met_floats = if goes_on {
                                    box_break_data.index + 1
                                } else {
                                    edges.first_float
                                };
                                continue;
                            }
                            // Floats are only placed once
                            if edges.has_room {
                                edges.needed = f32::INFINITY;
                                edges.give_up(&mut breaker);
                                met_floats = edges.first_float;
                                continue;
                            }
                            edges.failed = true;
                            edges.tried = None;
                        }
                        let state = breaker.state_mut();
                        let node_id = NodeId::from_u64(box_break_data.id);

                        let (direction, clear, size_style, margin, offset) = {
                            let style = self.child_layout_style(&self.nodes[node_id]);
                            let direction = match style.float() {
                                Float::Left => taffy::FloatDirection::Left,
                                Float::Right => taffy::FloatDirection::Right,
                                Float::None => unreachable!(),
                            };
                            (
                                direction,
                                style.clear(),
                                style.size(),
                                style
                                    .margin()
                                    .resolve_or_zero(margin_basis, resolve_calc_value),
                                relative_offset(
                                    &style,
                                    Size {
                                        width: margin_basis,
                                        height: child_inputs.parent_size.height,
                                    },
                                    container_direction,
                                ),
                            )
                        };

                        let box_inputs = if self.depends_on_container_width(box_break_data.id) {
                            percentage_margin_inputs
                        } else {
                            child_inputs
                        };
                        let float_inputs = self.keyword_limited_inputs(
                            box_break_data.id,
                            margin,
                            margin_basis,
                            &box_inputs,
                            float_box_inputs(size_style, margin, box_inputs),
                        );
                        let output =
                            self.compute_child_layout(crate::taffy_node_id(node_id), float_inputs);
                        let float_width = output.size.width + margin.left + margin.right;
                        let float = PendingFloat {
                            node_id,
                            index: box_break_data.index,
                            output,
                            margin,
                            direction,
                            clear,
                            offset,
                        };

                        // A float that doesn't fit beside the content already on the line is
                        // placed below the line (CSS 2.1 §9.5.1), as are any floats after it
                        // (a float may not be higher than an earlier float).
                        // The same goes for a float that can't be as high as the line.
                        let index = box_break_data.index;
                        met_floats = index + 1;
                        met_advance = met_advance.max(box_break_data.advance);
                        let min_y = state.line_y() as f32 / scale;
                        let moves_on = line_start
                            .as_ref()
                            .and_then(|start| start.end)
                            .is_some_and(|(_, first)| index >= first);
                        let fits_on_line = pending_floats.is_empty()
                            && !moves_on
                            && (box_break_data.advance <= 0.0
                                || (box_break_data.advance + float_width * scale
                                    <= state.line_max_advance() + FIT_TOLERANCE * scale
                                    && block_ctx.is_float_allowed_at(min_y, clear)));
                        if !fits_on_line {
                            pending_floats.push(float);
                        } else {
                            if box_break_data.advance > 0.0
                                && let Some(start) = &mut line_start
                                && start.before_floats.is_none()
                            {
                                start.before_floats = Some((
                                    block_ctx.save_floats(),
                                    oof_candidates.as_slice().len(),
                                ));
                            }
                            self.place_inline_float(
                                &mut block_ctx,
                                float,
                                min_y,
                                container_pb,
                                &mut oof_candidates,
                                perform_layout,
                            );

                            let min_y = state.line_y() / scale as f64;
                            line_slot =
                                block_ctx.find_content_slot(min_y as f32, 0.0, Clear::None, None);
                            has_active_floats = line_slot.segment_id.is_some();
                            set_line_slot(state, &line_slot, scale, slack);

                            if box_break_data.advance <= 0.0 {
                                // The line has no content before the float, so a retry leaves that alone
                                line_start = start_line(state, line_slot, met_floats);
                                if let Some(edges) = &mut negative_edges {
                                    edges.start_at(state, met_floats);
                                }
                            } else if let Some(start) = &line_start {
                                start.limit_line(state, met_floats);
                            }
                        }
                    }
                }
            }
            breaker.finish();
        }

        // Propagate the height consumed by floats placed within this container to the
        // enclosing block context (so that the BFC root can contain them)
        #[cfg(feature = "floats")]
        let float_height_contribution = block_ctx.floated_content_height_contribution();
        #[cfg(feature = "floats")]
        outer_block_ctx.add_child_floated_content_height_contribution(
            container_pb.top + float_height_contribution,
        );

        // Parley exposes runs only after line breaking. Without a usable font it
        // produces an empty line even for surviving text. Size it by the strut.
        if inline_layout.layout.height() == 0.
            && !inline_layout.text.is_empty()
            && inline_layout.layout.lines().all(|line| line.is_empty())
            && self.doc.quirks_mode() != crate::QuirksMode::NoQuirks
            && inline_layout.text.contains(|c| {
                !matches!(
                    c,
                    parley_web::INLINE_BOX_CHAR | '\n' | '\r' | '\u{2028}' | '\u{2029}'
                )
            })
        {
            let doc = &mut *self.doc;
            let mode = doc.quirks_mode();
            super::build::build_with_width::<true>(
                &doc.nodes,
                &mut doc.layout_ctx,
                &mut doc.font_ctx.lock().unwrap(),
                &mut doc.inline_scratch,
                &mut inline_layout,
                (scale, Some(width.max(0.)), mode, true),
                node_id,
            );
            inline_layout.layout.break_all_lines(Some(max_advance));
        }

        // The lines are final, so find the ones that `text-overflow` truncates. This reads the
        // style here rather than at construction, as a style change can relayout without
        // reconstructing.
        if perform_layout {
            inline_layout.text_overflow =
                self.compute_text_overflow(node_id, &inline_layout, device_width, scale);
        }

        // Parley lays out empty text as a single strut-height line (text-editor semantics),
        // but a line box containing no text, inline boxes or other in-flow content is a
        // zero-height line box in CSS (CSS2 §9.4.2). A marker outside of the box makes a line too.
        let is_empty =
            inline_layout.text.is_empty() && inline_layout.layout.inline_boxes().len() == 0;
        let is_only_marker = is_empty && marker_line.is_some();
        let has_inline_content = !is_empty || is_only_marker;

        let mut height = if has_inline_content {
            inline_layout.layout.height()
        } else {
            0.0
        };

        // A forced line break (e.g. `<br>` or a preserved newline) at the end of the inline
        // content ends the final line box without starting a new one. Parley still emits an
        // empty line after it (so that editors have a line to place the cursor on), so that
        // line is excluded from the measured height (and from the last baseline).
        let line_count = inline_layout.layout.len();
        let mut trailing_empty_line = None;
        if line_count >= 2
            && let (Some(prev_line), Some(last_line)) = (
                inline_layout.layout.get(line_count - 2),
                inline_layout.layout.get(line_count - 1),
            )
            && prev_line.break_reason() == BreakReason::Explicit
            && last_line.text_range().is_empty()
            && last_line.items().next().is_none()
        {
            height -= last_line.metrics().line_height;
            trailing_empty_line = Some(line_count - 1);
        }

        // Parley's height is the sum of the line heights, which misses the space skipped when a
        // line is moved down past floats, so extend it to the bottom of the last counted line
        // (Parley doesn't count an empty last line either).
        #[cfg(feature = "floats")]
        {
            let counted_lines = match inline_layout.layout.get(line_count.wrapping_sub(1)) {
                Some(last_line) if last_line.is_empty() => line_count - 1,
                _ => trailing_empty_line.unwrap_or(line_count),
            };
            if has_inline_content
                && let Some(bottom) = counted_lines
                    .checked_sub(1)
                    .filter(|&last| last < line_count_so_far && last + 2 >= line_count_so_far)
                    .map(|last| line_bottoms[last % 2])
            {
                height = height.max(bottom as f32);
            }
        }

        // As in Chrome, a marker that is higher than the first line moves the lines down.
        let marker_space = marker_line
            .zip(inline_layout.layout.lines().next())
            .map_or(0.0, |((ascent, _), line)| {
                (ascent - line.metrics().baseline / scale).max(0.0)
            });
        let mut height = height / scale + marker_space;
        if let Some((_, line_height)) = marker_line.filter(|_| is_only_marker) {
            height = height.max(line_height);
        }
        #[cfg(feature = "floats")]
        let height = if is_bfc_root {
            height.max(float_height_contribution)
        } else {
            height
        };

        // Note: `width` and `height` are content-box measurements of the inline content.
        // `known_dimensions` must not be substituted in here: those are border-box sizes, and
        // using them for the scrollable overflow rect (which adds padding below) would
        // double-count padding, incorrectly making the container's content overflow it.
        let measured_size = taffy::Size { width, height };

        // Unbreakable content (e.g. `white-space: pre` text) may overflow the max advance the
        // lines were broken at. `width` is the advance the lines were broken at, so the actual
        // extent of the line boxes must be taken from the laid-out lines for `content_size`.
        let content_width = f32_max(width, inline_layout.layout.width() / scale);

        let clamped_size = inputs
            .known_dimensions
            .or(node_size)
            .unwrap_or(measured_size + content_box_inset.sum_axes())
            .maybe_clamp(node_min_size, node_max_size);
        let final_size = Size {
            width: clamped_size.width,
            height: f32_max(
                clamped_size.height,
                aspect_ratio
                    // It does not apply if both sizes are given
                    .filter(|_| inputs.known_dimensions.or(node_size).height.is_none())
                    .map(|ratio| clamped_size.width / ratio)
                    .unwrap_or(0.0),
            ),
        }
        .maybe_max(container_pb.sum_axes().map(Some));

        // `align-content` aligns the line boxes (as a single unit) within the content box in
        // the block axis. Floats are positioned relative to the formatting context and are not
        // moved. The offset is stored on the text layout for painting and hit-testing.
        let align_content = BlockContainerStyle::align_content(&self.nodes[node_id].layout_style());
        let block_offset = if align_content.keyword() == taffy::AlignContentKeyword::Normal {
            0.0
        } else {
            let free_space =
                final_size.height - content_box_inset.vertical_axis_sum() - measured_size.height;
            taffy::compute_block_align_content_offset(align_content, free_space)
        };
        if perform_layout {
            inline_layout.block_offset = block_offset + marker_space;
        }
        let line_box_top = container_pb.top + block_offset + marker_space;

        // Store sizes and positions of inline boxes, floats, and out-of-flow anchors.
        // Measure passes must not overwrite stored child layouts. Walking a line's items
        // builds every glyph run on it, so lines are only walked when there are boxes to find.
        let mut span_cb_flags = if QUIRKS {
            inline_layout.span_cb_flags
                & (StyleFlags::SPAN_PERCENT_EDGES | StyleFlags::CELL_IMAGE_MINIMUM)
        } else {
            StyleFlags::empty()
        };
        #[cfg(feature = "floats")]
        let mut float_overflows: SmallVec<[taffy::Rect<f32>; 4]> = SmallVec::new();
        if perform_layout {
            let has_inline_boxes = inline_layout.layout.inline_boxes().len() > 0;
            let lines = has_inline_boxes.then(|| inline_layout.layout.lines());
            for line in lines.into_iter().flatten() {
                for item in line.items() {
                    if let parley::layout::PositionedLayoutItem::InlineBox(ibox) = item
                        && InlineEdge::index(ibox.id).is_none()
                    {
                        let node = &self.nodes[NodeId::from_u64(ibox.id)];
                        let style = self.child_layout_style(node);
                        let padding = style
                            .padding()
                            .resolve_or_zero(child_inputs.parent_size.width, resolve_calc_value);
                        let border = style
                            .border()
                            .resolve_or_zero(child_inputs.parent_size.width, resolve_calc_value);
                        let margin = style
                            .margin()
                            .resolve_or_zero(margin_basis, resolve_calc_value);

                        // Resolve relative inset offsets against the containing block
                        // (the content box of the inline container).
                        let container_content_size = final_size - content_box_inset.sum_axes();
                        let inset_offset = relative_offset(
                            &style,
                            container_content_size.map(Some),
                            container_direction,
                        );
                        let box_inputs = if self.depends_on_container_width(ibox.id) {
                            percentage_margin_inputs
                        } else {
                            child_inputs
                        };
                        let child_inputs = box_inputs;
                        let box_inputs =
                            inline_box_inputs(style.size().width, margin, child_inputs);
                        drop(style);
                        let box_inputs = self.keyword_limited_inputs(
                            ibox.id,
                            margin,
                            margin_basis,
                            &child_inputs,
                            box_inputs,
                        );

                        // Re-measure the box to get its border-box size (this hits the layout
                        // cache). The size cannot be recovered from `ibox` dimensions as the
                        // space reserved in the line is clamped to be non-negative.
                        let mut output =
                            self.compute_child_layout(taffy::NodeId::from(ibox.id), box_inputs);
                        let size = output.size;
                        let node = &mut self.nodes[NodeId::from_u64(ibox.id)];

                        let layout = node.unrounded_layout_mut();
                        layout.size = size;
                        layout.scrollable_overflow_rect = output.scrollable_overflow_rect;
                        layout.location.x =
                            (ibox.x / scale) + margin.left + container_pb.left + inset_offset.x;
                        // Parley positions the margin box; offset to the border box even
                        // when a negative top margin makes it extend above the margin box.
                        layout.location.y =
                            (ibox.y / scale) + margin.top + line_box_top + inset_offset.y;
                        layout.padding = padding; //.map(|p| p / scale);
                        layout.border = border; //.map(|p| p / scale);
                        layout.margin = margin;

                        // Translate anchors from item-relative to container-relative
                        // coordinates and collect candidates bubbled from the box's subtree
                        if !output.oof_candidates.is_empty() {
                            let location = layout.location;
                            output.oof_candidates.translate(location);
                            oof_candidates.append(&mut output.oof_candidates);
                        }
                    }
                }
            }

            // Parley no longer stores absolute boxes in its lines; anchor them at the caret
            // for their position in the text. Floats have already been placed during line breaking.
            let mut preceding_inline_index = None;
            for (order, inline_box) in inline_layout.boxes.iter().enumerate() {
                span_cb_flags |= self.inline_span_cb_flags(node_id, inline_box.node_id);
                if inline_box.kind == InlineLayoutBoxKind::Inline {
                    preceding_inline_index = Some(inline_box.text_index);
                    continue;
                }
                let style = self.child_layout_style(&self.nodes[inline_box.node_id]);
                if inline_box.kind == InlineLayoutBoxKind::Floated {
                    let padding = style
                        .padding()
                        .resolve_or_zero(child_inputs.parent_size.width, resolve_calc_value);
                    let border = style
                        .border()
                        .resolve_or_zero(child_inputs.parent_size.width, resolve_calc_value);
                    let margin = style
                        .margin()
                        .resolve_or_zero(margin_basis, resolve_calc_value);
                    #[cfg(feature = "floats")]
                    let (overflow, contain) = (style.overflow(), style.contain());
                    drop(style);
                    let layout = self.nodes[inline_box.node_id].unrounded_layout_mut();
                    layout.padding = padding;
                    layout.border = border;
                    layout.margin = margin;
                    #[cfg(feature = "floats")]
                    float_overflows.push(float_overflow_contribution(layout, overflow, contain));
                    continue;
                }

                let position = style.position();
                let item_direction = style.direction();
                // Inline formatting contexts have no `justify-items`/`align-items` for an
                // `auto` self-alignment to defer to, so it behaves as `normal`.
                let justify_self =
                    OofItemStyle::justify_self(&style).unwrap_or(taffy::AlignItems::NORMAL);
                let align_self =
                    OofItemStyle::align_self(&style).unwrap_or(taffy::AlignItems::NORMAL);

                // The static position of an absolutely positioned box depends on the
                // display its hypothetical box would have had (the display specified
                // before position:absolute blockified it): inline-level boxes sit at
                // their position within the line, while block-level boxes start at the
                // content-box left edge of their containing block.
                let is_inline_level =
                    style.style.get_box().original_display.outside() == DisplayOutside::Inline;

                drop(style);

                let Some((line, caret_x)) =
                    inline_layout.layout.primary_caret(inline_box.text_index)
                else {
                    continue;
                };
                let line_has_in_flow_content = !is_inline_level
                    && (preceding_inline_index
                        .is_some_and(|index| line.text_range().contains(&index))
                        || line.runs().any(|run| {
                            run.text_range().start < inline_box.text_index && run.advance() > 0.0
                        }));

                // The static-position rectangle
                // (https://www.w3.org/TR/css-position-3/#staticpos-rect):
                // - An inline-level box's rectangle is zero-width at its position
                //   within the line and spans the line box in the block axis.
                // - A block-level box's rectangle spans the containing block's content
                //   box in the inline axis and is zero-height at the top of the line
                //   box, or below it if in-flow content precedes it on the line (its
                //   hypothetical box would start a new line after that content).
                let line_metrics = line.metrics();
                let line_top = (line_metrics.block_min_coord / scale) + line_box_top;
                let line_bottom = (line_metrics.block_max_coord / scale) + line_box_top;
                let (inline_area, block_area) = if is_inline_level {
                    let x = (caret_x / scale) + container_pb.left;
                    (
                        taffy::Line { start: x, end: x },
                        taffy::Line {
                            start: line_top,
                            end: line_bottom,
                        },
                    )
                } else {
                    let y = if line_has_in_flow_content {
                        line_bottom
                    } else {
                        line_top
                    };
                    (
                        taffy::Line {
                            start: container_pb.left,
                            end: final_size.width - container_pb.right,
                        },
                        taffy::Line { start: y, end: y },
                    )
                };

                oof_candidates.push(OofCandidate {
                    node: crate::taffy_node_id(inline_box.node_id),
                    order: order as u32,
                    position,
                    static_position: taffy::Point {
                        x: AxisStaticPosition::from_alignment(
                            justify_self.resolve_self_relative(
                                item_direction,
                                container_direction,
                                true,
                            ),
                            inline_area,
                            container_direction.is_rtl(),
                        ),
                        y: AxisStaticPosition::from_alignment(
                            align_self.resolve_self_relative(
                                item_direction,
                                container_direction,
                                false,
                            ),
                            block_area,
                            false,
                        ),
                    },
                });
            }
        }

        // The border boxes of inline boxes can reach out of their lines
        #[cfg(feature = "floats")]
        if perform_layout {
            for fragment in padded_fragments(&self.nodes[node_id], &inline_layout, width) {
                let rect = fragment.rect;
                float_overflows.push(taffy::Rect {
                    left: container_pb.left + rect.left / scale,
                    right: container_pb.left + rect.right / scale,
                    top: line_box_top + rect.top / scale,
                    bottom: line_box_top + rect.bottom / scale,
                });
            }
        }

        // println!("INLINE LAYOUT FOR {:?}. max_advance: {:?}", node_id, max_advance);
        // dbg!(&inline_layout.text);
        // println!("Computed: w: {} h: {}", inline_layout.layout.width(), inline_layout.layout.height());
        // println!("known_dimensions: w: {:?} h: {:?}", inputs.known_dimensions.width, inputs.known_dimensions.height);
        // println!("\n");

        let line_baseline =
            |line: parley::Line<'_, _>| (line.metrics().baseline / scale) + line_box_top;
        let exports_baseline = has_inline_content && !suppresses_baseline;
        let first_baseline = exports_baseline
            .then(|| inline_layout.layout.lines().next().map(line_baseline))
            .flatten();
        let last_line_index = trailing_empty_line.unwrap_or(line_count).checked_sub(1);
        let last_baseline = exports_baseline
            .then(|| last_line_index.and_then(|i| inline_layout.layout.get(i)))
            .flatten()
            .map(line_baseline);

        if perform_layout {
            inline_layout.span_cb_flags = span_cb_flags;
        }

        // Restore the pre-measure inline layout state and put the layout back
        if let Some(saved) = saved_text {
            inline_layout = saved;
        }
        if let Some(saved) = saved_layout {
            inline_layout.layout = saved;
        }
        self.nodes[node_id]
            .data
            .downcast_element_mut()
            .unwrap()
            .inline_layout_data = Some(inline_layout);

        let oof_position_inset = taffy::Rect {
            left: border.left,
            right: border.right + scrollbar_gutter.x,
            top: border.top,
            bottom: border.bottom + scrollbar_gutter.y,
        };

        LayoutOutput {
            size: final_size,
            scrollable_overflow_rect: {
                let content_extent = taffy::Size {
                    width: content_width,
                    height: measured_size.height,
                } + padding.sum_axes();
                let mut rect = taffy::Rect {
                    left: 0.0,
                    right: content_extent.width,
                    top: 0.0,
                    bottom: content_extent.height + block_offset.max(0.0),
                };
                let client_width =
                    final_size.width - border.left - border.right - scrollbar_gutter.x;
                let is_rtl = container_direction.is_rtl();
                if is_rtl {
                    rect.left = (client_width - rect.right).min(0.0);
                    rect.right = client_width.max(0.0);
                }
                #[cfg(feature = "floats")]
                for float in &float_overflows {
                    let float = taffy::Rect {
                        left: float.left - border.left,
                        right: float.right - border.left,
                        top: float.top - border.top,
                        bottom: float.bottom - border.top,
                    };
                    // A scroll container cannot scroll to a box ahead of its scroll origin
                    let is_reachable = float.bottom > 0.0
                        && if is_rtl {
                            float.left < client_width
                        } else {
                            float.right > 0.0
                        };
                    if is_reachable || !is_scroll_container {
                        rect = rect.union(float);
                    }
                }
                if is_scroll_container {
                    rect.left = if is_rtl { rect.left } else { 0.0 };
                    rect.top = 0.0;
                }
                taffy::ScrollableOverflow::new(
                    rect,
                    taffy::Point {
                        x: is_scroll_container && is_rtl,
                        y: false,
                    },
                )
            },
            baselines: taffy::Baselines::new(first_baseline, last_baseline),
            top_margin: CollapsibleMarginSet::ZERO,
            bottom_margin: CollapsibleMarginSet::ZERO,
            margins_can_collapse_through: !has_styles_preventing_being_collapsed_through
                && final_size.height == 0.0
                && !has_inline_content,
            oof_candidates,
            oof_positioning_area: Some(OofPositioningArea {
                size: final_size - oof_position_inset.sum_axes(),
                offset: Point {
                    x: oof_position_inset.left,
                    y: oof_position_inset.top,
                },
            }),
        }
    }
}

#[inline(always)]
fn f32_max(a: f32, b: f32) -> f32 {
    a.max(b)
}
