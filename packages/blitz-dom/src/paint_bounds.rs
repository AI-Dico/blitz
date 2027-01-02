//! Bounds of what a box paints, for leaving out boxes that are out of view. They can be larger than
//! needed but not smaller: text, shadows, outlines and filters reach out of the border box, and that
//! is not scrollable overflow.

use kurbo::Rect;
use parley::PositionedLayoutItem;
use style::properties::ComputedValues;
use style::values::computed::{CSSPixelLength, LengthPercentage, OutlineStyle};
use style::values::generics::effects::Filter;
use style::values::generics::text::GenericTextDecorationLength;

use crate::layout::inline::padded_fragments;
use crate::node::{ListItemLayoutPosition, Node, NodeFlags, TextLayout};

/// How far a blur reaches, as a multiple of its radius (which is two standard deviations)
const BLUR_REACH: f32 = 2.0;

fn shadow_reach(x: f32, y: f32, blur: f32) -> f32 {
    x.abs().max(y.abs()) + blur * BLUR_REACH
}

/// How far the shadows and the outline of a box reach out of it, in CSS pixels
fn box_reach(style: &ComputedValues) -> f32 {
    let outline = style.get_outline();
    let has_outline =
        matches!(outline.outline_style, OutlineStyle::BorderStyle(it) if !it.none_or_hidden());
    let outline = if has_outline {
        outline.outline_width.0.to_f32_px() + outline.outline_offset.to_f32_px().max(0.0)
    } else {
        0.0
    };
    let shadows = style.get_effects().box_shadow.0.iter();
    shadows
        .filter(|shadow| !shadow.inset)
        .map(|shadow| {
            let base = &shadow.base;
            let reach = shadow_reach(base.horizontal.px(), base.vertical.px(), base.blur.px());
            reach + shadow.spread.px().max(0.0)
        })
        .fold(outline, f32::max)
}

/// How far the shadows of text and a decoration that is not at its usual place reach out of it
fn text_reach(style: &ComputedValues) -> f32 {
    let inherited = style.get_inherited_text();
    let font_size = CSSPixelLength::new(style.get_font().font_size.used_size().px());
    let resolve = |length: &LengthPercentage| length.resolve(font_size).px().abs();
    let offset = inherited.text_underline_offset.non_auto();
    let thickness = match &style.get_text().text_decoration_thickness {
        GenericTextDecorationLength::LengthPercentage(length) => resolve(length),
        _ => 0.0,
    };
    let shadows = (inherited.text_shadow.0.iter())
        .map(|it| shadow_reach(it.horizontal.px(), it.vertical.px(), it.blur.px()))
        .fold(0.0, f32::max);
    shadows + offset.as_ref().map_or(0.0, resolve) + thickness
}

/// How far the filters of a box spread what is in it
pub(crate) fn filter_reach(style: &ComputedValues) -> f32 {
    let filters = style.get_effects().filter.0.iter();
    filters
        .map(|filter| match filter {
            // Here the radius is the standard deviation.
            Filter::Blur(radius) => radius.px() * 2.0 * BLUR_REACH,
            Filter::DropShadow(it) => shadow_reach(
                it.horizontal.px(),
                it.vertical.px(),
                it.blur.px() * BLUR_REACH,
            ),
            _ => 0.0,
        })
        .sum()
}

/// Whether the bounds depend on a style whose change does not do more than painting the box again
pub(crate) fn has_repaint_only_reach(style: &ComputedValues) -> bool {
    !style.get_effects().filter.0.is_empty() || box_reach(style) > 0.0 || text_reach(style) > 0.0
}

impl Node {
    /// The bounds of what this box paints itself, without its children and filters. In device
    /// pixels relative to the border box.
    pub(crate) fn own_paint_bounds(&self, scale: f64) -> Rect {
        let layout = self.final_layout();
        let size = layout.size.map(|it| it as f64 * scale);
        let border_box = Rect::new(0.0, 0.0, size.width, size.height);
        let (Some(style), Some(element)) = (self.primary_styles(), self.element_data()) else {
            return border_box;
        };
        let reach = box_reach(&style) as f64 * scale;
        let mut bounds = border_box.inflate(reach, reach);

        if self.is_in_flow_positioned_cell()
            && let Some(table) = self.containing_block().and_then(|id| self.tree().get(id))
            && let Some(context) = table.table_context()
        {
            // It is painted along with the collapsed borders around it.
            let gap = context.style.gap.map(|it| it.into_raw().value() as f64);
            let gap = gap.width.max(gap.height) * scale;
            bounds = bounds.union(border_box.inflate(gap, gap));
        }
        if let Some(item) = &element.list_item_data
            && let ListItemLayoutPosition::Outside(marker) = &item.position
        {
            let height = marker.height() as f64 * 2.0 + text_reach(&style) as f64 * scale;
            let width = marker.full_width() as f64 + 8.0 * scale + height;
            bounds = bounds.union(border_box.inflate(width, height));
        }
        #[cfg(feature = "svg")]
        if let Some(crate::node::ImageData::Svg(svg)) = element.image_data()
            && let Some(drawn) = svg.tree.root().abs_layer_bounding_box()
        {
            let content = layout.content_box_size().map(|it| it * scale as f32);
            let transform = match svg.viewbox_aspect_ratio() {
                Some(_) => svg.viewport_transform(content.width, content.height),
                None => {
                    let scale = scale as f32 * style.effective_zoom.value();
                    usvg::Transform::from_scale(scale, scale)
                }
            };
            if let Some(drawn) = drawn.transform(transform) {
                let x = (layout.padding.left + layout.border.left) as f64 * scale;
                let y = (layout.padding.top + layout.border.top) as f64 * scale;
                bounds = bounds.union(Rect::new(
                    x + drawn.left() as f64,
                    y + drawn.top() as f64,
                    x + drawn.right() as f64,
                    y + drawn.bottom() as f64,
                ));
            }
        }
        if self.flags.is_inline_root()
            && let Some(text) = &element.inline_layout_data
            && let Some(text_bounds) = self.text_paint_bounds(text, scale)
        {
            bounds = bounds.union(text_bounds);
        }
        if self.flags.contains(NodeFlags::HAS_STICKY_INLINES) {
            bounds = bounds.inflate(size.width, size.height);
        }
        bounds
    }

    /// The bounds of the lines of this inline root, with its non-atomic inline boxes
    fn text_paint_bounds(&self, text: &TextLayout, scale: f64) -> Option<Rect> {
        /// Glyphs are not in their line box if it is low, and not always in their em box either.
        const GLYPH_REACH: f32 = 1.5;

        let mut bounds: Option<Rect> = None;
        let mut add = |rect: Rect| bounds = Some(bounds.map_or(rect, |it| it.union(rect)));
        let runs = text.layout.lines().flat_map(|line| line.items());
        for item in runs {
            let PositionedLayoutItem::GlyphRun(run) = item else {
                continue;
            };
            let metrics = run.run().font_metrics();
            let em = (run.run().font_size()).max(metrics.ascent.max(metrics.descent));
            let reach = (GLYPH_REACH * em) as f64;
            let (start, y) = (run.offset() as f64, run.baseline() as f64);
            let end = start + run.advance() as f64;
            add(Rect::new(start.min(end), y, start.max(end), y).inflate(reach, reach));
        }

        let layout = self.final_layout();
        let content_width = layout.content_box_width();
        for fragment in padded_fragments(self, text, content_width) {
            let rect = fragment.rect.map(f64::from);
            add(Rect::new(rect.left, rect.top, rect.right, rect.bottom));
        }

        let mut reach = 0.0_f32;
        // There is a style for each inline box that has text, also if it is in another one.
        for style in text.layout.styles() {
            let first_letter = style.brush.first_letter.and_then(|id| self.tree().get(id));
            if let Some(style) = first_letter.and_then(|node| node.primary_styles()) {
                reach = reach.max(box_reach(&style) + text_reach(&style));
            }
            let node = self.tree().get(style.brush.id);
            if let Some(node) = node.map(|node| node.inline_text_owner())
                && let Some(style) = node.primary_styles()
            {
                let is_inline = node.is_non_atomic_inline() || node.is_split_inline();
                let box_reach = if is_inline { box_reach(&style) } else { 0.0 };
                reach = reach.max(box_reach + text_reach(&style));
            }
        }
        // An anonymous block does not inherit the decorations that its text has.
        if let Some(style) = (self.parent_node().filter(|_| self.is_anonymous()))
            .and_then(|block| block.primary_styles())
        {
            reach = reach.max(text_reach(&style));
        }

        let reach = reach as f64 * scale;
        let subpixel_offset = text.content_box_subpixel_offset;
        let x = layout.padding.left + layout.border.left + subpixel_offset.x;
        let y = layout.padding.top + layout.border.top + subpixel_offset.y + text.block_offset;
        Some(bounds?.inflate(reach, reach) + kurbo::Vec2::new(x as f64, y as f64) * scale)
    }
}
