use blitz_traits::node_id::NodeId;
use parley::{Cluster, ClusterSide, ContentWidths};

use super::TextBrush;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum InlineLayoutBoxKind {
    Inline,
    Floated,
    Absolute,
}

#[derive(Clone, Copy)]
pub(crate) struct InlineLayoutBox {
    pub node_id: NodeId,
    pub text_index: usize,
    pub kind: InlineLayoutBoxKind,
}

/// The start or end edge of a non-atomic inline box: its margin, border and padding there. It is
/// an inline box of the text layout, with an id that [`InlineEdge::index`] recognizes.
#[derive(Clone, Copy)]
pub(crate) struct InlineEdge {
    pub node_id: NodeId,
    pub is_end: bool,
    /// Where its U+FFFC characters start in the text.
    pub text_index: usize,
    /// Whether it is on the left of the content of the box.
    pub is_left: bool,
    /// Whether it is not in the layout, as it would change the order of the text around it. Its side of
    /// the box has no width then and is not drawn.
    pub is_left_out: bool,
}

impl InlineEdge {
    /// The length of an edge in the text.
    pub const TEXT_LEN: usize = parley_web::EDGE_LEN;
    /// The version of a node id that no node gets, as it takes too many reuses of one slot.
    const ID_VERSION: u64 = u32::MAX as u64;

    pub fn box_id(index: usize) -> u64 {
        (Self::ID_VERSION << 32) | index as u64
    }

    /// The index in [`TextLayout::edges`] of the edge with this inline box id, if it is one.
    pub fn index(box_id: u64) -> Option<usize> {
        (box_id >> 32 == Self::ID_VERSION).then_some(box_id as u32 as usize)
    }
}

#[derive(Clone, Default)]
pub struct TextLayout {
    pub text: String,
    pub content_widths: Option<ContentWidths>,
    pub layout: parley::layout::Layout<TextBrush>,
    pub(crate) boxes: Vec<InlineLayoutBox>,
    /// The edges of the non-atomic inline boxes in text order.
    pub(crate) edges: Vec<InlineEdge>,
    /// Where the characters for `unicode-bidi` start in the text, each time as many as for an edge.
    pub(crate) bidi_controls: Vec<usize>,
    /// Block-axis offset (in CSS px) of the line boxes from the top of the container's content
    /// box, as applied by `align-content`.
    pub block_offset: f32,
    /// The out-of-flow positions for which some inline span with an inline box below it is a
    /// containing block (as `SPAN_*_CB` flags). The inline root lays those boxes out in its place.
    /// Set by each `RunMode::PerformLayout` run of inline layout.
    pub span_cb_flags: stylo_taffy::StyleFlags,
    /// Offset (in physical CSS px) of the unrounded content box origin from the rounded one in
    /// `final_layout`. Paint draws text from the unrounded origin so that it keeps its sub-pixel
    /// position while box edges stay snapped. Set by the layout rounding pass.
    pub content_box_subpixel_offset: taffy::Point<f32>,
    /// The lines that `text-overflow` truncates and their marker. Set by each
    /// `RunMode::PerformLayout` run of inline layout and resolved against the scroll offset
    /// when painting.
    pub text_overflow: Option<Box<parley_web::text_overflow::TextOverflowLayout<TextBrush>>>,
    /// Maps DOM offsets in the formatting context to byte offsets in `text`.
    pub offset_map: TextOffsetMap,
}

impl TextLayout {
    pub fn new() -> Self {
        Default::default()
    }

    pub fn content_widths(&mut self) -> ContentWidths {
        *self
            .content_widths
            .get_or_insert_with(|| self.layout.calculate_content_widths())
    }

    /// The floats, without the negative end margins, which Parley gets as floated boxes too.
    #[cfg(feature = "floats")]
    pub(crate) fn floats(&self) -> impl Iterator<Item = &parley::FloatedBox> {
        (self.layout.floated_boxes()).filter(|float| InlineEdge::index(float.id).is_none())
    }

    /// The edge that the inline box with this id is, if it is not an atomic inline.
    pub(crate) fn edge(&self, box_id: u64) -> Option<&InlineEdge> {
        self.edges.get(InlineEdge::index(box_id)?)
    }

    /// The node that an inline box of the layout belongs to: the atomic inline that it stands for,
    /// or the box that it is an edge of.
    pub fn inline_box_node(&self, box_id: u64) -> NodeId {
        self.edge(box_id)
            .map_or(NodeId::from_u64(box_id), |edge| edge.node_id)
    }

    /// Whether `byte_index` of `text` is in the characters for `unicode-bidi`.
    pub(crate) fn is_bidi_control(&self, byte_index: usize) -> bool {
        self.bidi_controls
            .partition_point(|&start| start <= byte_index)
            .checked_sub(1)
            .is_some_and(|i| byte_index < self.bidi_controls[i] + InlineEdge::TEXT_LEN)
    }

    /// The cluster next to the characters for `unicode-bidi` if `hit` is one of these. They have no
    /// width, so that is what is at the same point. A line can have nothing else though.
    pub(crate) fn beside_bidi_controls<'a>(
        &self,
        hit: (Cluster<'a, TextBrush>, ClusterSide),
    ) -> (Cluster<'a, TextBrush>, ClusterSide) {
        let is_control = |it: &Cluster<'a, TextBrush>| self.is_bidi_control(it.text_range().start);
        if !is_control(&hit.0) {
            return hit;
        }
        let line = hit.0.path().line_index();
        let is_on_line = |it: &Cluster<'a, TextBrush>| it.path().line_index() == line;
        let mut next = hit.0.next_visual().filter(is_on_line);
        while let Some(cluster) = next {
            if !is_control(&cluster) {
                return (cluster, ClusterSide::Left);
            }
            next = cluster.next_visual().filter(is_on_line);
        }
        let mut previous = hit.0.previous_visual().filter(is_on_line);
        while let Some(cluster) = previous {
            if !is_control(&cluster) {
                return (cluster, ClusterSide::Right);
            }
            previous = cluster.previous_visual().filter(is_on_line);
        }
        hit
    }

    /// Whether `byte_index` of `text` is in an edge of an inline box.
    pub(crate) fn is_edge_char(&self, byte_index: usize) -> bool {
        self.edges
            .partition_point(|edge| edge.text_index <= byte_index)
            .checked_sub(1)
            .is_some_and(|i| byte_index < self.edges[i].text_index + InlineEdge::TEXT_LEN)
    }

    /// Whether `byte_index` of `text` is a U+FFFC character that stands in for an in-flow
    /// inline box or an edge of one, or for `unicode-bidi`.
    pub fn is_inline_box_char(&self, byte_index: usize) -> bool {
        self.text
            .get(byte_index..)
            .is_some_and(|rest| rest.starts_with(INLINE_BOX_CHAR))
            && (self.is_edge_char(byte_index)
                || self.is_bidi_control(byte_index)
                || (self.boxes.iter())
                    .any(|b| b.text_index == byte_index && b.kind == InlineLayoutBoxKind::Inline))
    }

    /// The byte index in `text` of the U+FFFC character that stands in for `node_id`, if it is
    /// an in-flow inline box of this layout.
    pub fn inline_box_char_index(&self, node_id: NodeId) -> Option<usize> {
        self.boxes
            .iter()
            .find(|b| b.node_id == node_id && b.kind == InlineLayoutBoxKind::Inline)
            .map(|b| b.text_index)
    }

    /// The byte index and node id of each box in document order.
    pub fn boxes_in_document_order(&self) -> impl Iterator<Item = (usize, NodeId)> + '_ {
        self.boxes.iter().map(|b| (b.text_index, b.node_id))
    }
}

pub use parley_web::{INLINE_BOX_CHAR, TextOffsetMap};

impl std::fmt::Debug for TextLayout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "TextLayout")
    }
}
