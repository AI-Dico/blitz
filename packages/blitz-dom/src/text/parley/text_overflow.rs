//! `text-overflow`: which lines of an inline formatting context get a marker.

use blitz_traits::node_id::NodeId;
use parley_web::text_overflow::{TextOverflowLayout, overflowing_lines, shape_marker};
use style::values::computed::Overflow;
use style::values::specified::box_::DisplayInside;
use style::values::specified::text::TextOverflowSide;
use stylo_taffy::CopyStyleGetters as _;

use super::{InlineEdge, TextBrush, TextLayout, stylo_to_parley};
use crate::{BaseDocument, Node};

impl Node {
    /// Only an anonymous wrapper borrows its parent's overflow, not a generated box.
    pub fn text_overflow_block(&self) -> &Node {
        if self.is_anonymous()
            && let Some(parent) = self.parent_node()
            && parent.before() != Some(self.id)
            && parent.after() != Some(self.id)
        {
            return parent.unsplit_container();
        }
        self
    }
}

impl BaseDocument {
    /// The `text-overflow` record of an inline root whose lines were broken at `width` (in
    /// layout units), or `None` if no line gets a marker.
    pub(crate) fn compute_text_overflow(
        &mut self,
        node_id: NodeId,
        text_layout: &TextLayout,
        width: f32,
        scale: f32,
    ) -> Option<Box<TextOverflowLayout<TextBrush>>> {
        let layout = &text_layout.layout;
        // The property applies to the block container. For the anonymous block that wraps inline
        // content next to block siblings that is the parent. The anonymous wrappers around the
        // text of flex and grid containers do not qualify.
        let owner = self.nodes[node_id].text_overflow_block();
        let owner_id = owner.id;
        let styles = owner.primary_styles()?;
        if owner_id != node_id
            && !matches!(
                styles.clone_display().inside(),
                DisplayInside::Flow | DisplayInside::FlowRoot | DisplayInside::TableCell
            )
        {
            return None;
        }

        // Only boxes that clip their inline overflow get a marker.
        if styles.get_box().overflow_x == Overflow::Visible {
            return None;
        }

        // Only the inline-end marker is implemented. Stylo stores a single value as
        // `(clip, value)` with logical sides, and two values as physical `(left, right)`.
        let text_overflow = &styles.get_text().text_overflow;
        let end_side = if layout.is_rtl() && !text_overflow.sides_are_logical {
            &text_overflow.first
        } else {
            &text_overflow.second
        };
        let marker_text = match end_side {
            TextOverflowSide::Clip => return None,
            TextOverflowSide::Ellipsis => "\u{2026}",
            TextOverflowSide::String(string) => string.as_ref(),
        };

        let lines = overflowing_lines(layout, width);
        if lines.is_empty() {
            return None;
        }

        // The marker is styled by the block container, not by the text it replaces.
        let parley_style = stylo_to_parley::style(owner_id, &styles);
        let marker = {
            let mut font_ctx = self.font_ctx.lock().unwrap();
            // Grow from the visible end with some shaping context. Bound even zero-width
            // markers, which could otherwise retain an arbitrary layout per box.
            let mut limit = 32;
            let mut suffix = false;
            loop {
                let sample = if suffix {
                    marker_text
                        .char_indices()
                        .rev()
                        .nth(limit - 1)
                        .map(|(i, _)| &marker_text[i..])
                } else {
                    marker_text
                        .char_indices()
                        .nth(limit)
                        .map(|(i, _)| &marker_text[..i])
                }
                .unwrap_or(marker_text);
                let marker = shape_marker(
                    &mut font_ctx,
                    &mut self.layout_ctx,
                    &parley_style,
                    scale,
                    true,
                    sample,
                );
                if sample.len() == marker_text.len() {
                    break marker;
                }
                // A marker whose direction differs from the paragraph shows its suffix.
                if limit == 32 && !suffix && marker.is_rtl() != layout.is_rtl() {
                    suffix = true;
                    continue;
                }
                if limit == 4096 || marker.full_width() > width + parley_style.font_size * scale {
                    break marker;
                }
                limit *= 2;
            }
        };

        Some(Box::new(TextOverflowLayout {
            max_width: width,
            is_rtl: layout.is_rtl(),
            marker,
            lines,
            edges: layout
                .inline_boxes()
                .filter(|inline_box| InlineEdge::index(inline_box.id).is_some())
                .map(|inline_box| inline_box.index)
                .collect(),
        }))
    }
}
