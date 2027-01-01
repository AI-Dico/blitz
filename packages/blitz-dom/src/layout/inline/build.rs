use blitz_traits::node_id::NodeId;
use markup5ever::local_name;
use parley::{FloatedBox, FontContext, InlineBox, LayoutContext, WhiteSpaceCollapse};
use std::collections::HashMap;
use style::dom::TDocument as _;
use style::{
    computed_values::position::T as PositionProperty,
    values::{
        computed::{Display, Float},
        specified::box_::{DisplayInside, DisplayOutside},
    },
};
use stylo_taffy::CopyStyleGetters;
use taffy::{CoreStyle as _, ResolveOrZero as _};

use crate::{
    NodeData,
    layout::list::BULLET_FONT_FAMILY,
    node::{
        InlineEdge, InlineLayoutBox, InlineLayoutBoxKind, ListItemLayout, ListItemLayoutPosition,
        Marker, TextBrush, TextLayout,
    },
    text::parley::stylo_to_parley,
};
use parley_web::{BidiEmbedding, CaseTransform, InlineBuilder, InlineBuilderScratch};

type Builder<'a> = InlineBuilder<'a, TextBrush>;
type Letter<'a> = Option<&'a (NodeId, std::ops::Range<usize>, NodeId)>;

// Parley 0.14 unions every ancestor's over/under with f32::max. Even a
// zero-height strut contributes a point above the baseline (half-leading).
// Missing extents are ignored by max, leaving the font metrics available
// to children for middle, text-top, sub and super alignment.
const NO_STRUT: parley::LineHeight = parley::LineHeight::Absolute(f32::NAN);

struct InlineBoxes<'a> {
    items: &'a mut Vec<InlineLayoutBox>,
    edges: &'a mut Vec<InlineEdge>,
    width: Option<f32>,
    needs_width: bool,
    image_quirk: bool,
    /// The anonymous tables in the content, by their first child
    tables: HashMap<NodeId, NodeId>,
    /// The last anonymous table, and the index of the next of its children, which are not boxes
    /// in the line themselves
    open_table: Option<(NodeId, usize)>,
}

/// Whether the margin, border or padding of an inline box at its start and at its end may have a
/// width. It depends on the style only, as the text is laid out before percentages are resolved.
pub(crate) fn edges_with_width(node: &crate::Node) -> [bool; 2] {
    let style = node.inline_box_style();
    let (margin, border, padding) = (style.margin(), style.border(), style.padding());
    let has_width =
        |raw: taffy::CompactLength| raw.is_plain_calc() || (!raw.is_auto() && raw.value() != 0.);
    let left = [
        margin.left.into_raw(),
        border.left.into_raw(),
        padding.left.into_raw(),
    ];
    let right = [
        margin.right.into_raw(),
        border.right.into_raw(),
        padding.right.into_raw(),
    ];
    let [left, right] = [left, right].map(|side| side.into_iter().any(has_width));
    if style.direction().is_rtl() {
        [right, left]
    } else {
        [left, right]
    }
}

/// The edges that an inline box needs in the text. Beside content of the other direction a start edge can
/// be where the end side is, and the other way round. So a box with only one of them needs both then.
fn edges_in_text(nodes: &crate::NodeTree, node: &crate::Node, is_embedded: bool) -> [bool; 2] {
    let edges = edges_with_width(node);
    if edges[0] == edges[1] {
        return edges;
    }
    let is_end = edges[1];
    let is_rtl = node.inline_box_style().direction().is_rtl();
    // Without a letter, the text around the box can decide
    let has_other = || letter_direction(nodes, node, is_end) != Some(Some(is_rtl));
    if is_embedded || embedding(node).is_some() || has_other() {
        [true; 2]
    } else {
        edges
    }
}

fn embedding(node: &crate::Node) -> Option<BidiEmbedding> {
    stylo_to_parley::bidi_embedding(&*node.primary_styles()?)
}

/// Whether the first or last letter in `node` is a right-to-left one. `unicode-bidi` on a box in `node` can
/// change that, which is `Some(None)`.
fn letter_direction(
    nodes: &crate::NodeTree,
    node: &crate::Node,
    last: bool,
) -> Option<Option<bool>> {
    let is_rtl = |c: char| {
        matches!(c, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}'
            | '\u{10800}'..='\u{10fff}' | '\u{1e800}'..='\u{1efff}')
    };
    if let NodeData::Text(text) = &node.data {
        let mut letters = text.content.chars().filter(|c| c.is_alphabetic());
        return if last {
            letters.next_back()
        } else {
            letters.next()
        }
        .map(|letter| Some(is_rtl(letter)));
    }
    let children = (node.before().into_iter())
        .chain(node.children.iter().copied())
        .chain(node.after());
    let direction = |id| match embedding(&nodes[id]) {
        Some(_) => Some(None),
        None => letter_direction(nodes, &nodes[id], last),
    };
    if last {
        children.rev().find_map(direction)
    } else {
        { children }.find_map(direction)
    }
}

fn push_edge(builder: &mut Builder, boxes: &mut InlineBoxes, node: &crate::Node, is_end: bool) {
    // Its width is set when it is laid out. The line has the height of the box that it is an edge
    // of, but the edge adds nothing to that, not even the point on the baseline that a box
    // without a height would (see `NO_STRUT`).
    let inline_box = InlineBox {
        id: InlineEdge::box_id(boxes.edges.len()),
        index: 0,
        width: 0.0,
        height: 0.0,
        baseline: Some(f32::NAN),
        vertical_align: Default::default(),
    };
    boxes.edges.push(InlineEdge {
        node_id: node.id,
        is_end,
        text_index: 0,
        is_left: !is_end,
        is_left_out: false,
    });
    if is_end {
        // The line may go on further than its room when it gets to such a margin. The direction of the
        // content can put either side here.
        let margin = node.inline_box_style().margin();
        let may_be_negative = [margin.left, margin.right].into_iter().any(|margin| {
            let margin = margin.into_raw();
            margin.is_plain_calc() || (!margin.is_auto() && margin.value() < 0.)
        });
        builder.push_end_edge(inline_box, may_be_negative);
    } else {
        builder.push_start_edge(inline_box);
    }
}

fn has_inline_edges(node: &crate::Node, boxes: &mut InlineBoxes) -> bool {
    let style = node.inline_box_style();
    let border = style
        .border()
        .resolve_or_zero(None, crate::layout::resolve_calc_value);
    let padding = style.padding();
    border.left != 0.
        || border.right != 0.
        || [padding.left, padding.right].into_iter().any(|v| {
            boxes.needs_width |= v.into_raw().tag() != taffy::CompactLength::LENGTH_TAG;
            v.resolve_or_zero(boxes.width, crate::layout::resolve_calc_value) > 0.
        })
}

fn needs_box_style(
    node: &crate::Node,
    nodes: &crate::NodeTree,
    style: &parley::TextStyle<'_, '_, TextBrush>,
    letter: Letter,
) -> bool {
    // A text-only span contributes only where its text survives collapsing.
    let mut has_child = node.before().is_some() || node.after().is_some();
    let text_edge = matches!(
        style.vertical_align.alignment,
        parley::AlignmentBaseline::TextTop | parley::AlignmentBaseline::TextBottom
    );
    for &id in node.children.iter() {
        match &nodes[id].data {
            NodeData::Text(text) => {
                // Text-edge alignment needs the span's real over/under. For
                // collapsible spaces we can only approximate the shift: whether
                // they survive isn't known until after the span has been built.
                if text_edge
                    && Builder::has_preserved_text(style.white_space_collapse, &text.content)
                {
                    return false;
                }
                has_child |= letter.is_some_and(|l| l.0 == id);
            }
            NodeData::Comment { .. } => {}
            _ => has_child = true,
        }
        if has_child && !text_edge {
            break;
        }
    }
    has_child
}

pub(crate) fn build_inline_layout_into(
    nodes: &crate::NodeTree,
    layout_ctx: &mut LayoutContext<TextBrush>,
    font_ctx: &mut FontContext,
    inline_scratch: &mut InlineBuilderScratch,
    text_layout: &mut TextLayout,
    scale: f32,
    inline_context_root_node_id: NodeId,
) {
    let mode = crate::stylo::BlitzNode(&nodes[inline_context_root_node_id]).quirks_mode();
    let build = match mode {
        crate::QuirksMode::NoQuirks => build_with_width::<false>,
        _ => build_with_width::<true>,
    };
    build(
        nodes,
        layout_ctx,
        font_ctx,
        inline_scratch,
        text_layout,
        (scale, None, mode, false),
        inline_context_root_node_id,
    );
}

pub(super) fn build_with_width<const QUIRKS: bool>(
    nodes: &crate::NodeTree,
    layout_ctx: &mut LayoutContext<TextBrush>,
    font_ctx: &mut FontContext,
    inline_scratch: &mut InlineBuilderScratch,
    text_layout: &mut TextLayout,
    (scale, width, mode, keep_strut): (f32, Option<f32>, crate::QuirksMode, bool),
    inline_context_root_node_id: NodeId,
) {
    // Get the inline context's root node's text styles
    let root_node = &nodes[inline_context_root_node_id];
    let root_node_style = root_node.primary_styles().or_else(|| {
        root_node
            .parent
            .and_then(|parent_id| nodes[parent_id].primary_styles())
    });

    let mut parley_style = root_node_style
        .as_ref()
        .map(|s| stylo_to_parley::style(inline_context_root_node_id, s))
        .unwrap_or_else(|| parley::TextStyle {
            white_space_collapse: WhiteSpaceCollapse::Collapse,
            ..Default::default()
        });

    let text_transform = root_node_style
        .as_deref()
        .map(|s| stylo_to_parley::case_transform(s))
        .unwrap_or(CaseTransform::NONE);

    let height = parley_style.line_height;
    // List items force strict line height; see https://github.com/whatwg/quirks/issues/38
    let omit_strut = QUIRKS
        && !keep_strut
        && !root_node_style
            .as_ref()
            .is_some_and(|s| s.clone_display().is_list_item());
    if omit_strut {
        parley_style.line_height = NO_STRUT;
        parley_style.vertical_align = parley::VerticalAlign::BASELINE;
    }
    let runs = layout_ctx.style_run_builder(font_ctx, scale, true);
    let mut builder = InlineBuilder::new(
        runs,
        inline_scratch,
        parley_style,
        text_transform,
        std::mem::take(&mut text_layout.text),
    );
    if omit_strut {
        builder.set_text_line_height(height);
    }
    // `unicode-bidi` is not inherited, but that of a block also applies to the lines in anonymous ones
    let mut block = root_node;
    while (block.is_anonymous_block() || block.is_split_inline())
        && let Some(parent) = block.parent_box()
    {
        block = parent;
    }
    let root_embedding = embedding(block);
    if let Some(style) = root_node_style.as_deref() {
        builder.set_base_direction(if root_embedding == Some(BidiEmbedding::PLAINTEXT) {
            parley::BaseDirection::Auto
        } else {
            stylo_to_parley::base_direction(style.clone_direction(), style.clone_unicode_bidi())
        });
    }

    // Render position-inside list items
    if let Some(ListItemLayout {
        marker,
        position: ListItemLayoutPosition::Inside,
        ..
    }) = root_node
        .element_data()
        .and_then(|el| el.list_item_data.as_deref())
    {
        let marker_id = inline_context_root_node_id.as_u64();
        // `::marker { unicode-bidi: isolate }` in the UA style sheet
        builder.push_modified_span(std::iter::empty(), CaseTransform::NONE);
        if let Some(style) = root_node_style.as_deref() {
            builder.embed_span(stylo_to_parley::bidi_isolate(style));
        }
        match marker {
            // Bullet glyphs live in the bundled bullet font. The position-outside
            // path already asks for it; without the same span here a marker like
            // disclosure-closed (U+25B8) falls back to the element's own font and
            // renders as a missing glyph.
            // The glyph stands in for one of the element's font, so it must not make the line
            // taller. The space is in that font and gives the line its height.
            Marker::Char(char) => {
                builder.push_modified_span(
                    [
                        parley::StyleProperty::FontFamily(BULLET_FONT_FAMILY.into()),
                        parley::StyleProperty::LineHeight(parley::LineHeight::Absolute(0.)),
                    ],
                    CaseTransform::NONE,
                );
                builder.push_generated_text(marker_id, char.encode_utf8(&mut [0u8; 4]));
                builder.pop_span();
                builder.push_generated_text(marker_id, " ");
            }
            Marker::String(str) => builder.push_generated_text(marker_id, str),
        }
        builder.pop_span();
    };
    // The marker is a separate box, so words in the content don't continue from it.
    builder.push_word_boundary();
    // The lines have the direction already, but an override also changes the order of the content
    if let Some(embedding) = root_embedding.filter(|embedding| embedding.is_override) {
        builder.embed_span(BidiEmbedding {
            is_isolate: false,
            ..embedding
        });
    }
    text_layout.boxes.clear();
    text_layout.edges.clear();
    let mut boxes = InlineBoxes {
        items: &mut text_layout.boxes,
        edges: &mut text_layout.edges,
        width,
        needs_width: false,
        image_quirk: QUIRKS && mode == crate::QuirksMode::Quirks && {
            let cell = root_node.text_overflow_block();
            cell.display_style()
                .is_some_and(|d| d.inside() == DisplayInside::TableCell)
                && cell.layout_style().size().width.is_auto()
        },
        tables: HashMap::new(),
        open_table: None,
    };

    let letter = root_node
        .element_data()
        .and_then(|el| el.first_letter_layout.as_ref())
        .and_then(|l| l.target.as_ref());
    // The content of an inline box that is split is in anonymous blocks, but still in the box
    let split_inlines = root_node.split_inlines();
    for &(id, [starts, _]) in split_inlines.iter().rev() {
        let node = &nodes[id];
        let has_edge = starts && edges_with_width(node)[0];
        push_box::<QUIRKS>(&mut builder, &mut boxes, nodes, node, has_edge, letter);
    }
    let span = (split_inlines.first()).map_or(inline_context_root_node_id, |&(id, _)| id);
    build_inline_children::<QUIRKS>(&mut builder, &mut boxes, nodes, root_node, span, letter);
    for &(id, [_, ends]) in &split_inlines {
        let node = &nodes[id];
        if ends && edges_with_width(node)[1] {
            push_edge(&mut builder, &mut boxes, node, true);
        }
        builder.pop_span();
    }

    if QUIRKS {
        text_layout.span_cb_flags.set(
            stylo_taffy::StyleFlags::SPAN_PERCENT_EDGES,
            boxes.needs_width,
        );
        text_layout.span_cb_flags.set(
            stylo_taffy::StyleFlags::CELL_IMAGE_MINIMUM,
            boxes.image_quirk,
        );
    }
    let (text, offset_map) = builder.build_into(&mut text_layout.layout);
    text_layout.text = text;
    text_layout.offset_map = offset_map;
    let edges = inline_scratch.edges();
    for (edge, (text_index, is_left)) in text_layout.edges.iter_mut().zip(edges) {
        edge.text_index = text_index;
        edge.is_left = is_left.unwrap_or_default();
        edge.is_left_out = is_left.is_none();
    }
    text_layout.bidi_controls.clear();
    (text_layout.bidi_controls).extend(inline_scratch.bidi_controls());
    return;

    fn build_inline_children<const QUIRKS: bool>(
        builder: &mut Builder,
        boxes: &mut InlineBoxes,
        nodes: &crate::NodeTree,
        node: &crate::Node,
        // The box that text directly in `node` belongs to.
        span: NodeId,
        letter: Letter,
    ) {
        for &id in &node.anonymous_blocks {
            if let Some(anonymous) = nodes.get(id)
                && (anonymous.display_style()).is_some_and(|d| d.inside() == DisplayInside::Table)
                && let Some(&first) = anonymous.children.first()
            {
                boxes.tables.insert(first, id);
            }
        }
        if let Some(before_id) = node.before() {
            build_inline_layout_recursive::<QUIRKS>(builder, boxes, nodes, before_id, span, letter);
        }
        for &child_id in node.children.iter() {
            build_inline_layout_recursive::<QUIRKS>(builder, boxes, nodes, child_id, span, letter);
        }
        if let Some(after_id) = node.after() {
            build_inline_layout_recursive::<QUIRKS>(builder, boxes, nodes, after_id, span, letter);
        }
    }

    /// Opens the span of a non-atomic inline box, with its start edge.
    fn push_box<const QUIRKS: bool>(
        builder: &mut Builder,
        boxes: &mut InlineBoxes,
        nodes: &crate::NodeTree,
        node: &crate::Node,
        has_start_edge: bool,
        letter: Letter,
    ) {
        let style = node.primary_styles();
        let style = style.as_ref();
        let edges = QUIRKS && style.is_some() && has_inline_edges(node, boxes);
        let text_transform = style
            .map(|s| stylo_to_parley::case_transform(s))
            .unwrap_or(CaseTransform::NONE);
        let mut style = style
            .map(|s| stylo_to_parley::style(node.id, s))
            .unwrap_or_else(|| parley::TextStyle {
                white_space_collapse: WhiteSpaceCollapse::Collapse,
                ..Default::default()
            });
        let height = style.line_height;
        let separate = QUIRKS && !edges && needs_box_style(node, nodes, &style, letter);
        if separate {
            // Top/bottom start independent subtrees. Parley's
            // Extents::or_zero also handles empty subtrees.
            style.line_height =
                if style.vertical_align.alignment == parley::AlignmentBaseline::Baseline {
                    NO_STRUT
                } else {
                    parley::LineHeight::Absolute(0.)
                };
        }
        builder.push_span(style, text_transform);
        if separate {
            builder.set_text_line_height(height);
        }
        if let Some(embedding) = embedding(node) {
            builder.embed_span(embedding);
        }
        if has_start_edge {
            push_edge(builder, boxes, node, false);
        }
    }

    /// Text directly in a `display: contents` element inherits from it, but no box with that
    /// style is around the text (and the element itself is not in an anonymous block that its
    /// children were put into). Opens a span with the style if `node` is such text.
    fn push_contents_style(
        builder: &mut Builder,
        nodes: &crate::NodeTree,
        node: &crate::Node,
        span: NodeId,
    ) -> bool {
        let Some(parent) = node.parent.map(|id| &nodes[id]) else {
            return false;
        };
        let is_contents = |d: Display| d.inside() == DisplayInside::Contents;
        let Some(style) = parent
            .primary_styles()
            .filter(|_| parent.display_style().is_some_and(is_contents))
        else {
            return false;
        };
        let text_style = parley::TextStyle {
            // Not inherited
            vertical_align: parley::VerticalAlign::BASELINE,
            ..stylo_to_parley::style(span, &style)
        };
        builder.push_span(text_style, stylo_to_parley::case_transform(&style));
        true
    }

    fn build_inline_layout_recursive<const QUIRKS: bool>(
        builder: &mut Builder,
        boxes: &mut InlineBoxes,
        nodes: &crate::NodeTree,
        node_id: NodeId,
        span: NodeId,
        letter: Letter,
    ) {
        // Table parts are in an anonymous table, together with the white space between them.
        let mut node_id = node_id;
        if let Some((table, next)) = boxes.open_table.take()
            && nodes[table].children.get(next) == Some(&node_id)
        {
            boxes.open_table = Some((table, next + 1));
            return;
        }
        if let Some(&table) = boxes.tables.get(&node_id) {
            boxes.open_table = Some((table, 1));
            node_id = table;
        }
        let node = &nodes[node_id];

        let style = node.primary_styles();
        let style = style.as_ref();

        match &node.data {
            NodeData::Element(element_data) | NodeData::AnonymousBlock(element_data) => {
                // if the input type is hidden, hide it
                if element_data.input_type() == Some("hidden") {
                    return;
                }

                let display = node.display_style().unwrap_or(Display::inline());
                let tag_name = &element_data.name.local;
                match (display.outside(), display.inside()) {
                    (DisplayOutside::None, DisplayInside::None) => {}
                    (DisplayOutside::None, DisplayInside::Contents) => {
                        build_inline_children::<QUIRKS>(builder, boxes, nodes, node, span, letter);
                    }
                    (DisplayOutside::Inline, DisplayInside::Flow)
                        if !node.is_inline_box_element() =>
                    {
                        let edge_widths = if style.is_some() {
                            edges_in_text(nodes, node, builder.is_embedded())
                        } else {
                            [false; 2]
                        };
                        if *tag_name == local_name!("br") {
                            let in_contents = push_contents_style(builder, nodes, node, span);
                            // TODO: update span id for br spans
                            if QUIRKS {
                                builder.push_quirks_line_break(node_id.as_u64());
                            } else {
                                builder.push_line_break(node_id.as_u64());
                            }
                            if in_contents {
                                builder.pop_span();
                            }
                        } else if QUIRKS && boxes.image_quirk && *tag_name == local_name!("wbr") {
                            // Keep the source boundary for §3.8, without inserting
                            // anything into the text used for real line breaking.
                            builder.push_text(node_id.as_u64(), "");
                        } else if edge_widths != [false; 2]
                            || node.before().is_some()
                            || !node.children.is_empty()
                            || node.after().is_some()
                            || embedding(node).is_some()
                        {
                            let [has_start, _] = edge_widths;
                            push_box::<QUIRKS>(builder, boxes, nodes, node, has_start, letter);
                            build_inline_children::<QUIRKS>(
                                builder, boxes, nodes, node, node_id, letter,
                            );
                            if edge_widths[1] {
                                push_edge(builder, boxes, node, true);
                            }
                            builder.pop_span();
                        }
                    }
                    (_, _) => {
                        let id = node_id.as_u64();
                        let position = style
                            .map(|s| s.clone_position())
                            .unwrap_or(PositionProperty::Static);
                        let float = style.map(|s| s.clone_float()).unwrap_or(Float::None);
                        let (kind, text_index) = if position.is_absolutely_positioned() {
                            (
                                InlineLayoutBoxKind::Absolute,
                                builder.push_out_of_flow_box(id),
                            )
                        } else if cfg!(feature = "floats") && float.is_floating() {
                            let floated_box = FloatedBox { id, index: 0 };
                            (
                                InlineLayoutBoxKind::Floated,
                                builder.push_floated_box(id, floated_box),
                            )
                        } else {
                            let inline_box = InlineBox {
                                id,
                                index: 0,
                                width: 0.0,
                                height: 0.0,
                                baseline: None,
                                vertical_align: style
                                    .map(|s| stylo_to_parley::vertical_align(s))
                                    .unwrap_or_default(),
                            };
                            (
                                InlineLayoutBoxKind::Inline,
                                builder.push_inline_box(id, inline_box),
                            )
                        };
                        boxes.items.push(InlineLayoutBox {
                            node_id,
                            text_index,
                            kind,
                        });
                    }
                };
            }
            NodeData::Text(data) => {
                let in_contents = push_contents_style(builder, nodes, node, span);
                if let Some((target, range, id)) = letter
                    && *target == node_id
                    && let Some(style) = nodes[*id].primary_styles()
                {
                    let mut letter_style = stylo_to_parley::style(span, &style);
                    letter_style.brush.first_letter = Some(*id);
                    builder.push_text_with_first_letter(
                        node_id.as_u64(),
                        &data.content,
                        range.clone(),
                        letter_style,
                        stylo_to_parley::case_transform(&style),
                    );
                } else {
                    builder.push_text(node_id.as_u64(), &data.content);
                }
                if in_contents {
                    builder.pop_span();
                }
            }
            NodeData::Comment { .. } => {
                // node.remove_damage(CONSTRUCT_DESCENDENT | CONSTRUCT_FC | CONSTRUCT_BOX);
            }
            NodeData::Document(_) => unreachable!(),
        }
    }
}
