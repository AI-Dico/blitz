use blitz_traits::node_id::NodeId;
use std::sync::Arc;
use stylo_taffy::CopyStyleGetters;

use markup5ever::{QualName, local_name, ns};
use parley::StyleProperty;
use parley_web::FirstLetter;
use style::{
    computed_values::position::T as PositionProperty,
    context::CascadeInputs,
    data::ElementData as StyloElementData,
    selector_parser::PseudoElement,
    shared_lock::StylesheetGuards,
    values::{
        computed::{Content, ContentItem, Display, Float},
        specified::box_::{DisplayInside, DisplayOutside},
    },
};
use thin_vec::ThinVec;

use crate::stylo::BlitzNode;

use crate::{
    BaseDocument, ElementData, Node, NodeData,
    layout::damage::{
        CONSTRUCT_BOX, CONSTRUCT_DESCENDENT, CONSTRUCT_FC, sort_layout_children_by_order,
    },
    layout::inline::edges_with_width,
    node::{
        ListItemLayoutPosition, NodeFlags, NodeKind, SpecialElementData, TextBrush, TextInputData,
        TextInputPlaceholder, TextLayout,
    },
    qual_name,
    text::parley::stylo_to_parley,
    traversal::iter_children_and_pseudos,
};

use super::{damage::ALL_DAMAGE, table::build_table_context};

const DUMMY_NAME: QualName = qual_name!("div", html);

#[derive(Clone)]
pub(crate) struct ConstructionTask {
    pub(crate) node_id: NodeId,
    pub(crate) data: ConstructionTaskData,
}

pub(crate) struct ConstructionTaskResult {
    pub(crate) node_id: NodeId,
    pub(crate) data: ConstructionTaskResultData,
}

#[derive(Clone)]
pub(crate) enum ConstructionTaskData {
    InlineLayout(Box<TextLayout>),
}

pub(crate) enum ConstructionTaskResultData {
    InlineLayout(Box<TextLayout>),
}

/// Accumulator threaded through layout-child collection.
///
/// `children` is the list of layout children being built up, and
/// `anonymous_block_id` is the currently-open anonymous block container (if
/// any) that wrapping children are being appended to.
#[derive(Default)]
pub(crate) struct LayoutChildren {
    pub(crate) children: ThinVec<NodeId>,
    pub(crate) anonymous_block_id: Option<NodeId>,
    /// All anonymous blocks created while collecting these layout children.
    ///
    /// These are recorded on the container node so they can be deallocated the
    /// next time it is reconstructed.
    pub(crate) anonymous_blocks: ThinVec<NodeId>,
    /// The anonymous table that the next child goes into if it is a table part
    anonymous_table_id: Option<NodeId>,
    /// The rendered legend of the container. It is not in line with the other children, and ends
    /// up before them.
    legend: Option<NodeId>,
}

impl LayoutChildren {
    /// Append a single layout child.
    fn push(&mut self, child_id: NodeId, doc: &mut BaseDocument) {
        if self.legend == Some(child_id) {
            return;
        }
        self.maybe_push_anon_block(doc);
        self.anonymous_table_id = None;
        self.children.push(child_id);
    }

    /// CSS 2.1 17.2.1: consecutive table parts outside of a table share an anonymous one, whatever
    /// white space is between them. Boxes without a place in the flow do not separate them.
    /// Returns whether the child has been dealt with.
    fn push_into_anonymous_table(
        &mut self,
        container_node_id: NodeId,
        child_id: NodeId,
        doc: &mut BaseDocument,
    ) -> bool {
        let child = &doc.nodes[child_id];
        if is_table_part(child) {
            self.maybe_push_anon_block(doc);
            let table = self.anonymous_table_id.unwrap_or_else(|| {
                let pseudo = PseudoElement::ServoAnonymousTable;
                let table = doc.create_anonymous_box(container_node_id, &pseudo);
                self.children.push(table);
                self.anonymous_blocks.push(table);
                table
            });
            self.anonymous_table_id = Some(table);
            doc.nodes[table].children.push(child_id);
            return true;
        }
        let Some(table) = self.anonymous_table_id else {
            return false;
        };
        if child.is_whitespace_node() {
            doc.nodes[table].children.push(child_id);
            return true;
        }
        let is_hidden = child.display_style().is_some_and(|d| d.is_none());
        if is_hidden || child.is_out_of_flow() {
            self.children.push(child_id);
            return true;
        }
        false
    }

    /// Append all layout children in `slice`.
    fn extend(&mut self, slice: &[NodeId], doc: &mut BaseDocument) {
        self.maybe_push_anon_block(doc);
        self.children.extend_from_slice(slice);
    }

    /// Whether an anonymous block is open that holds more than whitespace.
    fn has_open_anon_block(&self, doc: &BaseDocument) -> bool {
        self.anonymous_block_id.is_some_and(|id| {
            if doc.nodes[id].flags.contains(NodeFlags::HOLDS_MARKER) {
                return true;
            }
            let mut children = doc.nodes[id].children.iter();
            children.any(|child| !doc.nodes[*child].is_collapsible_whitespace_node())
        })
    }

    fn maybe_push_anon_block(&mut self, doc: &mut BaseDocument) {
        // If anonymous block node only contains whitespace then delete it
        if let Some(anon_id) = self.anonymous_block_id {
            if !self.has_open_anon_block(doc) {
                // Remove by identity, not pop(): hoisted display:contents
                // children may have been pushed after the anon block.
                if let Some(pos) = self.children.iter().rposition(|id| *id == anon_id) {
                    self.children.remove(pos);
                }
                self.anonymous_blocks.retain(|id| *id != anon_id);
                doc.remove_node_from_tree(anon_id);
            }
        }

        self.anonymous_block_id = None;
    }

    fn push_wrapped(
        &mut self,
        container_node_id: NodeId,
        child_id: NodeId,
        doc: &mut BaseDocument,
    ) {
        self.anonymous_table_id = None;
        let starts_content =
            !self.has_open_anon_block(doc) && !doc.nodes[child_id].is_collapsible_whitespace_node();
        if self.anonymous_block_id.is_none() {
            self.create_anonymous_block(container_node_id, doc);
        }
        let anon_id = self.anonymous_block_id.unwrap();
        if starts_content {
            self.wrap_preceding_out_of_flow(container_node_id, anon_id, doc);
        }
        doc.nodes[anon_id].children.push(child_id);
    }

    /// Move the absolutely positioned boxes that directly precede the inline content of `anon_id`
    /// into it: its first line has the static position of those that would have been inline-level.
    /// Floats and elements without a box do not separate them from that line. A float after such a
    /// box moves along, as it can shorten the line.
    fn wrap_preceding_out_of_flow(
        &mut self,
        container_node_id: NodeId,
        anon_id: NodeId,
        doc: &mut BaseDocument,
    ) {
        let is_flex_or_grid = |node: &Node| {
            node.display_style().is_some_and(|display| {
                matches!(
                    display.inside(),
                    DisplayInside::Flex | DisplayInside::Grid | DisplayInside::GridLanes
                )
            })
        };
        let is_absolute = |node: &Node| {
            node.primary_styles()
                .is_some_and(|style| style.clone_position().is_absolutely_positioned())
        };
        let Some(end) = self.children.iter().rposition(|id| *id == anon_id) else {
            return;
        };
        let mut start = end;
        for (index, id) in self.children[..end].iter().enumerate().rev() {
            let node = &doc.nodes[*id];
            if node
                .display_style()
                .is_some_and(|display| display.is_none())
            {
                continue;
            }
            if is_absolute(node) {
                start = index;
            } else if in_flow(node) {
                break;
            }
        }
        if start < end && !is_flex_or_grid(&doc.nodes[container_node_id]) {
            let mut children: ThinVec<NodeId> = self.children.drain(start..end).collect();
            children.append(&mut doc.nodes[anon_id].children);
            doc.nodes[anon_id].children = children;
        }
    }

    fn create_anonymous_block(&mut self, container_node_id: NodeId, doc: &mut BaseDocument) {
        let node_id =
            doc.create_anonymous_box(container_node_id, &PseudoElement::ServoAnonymousBox);
        self.children.push(node_id);
        self.anonymous_block_id = Some(node_id);
        self.anonymous_blocks.push(node_id);
    }
}

impl BaseDocument {
    /// Create an anonymous box of the kind `pseudo` that inherits from `container_node_id`.
    /// The caller records it in the `anonymous_blocks` of that node.
    pub(crate) fn create_anonymous_box(
        &mut self,
        container_node_id: NodeId,
        pseudo: &PseudoElement,
    ) -> NodeId {
        let doc = self;

        const NAME: QualName = QualName {
            prefix: None,
            ns: ns!(html),
            local: local_name!("div"),
        };
        let node_id = doc.create_node(NodeData::AnonymousBlock(Box::new(ElementData::new(
            NAME,
            Vec::new(),
        ))));

        // Set style data
        let owner = doc.nodes[container_node_id].anonymous_box_owner(pseudo);
        let parent_style = owner.primary_styles().unwrap();
        let read_guard = doc.guard.read();
        let guards = StylesheetGuards::same(&read_guard);
        let style = doc
            .stylist
            .style_for_anonymous::<BlitzNode>(&guards, pseudo, &parent_style);
        let mut stylo_element_data = StyloElementData {
            damage: ALL_DAMAGE,
            ..Default::default()
        };
        drop(parent_style);

        stylo_element_data.styles.primary = Some(style);
        stylo_element_data.set_restyled();

        *doc.nodes[node_id]
            .stylo_element_data_mut()
            .ensure_init_mut() = stylo_element_data;

        if doc.nodes[container_node_id]
            .flags
            .contains(NodeFlags::IS_IN_DOCUMENT)
        {
            doc.nodes[node_id].flags.insert(NodeFlags::IS_IN_DOCUMENT);
        }
        doc.nodes[node_id].parent = Some(container_node_id);
        doc.nodes[node_id]
            .layout_parent
            .set(Some(container_node_id));

        node_id
    }
}

fn push_children_and_pseudos(layout_children: &mut ThinVec<NodeId>, node: &Node) {
    if let Some(before) = node.before() {
        layout_children.push(before);
    }
    layout_children.extend(node.children.iter().copied().filter(|child_id| {
        let child_node = node.with(*child_id);
        child_node.data.kind() != NodeKind::Comment
    }));
    if let Some(after) = node.after() {
        layout_children.push(after);
    }
}

/// Wrapping policy of the nearest non-contents ancestor container. Children
/// hoisted out of display:contents nodes must be wrapped in anonymous blocks
/// exactly as if they were direct children of that container: without this,
/// a bare text node could end up as the layout child of a block/flex/grid
/// container, which cannot be laid out (text nodes carry no style).
#[derive(Copy, Clone)]
struct WrapContext {
    /// The container whose style anonymous blocks inherit from.
    container_node_id: NodeId,
    needs_wrap: fn(&Node, DisplayOutside, bool) -> bool,
}

/// The wrap rules take the child, its outer display, and whether an anonymous
/// block with content is open (the previous child was wrapped).
///
/// Boxes that are out of flow and elements without a box do not end the line of
/// the inline content before them, so they go into its anonymous block.
fn block_item_needs_wrap(child: &Node, display_outside: DisplayOutside, open: bool) -> bool {
    child.data.kind() == NodeKind::Text
        || display_outside == DisplayOutside::Inline
        || (open && (display_outside == DisplayOutside::None || !in_flow(child)))
}

/// Used for flex/grid containers, and for flow containers whose in-flow
/// children are all out-of-flow (where inline elements are pushed raw, but
/// bare text still cannot be laid out directly).
///
/// A `<br>` after text goes into the text's anonymous block, so that it
/// breaks the line as in browsers instead of becoming an item of its own
/// that splits the text into separate items. (Chromium also wraps a `<br>`
/// with no text before it; Firefox does not.)
///
/// An element without a box does not split the text around it either.
fn text_item_needs_wrap(child: &Node, display_outside: DisplayOutside, open: bool) -> bool {
    child.data.kind() == NodeKind::Text
        || (open
            && (display_outside == DisplayOutside::None
                || child.data.is_element_with_tag_name(&local_name!("br"))))
}

/// Push a single hoisted child, recursing through display:contents nodes and
/// wrapping text/inline children per the ancestor container's `WrapContext`.
fn push_hoisted_child(
    doc: &mut BaseDocument,
    child_id: NodeId,
    out: &mut LayoutChildren,
    wrap: Option<WrapContext>,
) {
    let child = &doc.nodes[child_id];
    let child_display = child.display_style().unwrap_or(Display::inline());
    if matches!(child_display.inside(), DisplayInside::Contents) {
        collect_layout_children_with_wrap(doc, child_id, out, wrap);
        return;
    }
    if let Some(wrap_ctx) = wrap {
        if out.push_into_anonymous_table(wrap_ctx.container_node_id, child_id, doc) {
            return;
        }
        let child = &doc.nodes[child_id];
        let display_outside = if child.is_or_contains_block() {
            DisplayOutside::Block
        } else {
            child_display.outside()
        };
        if (wrap_ctx.needs_wrap)(child, display_outside, out.has_open_anon_block(doc)) {
            out.push_wrapped(wrap_ctx.container_node_id, child_id, doc);
            return;
        }
    }
    out.push(child_id, doc);
}

/// Push the container's children (and ::before/::after pseudos) as layout
/// children, hoisting transparently through display:contents nodes and
/// filtering out comments and whitespace.
fn push_hoisted_children_and_pseudos(
    doc: &mut BaseDocument,
    container_node_id: NodeId,
    out: &mut LayoutChildren,
    wrap: Option<WrapContext>,
) {
    if let Some(before) = doc.nodes[container_node_id].before() {
        push_hoisted_child(doc, before, out, wrap);
    }
    // Take children array from node to avoid borrow checker issues.
    let children = std::mem::take(&mut doc.nodes[container_node_id].children);
    for child_id in children.iter().copied() {
        let child = &doc.nodes[child_id];
        if child.data.kind() == NodeKind::Comment
            || (child.is_collapsible_whitespace_node()
                && !(wrap.is_some() && out.has_open_anon_block(doc)))
        {
            continue;
        }
        push_hoisted_child(doc, child_id, out, wrap);
    }
    doc.nodes[container_node_id].children = children;
    if let Some(after) = doc.nodes[container_node_id].after() {
        push_hoisted_child(doc, after, out, wrap);
    }
}

fn push_non_whitespace_children_and_pseudos(layout_children: &mut ThinVec<NodeId>, node: &Node) {
    if let Some(before) = node.before() {
        layout_children.push(before);
    }
    layout_children.extend(node.children.iter().copied().filter(|child_id| {
        let child_node = node.with(*child_id);
        !child_node.is_whitespace_node() && child_node.data.kind() != NodeKind::Comment
    }));
    if let Some(after) = node.after() {
        layout_children.push(after);
    }
}

/// Result of classifying the in-flow children of a flow container as
/// all-block, all-inline and/or all-out-of-flow.
struct FlowClassification {
    all_block: bool,
    all_inline: bool,
    all_out_of_flow: bool,
    has_contents: bool,
    /// A table part, which needs a table around it
    has_table_part: bool,
    /// An in-flow inline-level child that is laid out in an anonymous block (text, or an inline box without block content).
    has_inline_level: bool,
}

impl Default for FlowClassification {
    fn default() -> Self {
        Self {
            all_block: true,
            all_inline: true,
            all_out_of_flow: true,
            has_contents: false,
            has_table_part: false,
            has_inline_level: false,
        }
    }
}

/// Classify a flow container's children (including its ::before/::after
/// pseudo-elements) for inline-vs-block layout, recursing transparently
/// through display:contents nodes (whose children participate in the
/// container's formatting context).
fn classify_flow_children(
    doc: &BaseDocument,
    container_node_id: NodeId,
    classification: &mut FlowClassification,
) {
    let node = &doc.nodes[container_node_id];
    // ::before/::after pseudos vote like children: a pseudo with display:contents is
    // transparent for box generation, so its children (e.g. generated text) participate
    // in the container's formatting context, and any other pseudo generates its own
    // inline or block box in that formatting context.
    let pseudo_ids = node.before().into_iter().chain(node.after());
    let child_ids = node.children.iter().copied().chain(pseudo_ids);
    for child_id in child_ids {
        let child = &doc.nodes[child_id];

        // Comment nodes generate no boxes and must not affect the
        // inline-vs-block classification: an unstyled comment would
        // default to display:inline below and force an inline
        // formatting context on the container, swallowing element
        // siblings into the inline layout (zero-sizing any
        // out-of-flow ones).
        if child.data.kind() == NodeKind::Comment {
            continue;
        }

        // Unwraps on Text and SVG nodes
        let style = child.primary_styles();
        let style = style.as_ref();
        let display = child.display_style().unwrap_or(Display::inline());
        if matches!(display.inside(), DisplayInside::Contents) {
            // Transparent for box generation: the contents node casts
            // no vote itself — its children decide.
            classification.has_contents = true;
            classify_flow_children(doc, child_id, classification);
        } else if matches!(display.inside(), DisplayInside::None) {
            // display:none children generate no boxes and cast no vote.
            continue;
        } else {
            let position = style
                .map(|s| s.clone_position())
                .unwrap_or(PositionProperty::Static);
            let float = style.map(|s| s.clone_float()).unwrap_or(Float::None);

            // Ignore nodes whose whitespace is entirely collapsed away
            if child.is_collapsible_whitespace_node() {
                continue;
            }

            // display:none children generate no boxes and cast no vote
            if matches!(display.outside(), DisplayOutside::None) {
                continue;
            }

            let is_in_flow = matches!(
                position,
                PositionProperty::Static | PositionProperty::Relative | PositionProperty::Sticky
            ) && matches!(float, Float::None);

            if !is_in_flow {
                continue;
            }

            classification.all_out_of_flow = false;
            match display.outside() {
                DisplayOutside::None => {}
                DisplayOutside::Block => classification.all_inline = false,
                DisplayOutside::TableCaption | DisplayOutside::InternalTable => {
                    classification.all_inline = false;
                    classification.has_table_part = true;
                }
                DisplayOutside::Inline | DisplayOutside::InternalRuby => {
                    classification.all_block = false;

                    // We need the "complex" tree fixing when an inline contains a block
                    if child.is_or_contains_block() {
                        classification.all_inline = false;
                    } else {
                        classification.has_inline_level = true;
                    }
                }
            }
        }
    }
}

/// Parses an inline `<svg>`. Without a `viewBox`, its content is not scaled to its box, and usvg has
/// to know the size in CSS px of the box for percentages. That `size` is a guess before layout, see
/// [`BaseDocument::resolve_inline_svg_sizes`].
#[cfg(feature = "svg")]
fn parse_inline_svg(
    doc: &BaseDocument,
    node_id: NodeId,
    size: Option<taffy::Size<f32>>,
) -> Result<crate::SvgImageData, String> {
    let node = &doc.nodes[node_id];
    // Selectors of a `<style>` in the content can match the attributes. Leave them if they will do.
    let source_size = size.filter(|size| {
        let declared = node
            .element_data()
            .map(|it| crate::node::inline_svg_sizes(it, f32::NAN, 1.0));
        !declared.is_some_and(|it| (it.0, it.1) == (Some(size.width), Some(size.height)))
    });
    let source = node.svg_source_with_size(source_size);
    let context = crate::util::SvgContext::Inline(doc);
    let result = crate::util::parse_svg(source.as_bytes(), &doc.font_ctx, Some(context));
    #[cfg(feature = "tracing")]
    if let Err(err) = &result {
        tracing::warn!(?node_id, html = source, error = ?err, "SVG parse failed");
    }
    result
}

/// Nothing is drawn for a source that was refused
#[cfg(feature = "svg")]
fn inline_svg_data(result: Result<crate::SvgImageData, String>) -> SpecialElementData {
    match result {
        Ok(svg) => SpecialElementData::Image(Box::new(crate::node::ImageData::Svg(svg))),
        Err(_) => SpecialElementData::None,
    }
}

/// The size in CSS px of an inline `<svg>` without a `viewBox`, as far as its style tells.
#[cfg(feature = "svg")]
fn guess_inline_svg_size(doc: &BaseDocument, node_id: NodeId) -> Option<taffy::Size<f32>> {
    use style::values::{computed::Size, generics::length::GenericSize};
    let node = &doc.nodes[node_id];
    let view_box = crate::node::svg_attr(node.element_data()?, local_name!("viewBox"));
    if view_box.is_some_and(|value| value.parse::<svgtypes::ViewBox>().is_ok()) {
        return None;
    }
    let style = node.primary_styles()?;
    let zoom = style.effective_zoom.value();
    let default = crate::layout::default_svg_size(doc, node_id);
    let length = |size: &Size, default: f32| {
        let length = match size {
            GenericSize::LengthPercentage(size) => size.0.to_length().map(|it| it.px() / zoom),
            _ => None,
        };
        // usvg refuses an empty image, and the viewport can be empty before the window is there
        [length, Some(default)]
            .into_iter()
            .flatten()
            .find(|it| *it > 0.0)
            .unwrap_or(1.0)
    };
    let position = style.get_position();
    Some(taffy::Size {
        width: length(&position.width, default.width),
        height: length(&position.height, default.height),
    })
}

impl BaseDocument {
    /// Parses the inline `<svg>`s again whose size is not the one their content was parsed for.
    /// This doesn't change the layout.
    #[cfg(feature = "svg")]
    pub(crate) fn resolve_inline_svg_sizes(&mut self) {
        let mut sizes = std::mem::take(&mut self.inline_svg_sizes);
        sizes.retain(|&node_id, parsed| {
            // One that gets a box again is constructed again
            let node = self.nodes.get(node_id);
            let Some(node) = node.filter(|it| it.flags.is_in_document()) else {
                return false;
            };
            let zoom = match node.primary_styles() {
                Some(style) if !style.clone_display().is_none() => style.effective_zoom.value(),
                _ => return false,
            };
            let layout = node.final_layout();
            let size = taffy::Size {
                width: layout.content_box_width() / zoom,
                height: layout.content_box_height() / zoom,
            };
            let is_same = |a: f32, b: f32| (a - b).abs() < 0.01;
            if !(size.width > 0.0 && size.height > 0.0)
                || is_same(size.width, parsed.width) && is_same(size.height, parsed.height)
            {
                return true;
            }
            *parsed = size;
            let data = inline_svg_data(parse_inline_svg(self, node_id, Some(size)));
            let element = self.nodes[node_id].element_data_mut().unwrap();
            element.special_data = data;
            true
        });
        self.inline_svg_sizes = sizes;
    }
}

pub(crate) fn collect_layout_children(
    doc: &mut BaseDocument,
    container_node_id: NodeId,
    out: &mut LayoutChildren,
) -> Option<NodeId> {
    collect_layout_children_with_wrap(doc, container_node_id, out, None);
    if let Some(legend) = out.legend {
        out.children.retain(|id| *id != legend);
        out.children.insert(0, legend);
    }
    if doc.nodes[container_node_id].is_split_inline() {
        place_split_inline_edges(doc, container_node_id, out);
    }
    let root = &doc.nodes[container_node_id];
    (!root.flags.is_inline_root() && letter_layout(root).is_some()).then_some(container_node_id)
}

/// The inline boxes that are split start and end in anonymous blocks. Add one if there is no inline
/// content at the start or the end of `container`, but an edge that makes a line there.
fn place_split_inline_edges(
    doc: &mut BaseDocument,
    container_node_id: NodeId,
    out: &mut LayoutChildren,
) {
    let will_split = |doc: &BaseDocument, id: NodeId| {
        let node = &doc.nodes[id];
        node.display_style().is_some_and(|d| d.is_inline_flow())
            && !node.is_inline_box_element()
            && node.is_or_contains_block()
    };
    let has_box = |doc: &BaseDocument, id: NodeId| {
        let node = &doc.nodes[id];
        in_flow(node) && node.display_style().is_none_or(|d| !d.is_none())
    };
    for end in [0, 1] {
        let spans = doc.nodes[container_node_id].split_inlines();
        let has_edge = spans
            .iter()
            .any(|&(id, ends)| ends[end] && edges_with_width(&doc.nodes[id])[end]);
        let mut in_flow = (out.children.iter().copied()).filter(|&id| has_box(doc, id));
        let outermost = if end == 0 {
            in_flow.next()
        } else {
            in_flow.last()
        };
        // An inline box at the end that is split too has the edges of this one with its own
        if !has_edge
            || outermost.is_some_and(|id| out.anonymous_blocks.contains(&id) || will_split(doc, id))
        {
            continue;
        }
        let block = doc.create_anonymous_box(container_node_id, &PseudoElement::ServoAnonymousBox);
        out.anonymous_blocks.push(block);
        if end == 0 {
            // The line also has the static position of the boxes before the content
            let index = (out.children.iter()).position(|&id| has_box(doc, id));
            let index = index.unwrap_or(out.children.len());
            out.children.insert(index, block);
            out.wrap_preceding_out_of_flow(container_node_id, block, doc);
        } else {
            out.children.push(block);
        }
    }

    let in_flow: Vec<NodeId> = (out.children.iter().copied())
        .filter(|&id| has_box(doc, id))
        .collect();
    for (index, &id) in in_flow.iter().enumerate() {
        let splits = will_split(doc, id);
        if !splits && !out.anonymous_blocks.contains(&id) {
            continue;
        }
        let node = &mut doc.nodes[id];
        let flags = &mut node.flags;
        flags.set(NodeFlags::STARTS_SPLIT_INLINE, index == 0);
        flags.set(NodeFlags::ENDS_SPLIT_INLINE, index + 1 == in_flow.len());
        // Its anonymous blocks depend on the boxes around it
        if splits {
            node.insert_damage(ALL_DAMAGE);
            node.invalidate_layout_cache();
        }
    }
}

pub(super) fn in_flow(node: &Node) -> bool {
    node.primary_styles().is_none_or(|s| {
        !s.clone_position().is_absolutely_positioned() && !s.clone_float().is_floating()
    })
}

/// Pass the rule down the first in-flow block path. Rebuild the old recipient
/// too, even if only its siblings or the enclosing rule changed.
pub(crate) fn inherit_first_letter(child: &mut Node, pending: &mut Option<NodeId>) {
    // A line with only the marker is before the one with the letter
    if child.flags.contains(NodeFlags::HOLDS_MARKER) && child.children.is_empty() {
        return;
    }
    let mut parent = None;
    if pending.is_some()
        && let Some(d) = child.display_style()
        && !d.is_none()
        && in_flow(child)
    {
        let generated = child
            .parent_node()
            .is_some_and(|p| p.before() == Some(child.id) || p.after() == Some(child.id));
        parent = pending.take().filter(|_| {
            (child.is_anonymous() && !generated)
                || (d.outside() == DisplayOutside::Block && is_block_container(d))
        });
    }
    if (parent.is_some() || letter_layout(child).is_some_and(|l| l.parent.is_some()))
        && let Some(el) = child.element_data_mut()
    {
        el.first_letter_layout
            .get_or_insert_with(Default::default)
            .parent = parent;
        child.insert_damage(ALL_DAMAGE);
        child.invalidate_layout_cache();
    }
}

fn reset_construction(node: &mut Node) {
    node.flags.reset_construction_flags();
    if let Some(el) = node.element_data_mut() {
        el.take_inline_layout();
        if matches!(el.special_data, SpecialElementData::TableRoot(_)) {
            el.special_data = SpecialElementData::None;
        }
    }
}

impl BaseDocument {
    // A flattened element isn't visited by resolve_layout_children_recursive.
    // Retire its old box here, before its children acquire new layout parents.
    pub(crate) fn discard_layout_box(&mut self, id: NodeId) {
        if let Some(el) = self.nodes[id].element_data_mut()
            && el.first_letter_layout.take().is_some()
            && let Some(letter) = el.first_letter.take()
        {
            self.remove_node_from_tree(letter);
        }
        // Flattened rows and inline spans still participate. Hidden nodes can
        // already have lost their styles, even when they never owned a box.
        if self.nodes[id].display_style().is_none() || !self.nodes[id].has_boxes() {
            self.forget_sticky(id);
        }
        let node = &mut self.nodes[id];
        if let Some(input) = node
            .element_data_mut()
            .and_then(ElementData::text_input_data_mut)
        {
            input.placeholder = None;
        }
        node.layout_parent.set(None);
        // A flattened row or row group owns the anonymous cells around its children.
        for anon in std::mem::take(&mut node.anonymous_blocks) {
            self.deallocate_anonymous_block(anon);
        }
        let node = &mut self.nodes[id];
        if node.layout_children.get_mut().take().is_none() {
            return;
        }
        self.reset_node_scroll_state(id);
        self.clear_hoisted_children(&self.nodes[id]);
        let node = &mut self.nodes[id];
        reset_construction(node);
        node.paint_children.get_mut().take();
        node.stacking_context = None;
        node.clipped_paint_children = None;
        node.sc_contribution_cache.get_mut().clear();
        if let Some(el) = node.element_data_mut() {
            el.layout_data = None;
            el.transform = None;
        }
    }
}

fn collect_layout_children_with_wrap(
    doc: &mut BaseDocument,
    container_node_id: NodeId,
    out: &mut LayoutChildren,
    wrap: Option<WrapContext>,
) {
    // Record the `display` the box is being constructed with
    if let Some(display) = doc.nodes[container_node_id].display_style() {
        if matches!(display.inside(), DisplayInside::Contents) {
            doc.discard_layout_box(container_node_id);
        }
        *doc.nodes[container_node_id].display_constructed_as_mut() = display;
    }

    reset_construction(&mut doc.nodes[container_node_id]);
    if let Some(legend) = doc.update_rendered_legend(container_node_id) {
        out.legend = Some(legend);
    }

    flush_pseudo_elements(doc, container_node_id);
    // Not in flush_inline_pseudos_recursive: an embedded block may keep its
    // layout and the letter style already cascaded on its span.
    flush_first_letter(doc, container_node_id);

    if let Some(el) = doc.nodes[container_node_id].data.downcast_element() {
        // Handle text inputs
        let tag_name = el.name.local.as_ref();
        if matches!(tag_name, "input" | "textarea") {
            let kind = el.input_type();
            if tag_name == "textarea" {
                create_text_editor(doc, container_node_id, true, false);
                return;
            } else if el.is_text_input() {
                let is_password = kind == Some("password");
                create_text_editor(doc, container_node_id, false, is_password);
                return;
            } else if matches!(kind, Some("checkbox" | "radio")) {
                create_checkbox_input(doc, container_node_id);
                return;
            }
        }

        #[cfg(feature = "svg")]
        if matches!(tag_name, "svg") {
            // Remove contruction damage from subtree
            doc.iter_subtree_mut(container_node_id, |id: NodeId, doc: &mut BaseDocument| {
                doc.nodes[id].remove_damage(CONSTRUCT_BOX | CONSTRUCT_DESCENDENT | CONSTRUCT_FC);
            });

            let size = guess_inline_svg_size(doc, container_node_id);
            let data = inline_svg_data(parse_inline_svg(doc, container_node_id, size));
            match size {
                Some(size) => doc.inline_svg_sizes.insert(container_node_id, size),
                None => doc.inline_svg_sizes.remove(&container_node_id),
            };
            doc.nodes[container_node_id]
                .element_data_mut()
                .unwrap()
                .special_data = data;
            return;
        }
    }

    // Skip further construction if the node has no children or psuedo-children
    {
        let node = &doc.nodes[container_node_id];
        if node.children.is_empty()
            && node.before().is_none()
            && node.after().is_none()
            && node.split_inlines().is_empty()
            && !node.has_marker()
            && !(*node.display_constructed_as() == Display::Table
                && doc.quirks_mode() == crate::QuirksMode::Quirks)
        {
            return;
        }
    }

    let container_display = doc.nodes[container_node_id].display_style().unwrap_or(
        match doc.nodes[container_node_id].data.kind() {
            NodeKind::AnonymousBlock => Display::Block,
            _ => Display::Inline,
        },
    );

    match container_display.inside() {
        DisplayInside::None => {}
        DisplayInside::Contents => {
            doc.nodes[container_node_id]
                .remove_damage(CONSTRUCT_BOX | CONSTRUCT_DESCENDENT | CONSTRUCT_FC);
            // display:contents is transparent for box generation: hoist the
            // children THEMSELVES (not their layout children) into the
            // parent, recursing only through nested contents nodes.
            push_hoisted_children_and_pseudos(doc, container_node_id, out, wrap);
        }
        DisplayInside::Flex | DisplayInside::Grid | DisplayInside::GridLanes => {
            // ::before/::after pseudos must be checked too: a pseudo with
            // display:contents hoists its text content into the container.
            let container = &doc.nodes[container_node_id];
            let has_text_node_or_contents = container
                .children
                .iter()
                .copied()
                .chain(container.before())
                .chain(container.after())
                .map(|child_id| &doc.nodes[child_id])
                .any(|child| {
                    let display = child.display_style().unwrap_or(Display::inline());
                    let node_kind = child.data.kind();
                    display.inside() == DisplayInside::Contents || node_kind == NodeKind::Text
                });

            if !has_text_node_or_contents {
                push_non_whitespace_children_and_pseudos(
                    &mut out.children,
                    &doc.nodes[container_node_id],
                );
            } else {
                collect_complex_layout_children(
                    doc,
                    container_node_id,
                    out,
                    ChildFlow::FlexOrGrid,
                    text_item_needs_wrap,
                );
            }

            // Flex/grid items are laid out in order-modified document order.
            sort_layout_children_by_order(&doc.nodes, &mut out.children);
        }

        DisplayInside::Table => {
            let (table_context, tlayout_children) = build_table_context(doc, container_node_id);
            #[allow(clippy::arc_with_non_send_sync)]
            let data = SpecialElementData::TableRoot(Arc::new(table_context));
            doc.nodes[container_node_id]
                .flags
                .insert(NodeFlags::IS_TABLE_ROOT);
            doc.nodes[container_node_id]
                .data
                .downcast_element_mut()
                .unwrap()
                .special_data = data;
            out.extend(&tlayout_children, doc);
        }

        // Flow, FlowRoot and TableCell, plus internal table displays (row,
        // row group, column, ...) without a table around them. The latter are
        // laid out as flow containers, which crucially ensures
        // their text children get wrapped rather than being pushed as bare
        // layout children (text nodes carry no style and cannot be laid out
        // as block/flex/grid items).
        _ => {
            let mut classification = FlowClassification::default();
            classify_flow_children(doc, container_node_id, &mut classification);

            if doc.nodes[container_node_id]
                .display_style()
                .is_some_and(|display| display.is_inline_flow())
                && !doc.nodes[container_node_id].is_inline_box_element()
                && !classification.all_inline
            {
                doc.nodes[container_node_id]
                    .flags
                    .insert(NodeFlags::IS_SPLIT_INLINE);
            }

            // An anonymous block can be there for the edges of the inline boxes around it only
            let has_edges = !doc.nodes[container_node_id].split_inlines().is_empty();
            // A marker makes a line even if it is the only content
            let has_marker = doc.nodes[container_node_id].has_marker();
            let starts_with_marker = (doc.nodes[container_node_id].list_item())
                .is_some_and(|item| matches!(item.position, ListItemLayoutPosition::Inside));
            if classification.all_out_of_flow && !has_edges && !has_marker {
                // Contents-transparent: a display:contents child may be
                // holding the out-of-flow elements (otherwise the contents
                // node itself would be pushed as a layout box).
                let wrap = Some(WrapContext {
                    container_node_id,
                    needs_wrap: text_item_needs_wrap,
                });
                return push_hoisted_children_and_pseudos(doc, container_node_id, out, wrap);
            }

            // TODO: fix display:contents
            if classification.all_inline {
                let existing_layout = doc.nodes[container_node_id]
                    .element_data_mut()
                    .and_then(|el| el.inline_layout_data.take());
                let layout = existing_layout.unwrap_or_else(|| Box::new(TextLayout::new()));

                // Queue node for inline layout construction. Deferring construction of inline layouts to a
                // dedicated phase allows us to multithread the expensive text shaping step.
                doc.deferred_construction_nodes.push(ConstructionTask {
                    node_id: container_node_id,
                    data: ConstructionTaskData::InlineLayout(layout),
                });
                doc.nodes[container_node_id]
                    .flags
                    .insert(NodeFlags::IS_INLINE_ROOT);

                find_inline_layout_embedded_boxes(doc, container_node_id, &mut out.children);
                return;
            }

            // If the children are either all inline or all block then simply return the regular children
            // as the layout children
            if classification.all_block
                & !classification.has_contents
                & !classification.has_table_part
                & !starts_with_marker
            {
                return push_non_whitespace_children_and_pseudos(
                    &mut out.children,
                    &doc.nodes[container_node_id],
                );
            } else if classification.all_inline & !classification.has_contents {
                return push_children_and_pseudos(&mut out.children, &doc.nodes[container_node_id]);
            }

            if starts_with_marker {
                out.create_anonymous_block(container_node_id, doc);
                let block = out.anonymous_block_id.unwrap();
                doc.nodes[block].flags.insert(NodeFlags::HOLDS_MARKER);
            }
            collect_complex_layout_children(
                doc,
                container_node_id,
                out,
                ChildFlow::Block,
                block_item_needs_wrap,
            );
        }
    }
}

/// Extract the text generated by a pseudo-element's `content` property
/// (only string content items, counters and quotes are currently supported;
/// other item types are skipped).
fn pe_content_text(
    node: &Node,
    idx: usize,
    style: &style::properties::ComputedValues,
) -> Option<String> {
    if idx == 1
        && let Some(alt) = node.alt_fallback()
    {
        return Some(alt.to_owned());
    }
    let counters = (node.element_data()).and_then(|element| element.pseudo_counters.as_ref());
    if let Some(text) = counters.and_then(|counters| counters[idx].text.clone()) {
        return Some(text);
    }
    match &style.get_counters().content {
        Content::Items(item_data) => {
            let items = &item_data.items[0..item_data.alt_start];
            let mut text = String::new();
            let mut has_string = false;
            for item in items {
                // TODO: other types of content
                if let ContentItem::String(owned_str) = item {
                    text.push_str(owned_str);
                    has_string = true;
                }
            }
            has_string.then_some(text)
        }
        _ => None,
    }
}

pub(super) fn flush_pseudo_elements(doc: &mut BaseDocument, node_id: NodeId) {
    let (before_style, after_style, before_node_id, after_node_id) = {
        let node = &doc.nodes[node_id];

        let before_node_id = node.before();
        let after_node_id = node.after();

        // Note: yes these are kinda backwards
        let style_data = node.try_stylo_element_data().and_then(|s| s.get());
        let mut before_style = style_data
            .as_ref()
            .and_then(|d| d.styles.pseudos.as_array()[1].clone());
        // Use a generated inline for the alternative, not DOM text or an atomic box.
        if node.alt_fallback().is_some()
            && let Some(parent) = node.primary_styles()
        {
            before_style = Some(doc.stylist.style_for_anonymous::<BlitzNode>(
                &StylesheetGuards::same(&doc.guard.read()),
                &style::selector_parser::PseudoElement::ServoAnonymousBox,
                &parent,
            ));
        }
        let after_style = style_data
            .as_ref()
            .and_then(|d| d.styles.pseudos.as_array()[0].clone());

        (before_style, after_style, before_node_id, after_node_id)
    };

    // Sync pseudo element
    // TODO: Make incremental
    for (idx, pe_style, pe_node_id) in [
        (1, before_style, before_node_id),
        (0, after_style, after_node_id),
    ] {
        // Delete psuedo element if it exists but shouldn't
        if let (Some(pe_node_id), None) = (pe_node_id, &pe_style) {
            doc.remove_and_drop_pe(pe_node_id);
            let node = &mut doc.nodes[node_id];
            node.set_pe_by_index(idx, None);
            node.insert_damage(ALL_DAMAGE);
        }

        // Create pseudo element if it should exist but doesn't
        if let (None, Some(pe_style)) = (pe_node_id, &pe_style) {
            let new_node_id = doc.create_node(NodeData::AnonymousBlock(Box::new(
                ElementData::new(DUMMY_NAME, Vec::new()),
            )));
            doc.nodes[new_node_id].parent = Some(node_id);
            doc.nodes[new_node_id].layout_parent.set(Some(node_id));
            if doc.nodes[node_id].flags.contains(NodeFlags::IS_IN_DOCUMENT) {
                doc.nodes[new_node_id]
                    .flags
                    .insert(NodeFlags::IS_IN_DOCUMENT);
            }

            if let Some(text) = pe_content_text(&doc.nodes[node_id], idx, pe_style) {
                let text_node_id = doc.create_text_node(&text);
                doc.nodes[text_node_id].parent = Some(new_node_id);
                doc.nodes[new_node_id].children.push(text_node_id);
            }

            doc.nodes[new_node_id].record_out_of_flow(pe_style);
            let mut element_data = StyloElementData::default();
            element_data.styles.primary = Some(pe_style.clone());
            element_data.set_restyled();
            element_data.damage = ALL_DAMAGE;
            *doc.nodes[new_node_id]
                .stylo_element_data_mut()
                .ensure_init_mut() = element_data;

            let node = &mut doc.nodes[node_id];
            node.set_pe_by_index(idx, Some(new_node_id));
            node.insert_damage(ALL_DAMAGE);

            doc.note_sticky(
                new_node_id,
                pe_style.clone_position() == PositionProperty::Sticky,
            );
            doc.pending_style_image_nodes.push(new_node_id);
        }

        // Else: Update psuedo element
        if let (Some(pe_node_id), Some(pe_style)) = (pe_node_id, pe_style) {
            doc.note_sticky(
                pe_node_id,
                pe_style.clone_position() == PositionProperty::Sticky,
            );
            // Sync the pseudo-element's text node with its `content` style, which
            // may have changed (e.g. `details[open] summary::after { content: ... }`).
            //
            // Note: this deliberately compares the text itself rather than relying on
            // the style-pointer comparison below, as the pseudo-element's style may
            // already have been updated by `sync_pseudo_element_styles` during the
            // style traversal without the text having been updated.
            let new_text = pe_content_text(&doc.nodes[node_id], idx, &pe_style);
            let existing_text_node_id = doc.nodes[pe_node_id]
                .children
                .first()
                .copied()
                .filter(|&child_id| doc.nodes[child_id].is_text_node());
            match (existing_text_node_id, new_text) {
                (Some(text_node_id), Some(new_text)) => {
                    let text_data = doc.nodes[text_node_id].text_data_mut().unwrap();
                    if text_data.content != new_text {
                        text_data.content = new_text;
                        doc.nodes[node_id].insert_damage(ALL_DAMAGE);
                    }
                }
                (None, Some(new_text)) => {
                    let text_node_id = doc.create_text_node(&new_text);
                    doc.nodes[text_node_id].parent = Some(pe_node_id);
                    doc.nodes[pe_node_id].children.push(text_node_id);
                    doc.nodes[node_id].insert_damage(ALL_DAMAGE);
                }
                (Some(text_node_id), None) => {
                    doc.nodes[pe_node_id]
                        .children
                        .retain(|&child_id| child_id != text_node_id);
                    doc.remove_node_from_tree(text_node_id);
                    doc.nodes[node_id].insert_damage(ALL_DAMAGE);
                }
                (None, None) => {}
            }

            // The text of the pseudo-element is built again, so that it has to be laid out. The
            // node can be an undamaged box in the inline content of the one being constructed.
            doc.nodes[node_id].invalidate_layout_cache();
            doc.nodes[pe_node_id].record_out_of_flow(&pe_style);
            let mut node_styles = doc.nodes[pe_node_id]
                .try_stylo_element_data_mut()
                .and_then(|s| s.get_mut());
            let node_styles = &mut node_styles.as_mut().unwrap();
            node_styles.damage.insert(ALL_DAMAGE);
            let primary_styles = &mut node_styles.styles.primary;

            if !std::ptr::eq(&**primary_styles.as_ref().unwrap(), &*pe_style) {
                *primary_styles = Some(pe_style);
                node_styles.set_restyled();
                doc.pending_style_image_nodes.push(pe_node_id);
            }
        }

        if let Some(pe_node_id) = doc.nodes[node_id].pe_by_index(idx) {
            doc.set_pseudo_marker(node_id, idx, pe_node_id);
        }
    }
}

/// Only allocated on the first-line path of a matched rule.
#[derive(Default)]
pub(crate) struct FirstLetterLayout {
    parent: Option<NodeId>,
    pub target: Option<(NodeId, std::ops::Range<usize>, NodeId)>,
}

fn letter_layout(node: &Node) -> Option<&FirstLetterLayout> {
    node.element_data()?.first_letter_layout.as_deref()
}

fn is_block_container(display: Display) -> bool {
    matches!(
        (display.outside(), display.inside()),
        (
            DisplayOutside::Block | DisplayOutside::TableCaption,
            DisplayInside::Flow
        ) | (_, DisplayInside::FlowRoot | DisplayInside::TableCell)
    )
}

fn flush_first_letter(doc: &mut BaseDocument, id: NodeId) {
    let node = &doc.nodes[id];
    let Some(el) = node.element_data() else {
        return;
    };
    let style = el
        .stylo_element_data
        .get()
        .and_then(|d| d.styles.pseudos.get(&PseudoElement::FirstLetter).cloned());
    if style.is_none() && el.first_letter_layout.is_none() {
        return;
    }
    let style = style.filter(|_| {
        node.display_style().is_some_and(is_block_container)
            && !matches!(el.name.local.as_ref(), "input" | "textarea")
    });
    let existing = node.first_letter();
    let inherited = letter_layout(node).and_then(|l| l.parent);
    if let Some(style) = style {
        let letter = existing.unwrap_or_else(|| {
            let letter = doc.create_node(NodeData::AnonymousBlock(Box::new(ElementData::new(
                DUMMY_NAME,
                Vec::new(),
            ))));
            doc.nodes[letter].parent = Some(id);
            doc.nodes[id].element_data_mut().unwrap().first_letter = Some(letter);
            letter
        });
        doc.nodes[letter]
            .stylo_element_data_mut()
            .ensure_init_mut()
            .styles
            .primary = Some(style);
    } else {
        if let Some(letter) = existing {
            doc.remove_node_from_tree(letter);
            doc.nodes[id].element_data_mut().unwrap().first_letter = None;
        }
        if inherited.is_none() {
            doc.nodes[id]
                .element_data_mut()
                .unwrap()
                .first_letter_layout = None;
            return;
        }
    }
    doc.nodes[id]
        .element_data_mut()
        .unwrap()
        .first_letter_layout
        .get_or_insert_with(Default::default)
        .target = None;
}

// Cascade outer to inner, starting with the actual span, not the block that matched.
fn style_first_letter(
    doc: &mut BaseDocument,
    root: NodeId,
    text: NodeId,
    range: std::ops::Range<usize>,
) {
    let mut rules = Vec::new();
    let mut current = Some(root);
    let mut outermost = root;
    while let Some(node) = current.and_then(|id| doc.nodes.get(id)) {
        rules.extend(node.first_letter());
        outermost = node.id;
        current = letter_layout(node).and_then(|l| l.parent);
    }
    let base = doc.nodes[text]
        .parent
        .and_then(|id| Some(doc.nodes[id].primary_styles()?.clone()));
    let (Some(&innermost), Some(mut style)) = (rules.first(), base) else {
        return;
    };
    for &id in rules.iter().rev() {
        let Some(inputs) = doc.nodes[id]
            .primary_styles()
            .map(|style| CascadeInputs::new_from_style(&style))
        else {
            return;
        };
        style = doc
            .stylist
            .compute_pseudo_element_style_with_inputs::<BlitzNode>(
                inputs,
                &PseudoElement::FirstLetter,
                &StylesheetGuards::same(&doc.guard.read()),
                Some(&style),
                None,
            );
        doc.nodes[id]
            .stylo_element_data_mut()
            .ensure_init_mut()
            .styles
            .primary = Some(style.clone());
    }
    if let Some(layout) = doc.nodes[root]
        .element_data_mut()
        .and_then(|el| el.first_letter_layout.as_mut())
    {
        layout.target = Some((text, range, innermost));
    }
    let mut current = doc.nodes[text].parent;
    while let Some(id) = current {
        let node = &mut doc.nodes[id];
        node.flags.insert(NodeFlags::ON_FIRST_LETTER_PATH);
        current = node.parent.filter(|_| id != outermost);
    }
}

/// Whether the `display: contents` node `node_id` holds in-flow inline content and nothing
/// block-level, looking through nested `display: contents` children and pseudo-elements.
fn contents_holds_only_inlines(doc: &BaseDocument, node_id: NodeId) -> bool {
    let mut classification = FlowClassification::default();
    classify_flow_children(doc, node_id, &mut classification);
    classification.all_inline && classification.has_inline_level
}

/// The kind of container whose children `collect_complex_layout_children` is collecting.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ChildFlow {
    /// A flow container: runs of text and inline-level children share an anonymous block.
    Block,
    /// A flex or grid container: every child is its own item and whitespace-only text is dropped.
    FlexOrGrid,
}

/// Handles the cases where there are text nodes or inline nodes that need to be wrapped in an anonymous block node
fn collect_complex_layout_children(
    doc: &mut BaseDocument,
    container_node_id: NodeId,
    out: &mut LayoutChildren,
    child_flow: ChildFlow,
    needs_wrap: fn(&Node, DisplayOutside, bool) -> bool,
) {
    doc.iter_children_and_pseudos_mut(container_node_id, |child_id, doc| {
        // Get node kind (text, element, comment, etc)
        let child_node_kind = doc.nodes[child_id].data.kind();

        // Get Display style. Default to inline because nodes without styles are probably text nodes
        let contains_block = doc.nodes[child_id].is_or_contains_block();
        let child_display = &doc.nodes[child_id]
            .display_style()
            .unwrap_or(Display::inline());
        let display_inside = child_display.inside();
        let display_outside = if contains_block {
            DisplayOutside::Block
        } else {
            child_display.outside()
        };

        let is_whitespace_node = doc.nodes[child_id].is_whitespace_node();

        // Skip comment nodes. Note that we do *not* skip `Display::None` nodes as they may need to be hidden.
        // Taffy knows how to deal with `Display::None` children.
        //
        // Also hide all-whitespace flexbox children as these should be ignored, unless they continue the
        // text of an item
        if child_node_kind == NodeKind::Comment
            || (child_flow == ChildFlow::FlexOrGrid
                && is_whitespace_node
                && !out.has_open_anon_block(doc))
        {
            // return;
        } else if display_inside == DisplayInside::Contents {
            // A `display: contents` node in block flow that holds only inline
            // content goes into the anonymous block whole, so that its text
            // keeps the style it inherits from the node.
            if child_flow == ChildFlow::Block && contents_holds_only_inlines(doc, child_id) {
                out.push_wrapped(container_node_id, child_id, doc);
            }
            // Otherwise recurse into the node, wrapping hoisted text and inline
            // children as if they were direct children of this container
            else {
                let wrap = Some(WrapContext {
                    container_node_id,
                    needs_wrap,
                });
                collect_layout_children_with_wrap(doc, child_id, out, wrap)
            }
        }
        // A table part, or white space after one. Flex and grid items are never table parts.
        else if child_flow == ChildFlow::Block
            && out.push_into_anonymous_table(container_node_id, child_id, doc)
        {
        }
        // Push nodes that need wrapping into the current "anonymous block container".
        // If there is not an open one then we create one.
        else if needs_wrap(
            &doc.nodes[child_id],
            display_outside,
            out.has_open_anon_block(doc),
        ) {
            out.push_wrapped(container_node_id, child_id, doc);
        }
        // Else push the child directly (and close any open "anonymous block container")
        else {
            out.push(child_id, doc);
        }
    });

    // If anonymous block node only contains whitespace then delete it, else push it
    out.maybe_push_anon_block(doc);
}

fn create_text_editor(
    doc: &mut BaseDocument,
    input_element_id: NodeId,
    is_multiline: bool,
    is_password: bool,
) {
    use style::selector_parser::PseudoElement;

    let node = &doc.nodes[input_element_id];
    let placeholder = node
        .attr(local_name!("placeholder"))
        .filter(|text| {
            !text.is_empty()
                && node
                    .element_state()
                    .contains(style_dom::ElementState::PLACEHOLDER_SHOWN)
                && node
                    .display_style()
                    .is_some_and(|display| !display.is_none())
        })
        .and_then(|text| {
            let style = doc.lazy_pseudo_style(input_element_id, &PseudoElement::Placeholder)?;
            let text = if is_multiline {
                text.replace("\r\n", "\n").replace('\r', "\n")
            } else {
                text.replace(['\r', '\n'], "")
            };
            Some((text, style))
        });
    let node = &mut doc.nodes[input_element_id];
    let parley_style = node
        .primary_styles()
        .as_ref()
        .map(|s| stylo_to_parley::style(node.id, s))
        .unwrap_or_default();
    let alignment = node
        .primary_styles()
        .map(|s| stylo_to_parley::text_align(s.clone_text_align()))
        .unwrap_or(parley::layout::Alignment::Start);
    let base_direction = node
        .primary_styles()
        .map(|s| stylo_to_parley::base_direction(s.clone_direction(), s.clone_unicode_bidi()))
        .unwrap_or(parley::BaseDirection::Auto);

    if node.element_data().unwrap().text_input_data().is_none() {
        let initial_text = if is_multiline {
            node.text_content()
        } else {
            node.attr(local_name!("value")).unwrap_or("").to_string()
        };
        let mut text_input_data = TextInputData::new(is_multiline);
        text_input_data.editor.set_text(&initial_text);
        node.element_data_mut().unwrap().special_data =
            SpecialElementData::TextInput(text_input_data);

        // An input focused before its editor existed (e.g. focused before the first layout)
        // could not enable IME or snapshot its committed value when it was focused.
        if node.is_focussed() {
            doc.shell_provider.set_ime_enabled(true);
            doc.focused_input_committed_value = Some(initial_text);
        }
    }

    let text_input_data = node
        .element_data_mut()
        .unwrap()
        .text_input_data_mut()
        .unwrap();

    style_text_editor(
        &mut text_input_data.editor,
        parley_style,
        alignment,
        base_direction,
        is_multiline,
    );
    text_input_data.placeholder = placeholder.map(|(text, style)| {
        let mut editor = Box::new(parley_web::TextEditor::new(16.0));
        style_text_editor(
            &mut editor,
            stylo_to_parley::style(input_element_id, &style),
            alignment,
            base_direction,
            is_multiline,
        );
        let transform = stylo_to_parley::case_transform(&style);
        editor.set_text(
            parley_web::TextTransformer::default()
                .transform(&text, &transform, "", false)
                .0,
        );
        TextInputPlaceholder { editor, style }
    });
    text_input_data.set_scale(doc.viewport.scale());
    text_input_data.set_wrap_width(None);

    // This runs again when the `type` attribute changes, which is what masks or reveals the value.
    text_input_data
        .editor
        .driver(&mut doc.font_ctx.lock().unwrap(), &mut doc.layout_ctx)
        .set_masked(is_password);
}

fn style_text_editor(
    editor: &mut parley_web::TextEditor<TextBrush>,
    parley_style: parley::TextStyle<'static, 'static, TextBrush>,
    alignment: parley::Alignment,
    base_direction: parley::BaseDirection,
    is_multiline: bool,
) {
    let styles = editor.edit_styles();
    styles.retain(|_| false);
    styles.insert(StyleProperty::FontFamily(parley_style.font_family));
    styles.insert(StyleProperty::FontSize(parley_style.font_size));
    styles.insert(StyleProperty::FontWidth(parley_style.font_width));
    styles.insert(StyleProperty::FontStyle(parley_style.font_style));
    styles.insert(StyleProperty::FontWeight(parley_style.font_weight));
    styles.insert(StyleProperty::FontVariations(parley_style.font_variations));
    styles.insert(StyleProperty::FontFeatures(parley_style.font_features));
    styles.insert(StyleProperty::LineHeight(parley_style.line_height));
    styles.insert(StyleProperty::WordSpacing(parley_style.word_spacing));
    styles.insert(StyleProperty::LetterSpacing(parley_style.letter_spacing));
    styles.insert(StyleProperty::WordBreak(parley_style.word_break));
    styles.insert(StyleProperty::OverflowWrap(parley_style.overflow_wrap));
    // Even single-line controls need a finite width for text alignment.
    styles.insert(StyleProperty::TextWrapMode(if is_multiline {
        parley_style.text_wrap_mode
    } else {
        parley::TextWrapMode::NoWrap
    }));
    styles.insert(StyleProperty::WhiteSpaceCollapse(
        parley_style.white_space_collapse,
    ));
    styles.insert(StyleProperty::Brush(parley_style.brush));
    editor.set_alignment(alignment);
    editor.set_base_direction(base_direction);
}

fn create_checkbox_input(doc: &mut BaseDocument, input_element_id: NodeId) {
    let node = &mut doc.nodes[input_element_id];

    let element = &mut node.data.downcast_element_mut().unwrap();
    if !matches!(element.special_data, SpecialElementData::CheckboxInput(_)) {
        let checked = element.has_attr(local_name!("checked"));
        element.sync_checkedness(checked);
    }
}

/// Whether a node outside of a table needs an anonymous one around it
fn is_table_part(node: &Node) -> bool {
    let is_part = node.display_style().is_some_and(|display| {
        matches!(
            display.outside(),
            DisplayOutside::TableCaption | DisplayOutside::InternalTable
        )
    });
    is_part && node.element_data().is_some()
}

/// The last anonymous table in inline content, if no other box has come after it, and the white
/// space and comments since its last part
type OpenTable = Option<(NodeId, ThinVec<NodeId>)>;

/// Put a table part in inline content into an anonymous inline-level table, which it shares with
/// the parts before it.
fn push_into_inline_table(
    doc: &mut BaseDocument,
    node_id: NodeId,
    layout_children: &mut ThinVec<NodeId>,
    open_table: &mut OpenTable,
) {
    let (table, gap) = open_table.get_or_insert_with(|| {
        // The parent owns the table, as it does the anonymous cells of a table.
        let parent_id = doc.nodes[node_id].parent.unwrap();
        let table = doc.create_anonymous_box(parent_id, &PseudoElement::ServoTableWrapper);
        doc.nodes[parent_id].anonymous_blocks.push(table);
        // The new box carries damage, so the pass that clears it must come by.
        doc.nodes[parent_id].mark_damaged();
        layout_children.push(table);
        (table, ThinVec::new())
    });
    let children = &mut doc.nodes[*table].children;
    children.append(gap);
    children.push(node_id);
}

/// Find and return the "layout_children" (inline boxes) for an inline layout
/// without actually constructing the layout. This allows us to defer the expensive
/// construction of the Parley layout (which invokes text shaping) to a paralell phase.
pub(crate) fn find_inline_layout_embedded_boxes(
    doc: &mut BaseDocument,
    inline_context_root_node_id: NodeId,
    layout_children: &mut ThinVec<NodeId>,
) {
    flush_inline_pseudos_recursive(doc, inline_context_root_node_id);
    let mut first_letter =
        letter_layout(&doc.nodes[inline_context_root_node_id]).map(|_| inline_context_root_node_id);
    let mut open_table = None;

    iter_children_and_pseudos!(doc.nodes[inline_context_root_node_id], |child_id| {
        find_inline_layout_embedded_boxes_recursive(
            doc,
            inline_context_root_node_id,
            child_id,
            layout_children,
            &mut first_letter,
            &mut open_table,
        );
    });

    fn flush_inline_pseudos_recursive(doc: &mut BaseDocument, node_id: NodeId) {
        doc.iter_children_mut(node_id, |child_id, doc| {
            flush_pseudo_elements(doc, child_id);
            let display = doc.nodes[child_id]
                .display_style()
                .unwrap_or(Display::inline());
            let do_recurse = match (display.outside(), display.inside()) {
                (DisplayOutside::None, DisplayInside::Contents) => true,
                (DisplayOutside::Inline, DisplayInside::Flow) => {
                    !doc.nodes[child_id].is_inline_box_element()
                }
                (_, _) => false,
            };
            if do_recurse {
                flush_inline_pseudos_recursive(doc, child_id);
            }
        });
    }

    fn find_inline_layout_embedded_boxes_recursive(
        doc: &mut BaseDocument,
        parent_id: NodeId,
        node_id: NodeId,
        layout_children: &mut ThinVec<NodeId>,
        first_letter: &mut Option<NodeId>,
        open_table: &mut OpenTable,
    ) {
        let node = &mut doc.nodes[node_id];

        match &node.data {
            NodeData::Element(element_data) | NodeData::AnonymousBlock(element_data) => {
                // if the input type is hidden, hide it
                if element_data.input_type() == Some("hidden") {
                    if let Some((_, gap)) = open_table {
                        gap.push(node_id);
                    }
                    doc.discard_layout_box(node_id);
                    return;
                }

                let display = node.display_style().unwrap_or(Display::inline());

                let tag = &element_data.name.local;
                let child_parent = match (display.outside(), display.inside()) {
                    (DisplayOutside::None, DisplayInside::None) => {
                        // Like white space, it does not split a run of table parts
                        if let Some((_, gap)) = open_table {
                            gap.push(node_id);
                        }
                        None
                    }
                    (DisplayOutside::None, DisplayInside::Contents) => Some(parent_id),
                    (DisplayOutside::Inline, DisplayInside::Flow)
                        if !node.is_inline_box_element() =>
                    {
                        if *tag == local_name!("br") {
                            *first_letter = None;
                            None
                        } else {
                            Some(node_id)
                        }
                    }
                    _ => {
                        if first_letter.is_some() && in_flow(node) {
                            *first_letter = None;
                        }
                        if is_table_part(node) {
                            push_into_inline_table(doc, node_id, layout_children, open_table);
                            return;
                        }
                        *open_table = None;
                        layout_children.push(node_id);
                        return;
                    }
                };
                node.remove_damage(CONSTRUCT_DESCENDENT | CONSTRUCT_FC | CONSTRUCT_BOX);
                node.flags.remove(NodeFlags::ON_FIRST_LETTER_PATH);
                doc.discard_layout_box(node_id);
                if let Some(child_parent) = child_parent {
                    *open_table = None;
                    iter_children_and_pseudos!(doc.nodes[node_id], |child_id| {
                        find_inline_layout_embedded_boxes_recursive(
                            doc,
                            child_parent,
                            child_id,
                            layout_children,
                            first_letter,
                            open_table,
                        );
                    });
                    *open_table = None;
                }
            }
            NodeData::Comment { .. } | NodeData::Text(_) => {
                node.remove_damage(CONSTRUCT_DESCENDENT | CONSTRUCT_FC | CONSTRUCT_BOX);
                if matches!(node.data, NodeData::Comment { .. }) || node.is_whitespace_node() {
                    if let Some((_, gap)) = open_table {
                        gap.push(node_id);
                    }
                } else {
                    *open_table = None;
                }
                if let Some(root) = *first_letter
                    && let NodeData::Text(data) = &doc.nodes[node_id].data
                {
                    let text = &data.content;
                    let preserves_breaks = doc.nodes[parent_id].primary_styles().is_some_and(|s| {
                        stylo_to_parley::white_space_collapse(s.clone_white_space_collapse())
                            != parley::WhiteSpaceCollapse::Collapse
                    });
                    let found = parley_web::first_letter(text);
                    // A preserved break before the letter puts it on a later line.
                    let end = match &found {
                        FirstLetter::Unit(range) => range.end,
                        FirstLetter::NotYet => text.len(),
                        FirstLetter::OtherContent => 0,
                    };
                    if preserves_breaks && text[..end].contains(['\r', '\n']) {
                        *first_letter = None;
                    } else {
                        match found {
                            FirstLetter::Unit(range) => {
                                *first_letter = None;
                                style_first_letter(doc, root, node_id, range);
                            }
                            FirstLetter::OtherContent => *first_letter = None,
                            FirstLetter::NotYet => {}
                        }
                    }
                }
            }
            NodeData::Document(_) => unreachable!(),
        }
        doc.nodes[node_id].layout_parent.set(Some(parent_id));
    }
}
