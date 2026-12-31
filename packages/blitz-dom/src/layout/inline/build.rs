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
        InlineLayoutBox, InlineLayoutBoxKind, ListItemLayout, ListItemLayoutPosition, Marker,
        TextBrush, TextLayout,
    },
    text::parley::stylo_to_parley,
};
use parley_web::{CaseTransform, InlineBuilder, InlineBuilderScratch};

type Builder<'a> = InlineBuilder<'a, TextBrush>;
type Letter<'a> = Option<&'a (NodeId, std::ops::Range<usize>, NodeId)>;

// Parley 0.14 unions every ancestor's over/under with f32::max. Even a
// zero-height strut contributes a point above the baseline (half-leading).
// Missing extents are ignored by max, leaving the font metrics available
// to children for middle, text-top, sub and super alignment.
const NO_STRUT: parley::LineHeight = parley::LineHeight::Absolute(f32::NAN);

struct InlineBoxes<'a> {
    items: &'a mut Vec<InlineLayoutBox>,
    width: Option<f32>,
    needs_width: bool,
    image_quirk: bool,
    /// The anonymous tables in the content, by their first child
    tables: HashMap<NodeId, NodeId>,
    /// The last anonymous table, and the index of the next of its children, which are not boxes
    /// in the line themselves
    open_table: Option<(NodeId, usize)>,
}

fn has_inline_edges(node: &crate::Node, boxes: &mut InlineBoxes) -> bool {
    let style = node.layout_style();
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
    if let Some(style) = root_node_style.as_deref() {
        builder.set_base_direction(stylo_to_parley::base_direction(
            style.clone_direction(),
            style.clone_unicode_bidi(),
        ));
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
    };
    // The marker is a separate box, so words in the content don't continue from it.
    builder.push_word_boundary();
    text_layout.boxes.clear();
    let mut boxes = InlineBoxes {
        items: &mut text_layout.boxes,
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
    build_inline_children::<QUIRKS>(
        &mut builder,
        &mut boxes,
        nodes,
        root_node,
        inline_context_root_node_id,
        letter,
    );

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

        let text_transform = style
            .map(|s| stylo_to_parley::case_transform(s))
            .unwrap_or(CaseTransform::NONE);

        match &node.data {
            NodeData::Element(element_data) | NodeData::AnonymousBlock(element_data) => {
                // if the input type is hidden, hide it
                if *element_data.name.local == *"input" {
                    if let Some("hidden") = element_data.attr(local_name!("type")) {
                        return;
                    }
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
                        let edges = QUIRKS && style.is_some() && has_inline_edges(node, boxes);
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
                        } else if edges
                            || node.before().is_some()
                            || !node.children.is_empty()
                            || node.after().is_some()
                        {
                            let mut style = style
                                .map(|s| stylo_to_parley::style(node.id, s))
                                .unwrap_or_else(|| parley::TextStyle {
                                    white_space_collapse: WhiteSpaceCollapse::Collapse,
                                    ..Default::default()
                                });
                            let height = style.line_height;
                            let separate =
                                QUIRKS && !edges && needs_box_style(node, nodes, &style, letter);
                            if separate {
                                // Top/bottom start independent subtrees. Parley's
                                // Extents::or_zero also handles empty subtrees.
                                style.line_height = if style.vertical_align.alignment
                                    == parley::AlignmentBaseline::Baseline
                                {
                                    NO_STRUT
                                } else {
                                    parley::LineHeight::Absolute(0.)
                                };
                            }
                            builder.push_span(style, text_transform);
                            if separate {
                                builder.set_text_line_height(height);
                            }
                            let start = builder.text().len();
                            build_inline_children::<QUIRKS>(
                                builder, boxes, nodes, node, node_id, letter,
                            );
                            if edges && start == builder.text().len() {
                                // The fragment has no advance or source text. Treat it
                                // as a box, not copied text, in selection and innerText.
                                boxes.items.push(InlineLayoutBox {
                                    node_id,
                                    text_index: builder.push_empty_inline_box(),
                                    kind: InlineLayoutBoxKind::Inline,
                                });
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
