mod background;
mod border;
mod box_shadow;
mod clip_path;
mod form_controls;
mod mask;

use blitz_dom::CopyStyleGetters;
use blitz_dom::Point as BlitzPoint;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use super::kurbo_css::CssBox;
use crate::blend::convert_blend_mode;
use crate::color::{Color, ToColorColor};
use crate::debug_overlay::render_debug_overlay;
use crate::filters::convert_filters;
use crate::kurbo_css::{NonUniformRoundedRectRadii, add_insets};
use crate::layers::LayerManager;
use crate::sizing::compute_object_fit;
use crate::text::{DrawTextContext, TextPaintOptions};
use crate::{CustomWidgetSceneMap, SELECTION_COLOR};
use anyrender::{AntiAliasing, PaintScene, Scene};
use blitz_dom::node::{
    LegendGeometry, ListItemLayout, ListItemLayoutPosition, Marker, NodeData, NodeFlags,
    RasterImageData, SpecialElementData, TextInputData, TextLayout, TextNodeData, TextOverflowCut,
};
use blitz_dom::{
    AncestorClip, BaseDocument, ElementData, HoistedPaintChild, Node, NodeId, StackingContext,
    local_name,
};
use blitz_traits::devtools::DevtoolSettings;
use parley::PositionedLayoutItem;

use style::values::computed::{BorderCornerRadius, ColorOrAuto, OutlineStyle};
use style::{
    properties::{
        ComputedValues, generated::longhands::visibility::computed_value::T as StyloVisibility,
        style_structs::Font,
    },
    values::{
        computed::CSSPixelLength,
        specified::box_::{DisplayInside, DisplayOutside},
        specified::image::ImageRendering,
    },
};

use kurbo::{self, Affine, Insets, Point, Rect, Shape, Size, Stroke, Vec2};
use peniko::{self, BlendMode, Fill, ImageData, ImageSampler};
use smallvec::{SmallVec, smallvec};
use style::computed_values::direction::T as Direction;
use style::computed_values::isolation::T as Isolation;
use style::computed_values::position::T as Position;
use style::values::generics::color::GenericColor;
use style::values::generics::image::GenericImage;
use taffy::{CoreStyle as _, Layout};

/// An opacity just below 1.0, used to force the renderer to allocate an isolated
/// buffer for mask and text-clip isolation layers. Renderers (e.g. vello_cpu) may optimize
/// layers with `Mix::Normal`/`Compose::SrcOver` and an opacity of exactly 1.0 into
/// plain non-isolated clip layers, in which case the mask layer (or `Compose::DestIn`
/// text-clip layer) would erase the backdrop behind the element rather than just the
/// element's own content.
pub(super) const ALMOST_OPAQUE: f32 = 1.0 - f32::EPSILON;

/// A view of the track positions reported by taffy in physical (left-to-right /
/// top-to-bottom) order. Taffy reports tracks in logical order, which for RTL grid
/// containers is physically reversed.
#[derive(Clone, Copy)]
pub(crate) struct PhysicalTracks<'a> {
    positions: &'a [taffy::Line<f32>],
    reversed: bool,
}

impl<'a> PhysicalTracks<'a> {
    pub(crate) fn from_tracks<S: taffy::CheapCloneStr>(
        tracks: &'a taffy::DetailedGridTracksInfo<S>,
    ) -> Self {
        let positions = tracks.positions.as_slice();
        let reversed = positions
            .first()
            .zip(positions.last())
            // Collapsed tracks are empty, and can start where another one does
            .is_some_and(|(first, last)| first.start > last.start || first.end > last.end);
        Self {
            positions,
            reversed,
        }
    }

    fn get(self, index: usize) -> taffy::Line<f32> {
        if self.reversed {
            self.positions[self.positions.len() - 1 - index]
        } else {
            self.positions[index]
        }
    }

    /// Iterate track positions in physical order
    pub(crate) fn iter(self) -> impl ExactSizeIterator<Item = taffy::Line<f32>> + 'a {
        (0..self.positions.len()).map(move |index| self.get(index))
    }

    /// The physical start position of the first track
    pub(crate) fn origin(self) -> f32 {
        if self.positions.is_empty() {
            0.0
        } else {
            self.get(0).start
        }
    }

    /// Total distance from the start of the first track to the end of the last track
    pub(crate) fn span(self) -> f32 {
        if self.positions.is_empty() {
            0.0
        } else {
            self.get(self.positions.len() - 1).end - self.get(0).start
        }
    }
}

/// A short-lived struct which holds a bunch of parameters for rendering a scene so
/// that we don't have to pass them down as parameters
pub struct BlitzDomPainter<'dom, 'a> {
    /// Input parameters (read only) for generating the Scene
    pub(crate) dom: &'dom BaseDocument,
    pub(crate) scale: f64,
    pub(crate) visual_zoom: f64,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) initial_x: f64,
    pub(crate) initial_y: f64,
    pub(crate) canvas_background_node_id: Option<NodeId>,
    /// Scrollbar hover/drag state, resolved once per scene like the root element
    #[cfg(feature = "scrollbars")]
    pub(crate) hovered_scrollbar: Option<blitz_dom::node::ScrollbarRef>,
    #[cfg(feature = "scrollbars")]
    pub(crate) scrollbar_drag_target: Option<blitz_dom::node::ScrollbarRef>,
    pub(crate) layer_manager: LayerManager,
    #[cfg(feature = "svg")]
    svg_budget: &'a std::cell::Cell<u64>,
    /// Reusable scratch allocations shared by all text layouts painted for this document.
    pub(crate) draw_text_context: RefCell<DrawTextContext>,
    /// Cached selection ranges for O(1) lookup: node_id -> (start_offset, end_offset)
    pub(crate) selection_ranges: HashMap<NodeId, (usize, usize)>,

    // A hoisted child may paint before the inline root whose cut hides it.
    hidden_inline_boxes: RefCell<HashMap<NodeId, HashSet<NodeId>>>,
    // Screen-space scrollport shared by the foreground and background text mask.
    text_clip: Cell<Rect>,

    // Pre-computed `Scene`s for each CustomWidget
    pub(crate) custom_widget_scenes: &'a CustomWidgetSceneMap,
}

impl<'dom, 'a> BlitzDomPainter<'dom, 'a> {
    /// Create a new BlitzDomPainter for the given document
    pub fn new(
        dom: &'dom BaseDocument,
        visual_zoom: f64,
        width: u32,
        height: u32,
        origin: Point,
        #[cfg(feature = "svg")] svg_budget: &'a std::cell::Cell<u64>,
        custom_widget_scenes: &'a CustomWidgetSceneMap,
    ) -> Self {
        let scale = dom.viewport().scale_f64();
        let selection_ranges: HashMap<NodeId, (usize, usize)> = dom
            .get_text_selection_ranges()
            .into_iter()
            .map(|(node_id, start, end)| (node_id, (start, end)))
            .collect();

        let layer_manager = LayerManager::default();
        let canvas_background_node_id = dom.try_root_element().and_then(|root| {
            let styles = root.primary_styles();
            let color = styles
                .as_ref()
                .map_or(&GenericColor::TRANSPARENT_BLACK, |s| {
                    s.get_background_color()
                });
            if *color == GenericColor::TRANSPARENT_BLACK {
                root.children.iter().find_map(|id| {
                    dom.get_node(*id)
                        .filter(|node| node.data.is_element_with_tag_name(&local_name!("body")))
                        .map(|body| body.id)
                })
            } else {
                Some(root.id)
            }
        });

        Self {
            dom,
            scale,
            visual_zoom,
            width,
            height,
            initial_x: origin.x,
            initial_y: origin.y,
            #[cfg(feature = "svg")]
            svg_budget,
            canvas_background_node_id,
            #[cfg(feature = "scrollbars")]
            hovered_scrollbar: dom.hovered_scrollbar(),
            #[cfg(feature = "scrollbars")]
            scrollbar_drag_target: dom.scrollbar_drag_target(),
            layer_manager,
            draw_text_context: RefCell::new(DrawTextContext::default()),
            selection_ranges,
            hidden_inline_boxes: RefCell::default(),
            text_clip: Cell::new(Rect::new(0., 0., width as f64, height as f64)),
            custom_widget_scenes,
        }
    }

    /// Draw the current tree to current render surface
    /// Eventually we'll want the surface itself to be passed into the render function, along with things like the viewport
    ///
    /// This assumes styles are resolved and layout is complete.
    /// Make sure you do those before trying to render
    pub fn paint_scene(&self, scene: &mut impl PaintScene) {
        if self.dom.has_pending_critical_resources() {
            return;
        }

        // Simply render the document (the root element (note that this is not the same as the root node)))
        // scene.reset();
        let viewport_scroll = self.dom.as_ref().viewport_scroll();

        // A document without a root element (e.g. an empty iframe sub-document) has
        // nothing to paint.
        let Some(root_element) = self.dom.as_ref().try_root_element() else {
            return;
        };
        let root_id = root_element.id;
        let bg_width = (self.width as f32).max(root_element.final_layout().size.width);
        let bg_height = (self.height as f32).max(root_element.final_layout().size.height);

        let background_color = self
            .canvas_background_node_id
            .and_then(|id| self.dom.get_node(id))
            .and_then(|node| node.primary_styles())
            .map(|style| {
                let current_color = style.clone_color();
                style
                    .get_background_color()
                    .resolve_to_absolute(&current_color)
            });

        if let Some(bg_color) = background_color {
            let bg_color = bg_color.as_srgb_color();
            let rect = Rect::from_origin_size(
                (self.initial_x, self.initial_y),
                (bg_width as f64, bg_height as f64),
            );
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                bg_color,
                None,
                &rect,
                AntiAliasing::Enabled,
            );
        }

        // The root clip rectangle is the viewport (in screen coordinates, with the
        // initial offset already subtracted). Elements outside of this are culled, and
        // scrollports narrow this rectangle further for their descendants.
        let viewport_clip_rect = Rect::new(0.0, 0.0, self.width as f64, self.height as f64);

        let root_transform = if self.visual_zoom == 1.0 {
            Affine::translate(Vec2 {
                x: self.initial_x - (viewport_scroll.x * self.scale),
                y: self.initial_y - (viewport_scroll.y * self.scale),
            })
        } else {
            Affine::translate(Vec2::new(self.initial_x, self.initial_y))
                * Affine::scale(self.visual_zoom)
                * Affine::translate(Vec2 {
                    x: -(viewport_scroll.x * self.scale),
                    y: -(viewport_scroll.y * self.scale),
                })
        };

        self.render_element(scene, root_id, root_transform, viewport_clip_rect);

        // Render debug overlay
        if self.dom.devtools().highlight_hover {
            if let Some(node_id) = self.dom.as_ref().get_hover_node_id() {
                render_debug_overlay(
                    scene,
                    self.dom,
                    node_id,
                    self.scale * self.visual_zoom,
                    self.initial_x,
                    self.initial_y,
                );
            }
        }
        if let Some(node_id) = self.dom.devtools().highlight_node {
            // Only nodes with element data have a layout to visualise
            if self
                .dom
                .as_ref()
                .get_node(node_id)
                .is_some_and(|node| node.element_data().is_some())
            {
                render_debug_overlay(
                    scene,
                    self.dom,
                    node_id,
                    self.scale * self.visual_zoom,
                    self.initial_x,
                    self.initial_y,
                );
            }
        }
    }

    fn node_transform(&self, node: &Node, parent: Affine) -> Affine {
        let visual = node.visual_location();
        parent
            * Affine::translate(Vec2::new(visual.x as f64, visual.y as f64) * self.scale)
            * node.transform().as_deref().copied().unwrap_or_default()
    }

    fn scrolled_transform(&self, node: &Node, transform: Affine) -> Affine {
        transform.pre_translate(Vec2 {
            x: -node.scroll_offset().x * self.scale,
            y: -node.scroll_offset().y * self.scale,
        })
    }

    /// Paint an SVG image as its own isolated group, so blend modes inside the image
    /// composite with the image's own content rather than the page behind it.
    #[cfg(feature = "svg")]
    pub(crate) fn draw_svg_image(
        &self,
        scene: &mut impl PaintScene,
        svg: &blitz_dom::SvgImageData,
        transform: Affine,
    ) {
        if !self.layer_manager.layer_available() || !transform.is_finite() {
            return;
        }

        // Bound the transformed tree in device pixels, independent of translation.
        let [a, b, c, d, _, _] = transform.as_coeffs();
        let size = svg.tree.size();
        let (w, h) = (f64::from(size.width()), f64::from(size.height()));
        let width = a.abs() * w + c.abs() * h;
        let height = b.abs() * w + d.abs() * h;
        const MAX_SIDE: f64 = (1 << 18) as f64;
        if !(width <= MAX_SIDE && height <= MAX_SIDE) {
            return;
        }
        if svg.paint_cost != 0 {
            // Layers grow with the area.
            let scale = (1 + width as u64 / 4096) * (1 + height as u64 / 4096);
            let cost = svg.paint_cost.max(16 * 1024).saturating_mul(scale);
            let Some(remaining) = self.svg_budget.get().checked_sub(cost) else {
                return;
            };
            self.svg_budget.set(remaining);
        }

        // `1.0 - EPSILON` stops the layer from being demoted to a non-isolating clip layer.
        self.layer_manager.maybe_with_layer(
            scene,
            true,
            BlendMode::default(),
            1.0 - f32::EPSILON,
            Affine::IDENTITY,
            &Rect::new(
                self.initial_x,
                self.initial_y,
                self.initial_x + self.width as f64,
                self.initial_y + self.height as f64,
            ),
            None,
            None,
            |scene| anyrender_svg::render_svg_tree(scene, &svg.tree, transform),
        );
    }

    fn draw_text_mask(
        &self,
        scene: &mut impl PaintScene,
        node_id: NodeId,
        transform: Affine,
        root: bool,
    ) {
        let node = &self.dom.as_ref().tree()[node_id];
        let Some(styles) = node.primary_styles() else {
            return;
        };
        if styles.clone_display().outside() == DisplayOutside::None
            || (!root && node.is_out_of_flow())
            || node.flags.contains(NodeFlags::HIDES_SUBTREE)
            || node.element_data().is_none()
        {
            return;
        }
        let cx = self.element_cx(node, *node.final_layout(), transform, None);
        let clipped_axes = node.clipped_axes();
        let clip = if cx.text_input.is_some() {
            cx.frame.text_input_clip_shape()
        } else {
            overflow_clip_shape(&cx.frame, clipped_axes)
        };
        let pushed = self.layer_manager.maybe_push_layer(
            scene,
            clipped_axes.x || clipped_axes.y,
            BlendMode::default(),
            1.0,
            transform,
            &clip,
            None,
            None,
        );
        let parent_clip = self.text_clip.get();
        if clipped_axes.x || clipped_axes.y {
            let bounds = transform.transform_rect_bbox(clip.bounding_box())
                - Vec2::new(self.initial_x, self.initial_y);
            self.text_clip.set(parent_clip.intersect(bounds));
        }
        let transform = self.scrolled_transform(node, transform);
        if node.flags.is_inline_root() {
            if let Some(layout) = &cx.element.inline_layout_data {
                let layout_box = node.final_layout();
                let x = (layout_box.padding.left + layout_box.border.left) as f64;
                let y = (layout_box.padding.top + layout_box.border.top) as f64
                    + layout.block_offset as f64;
                let text_transform =
                    transform * Affine::translate((x * self.scale, y * self.scale));
                let options = TextPaintOptions {
                    marker_clip: None,
                    scale: self.scale,
                    brush_override: Some(Color::BLACK),
                    hint: self.visual_zoom == 1.0,
                    propagate_decorations: true,
                };
                let mut draw_text_context = self.draw_text_context.borrow_mut();
                crate::text::stroke_text(
                    scene,
                    layout.layout.lines(),
                    &layout.text,
                    self.dom,
                    text_transform,
                    options,
                    node.id,
                    &mut draw_text_context,
                    cx.text_overflow_cuts(),
                );
                cx.draw_text_overflow_markers(
                    scene,
                    layout,
                    text_transform,
                    options,
                    &mut draw_text_context,
                );
            }
        }
        if let Some(children) = &*node.layout_children.borrow() {
            for &child_id in children {
                if cx.hides_paint_child(child_id) {
                    continue;
                }
                let child = &self.dom.as_ref().tree()[child_id];
                self.draw_text_mask(
                    scene,
                    child_id,
                    self.node_transform(child, transform),
                    false,
                );
            }
        }
        self.text_clip.set(parent_clip);
        self.layer_manager.maybe_pop_layer(scene, pushed);
    }

    /// Renders a node, but is guaranteed that the node is an element
    /// This is because the font_size is calculated from layout resolution and all text is rendered directly here, instead
    /// of a separate text stroking phase.
    ///
    /// In Blitz, text styling gets its attributes from its container element/resolved styles
    /// In other libraries, text gets its attributes from a `text` element - this is not how HTML works.
    ///
    /// Approaching rendering this way guarantees we have all the styles we need when rendering text with not having
    /// to traverse back to the parent for its styles, or needing to pass down styles
    fn render_element(
        &self,
        scene: &mut impl PaintScene,
        node_id: NodeId,
        parent_style_transform: Affine,
        clip_rect: Rect,
    ) {
        let node = &self.dom.as_ref().tree()[node_id];

        // Only draw elements with a style
        let Some(styles) = node.primary_styles() else {
            return;
        };

        // Neither display: none nor display: contents paints a box.
        if styles.clone_display().outside() == DisplayOutside::None {
            return;
        }

        // Hide inputs with type=hidden
        // Implemented here rather than using the style engine for performance reasons
        if node
            .element_data()
            .is_some_and(|el| el.input_type() == Some("hidden"))
        {
            return;
        }

        // A hidden box paints nothing of its own, but there can be visible ones in it
        if node.flags.contains(NodeFlags::HIDES_SUBTREE) {
            return;
        }
        let is_visible = styles.get_inherited_box().visibility == StyloVisibility::Visible;

        let effects = styles.get_effects();
        let opacity = effects.opacity;
        if opacity == 0.0 {
            return;
        }
        let has_opacity = opacity < 1.0;

        let clipped_axes = node.clipped_axes();
        let should_clip = clipped_axes.x || clipped_axes.y;
        let is_text_input = node
            .element_data()
            .and_then(|el| el.text_input_data())
            .is_some();

        // Apply padding/border offset to inline root
        let taffy::Layout {
            size,
            border,
            padding,
            ..
        } = *node.final_layout();
        let box_size = Size::new(
            size.width as f64 * self.scale,
            size.height as f64 * self.scale,
        );
        let border_box = Rect::from_origin_size(Point::ORIGIN, box_size);
        let scaled_pb = (padding + border).map(f64::from);
        let content_position = kurbo::Point {
            x: scaled_pb.left,
            y: scaled_pb.top,
        };
        let content_box_size = kurbo::Size {
            width: (size.width as f64 - scaled_pb.left - scaled_pb.right) * self.scale,
            height: (size.height as f64 - scaled_pb.top - scaled_pb.bottom) * self.scale,
        };

        // Don't render things that are out of view
        let overflow = *node.scrollable_overflow();
        let transform = self.node_transform(node, parent_style_transform);
        let screen_transform = Affine::translate(Vec2 {
            x: -self.initial_x,
            y: -self.initial_y,
        }) * transform;
        let screen_bbox = screen_transform.transform_rect_bbox(overflow.union(border_box));

        // Cull elements that fall entirely outside the current clip rectangle. In addition to
        // the viewport, `clip_rect` is narrowed by any ancestor scrollport (see below), so this
        // also culls elements scrolled out of view inside a clipping/scrolling container.
        if screen_bbox.x1 < clip_rect.x0
            || screen_bbox.x0 > clip_rect.x1
            || screen_bbox.y1 < clip_rect.y0
            || screen_bbox.y0 > clip_rect.y1
        {
            return;
        }

        // Cull elements whose transformed geometry is not representable in f32 (e.g.
        // `transform: scale(99e99)`): the renderer works in f32 and flattening such paths
        // can attempt to allocate an unbounded number of line segments.
        let f32_max = f64::from(f32::MAX);
        if !screen_bbox.is_finite()
            || [
                screen_bbox.x0,
                screen_bbox.y0,
                screen_bbox.x1,
                screen_bbox.y1,
            ]
            .iter()
            .any(|c| c.abs() > f32_max)
        {
            return;
        }

        // Optimise zero-area (/very small area) clips by not rendering at all
        let clip_area = content_box_size.width * content_box_size.height;
        let overflow_area =
            node.scrollable_overflow().width() * node.scrollable_overflow().height();
        if should_clip && clip_area < 0.01 && overflow_area < 0.01 {
            return;
        }

        #[cfg(feature = "custom-widget")]
        let custom_widget_scene = self.custom_widget_scenes.get(&(self.dom.id(), node_id));
        #[cfg(not(feature = "custom-widget"))]
        let custom_widget_scene = None;

        // Apply CSS transform property (where transforms are 2d)

        let mut cx = self.element_cx(node, *node.final_layout(), transform, custom_widget_scene);

        // The border and the background of a fieldset start at the middle of its legend, and only
        // its content is clipped.
        let legend = node.legend_geometry();
        let mut own_box = legend.map(|legend| {
            let frame = &cx.frame;
            CssBox::new(
                frame.border_box - snapped_insets(legend.border_inset, self.scale),
                frame.border_width,
                frame.padding_width,
                frame.border_radii,
            )
        });
        let content_box = legend.map(|legend| fieldset_content_box(&cx.frame, &legend, self.scale));

        // If this element clips its overflow it establishes a scrollport: narrow the clip
        // rectangle passed to descendants to the visible (clipped) region so that content
        // scrolled out of view is culled rather than drawn and clipped away. The box used
        // here matches the clip applied to the content below.
        let child_clip_rect = if should_clip {
            let clip_box = if is_text_input {
                cx.frame.text_input_clip_shape()
            } else {
                overflow_clip_shape(content_box.as_ref().unwrap_or(&cx.frame), clipped_axes)
            };
            clip_rect.intersect(screen_transform.transform_rect_bbox(clip_box.bounding_box()))
        } else {
            clip_rect
        };

        // Compute clip-path (if any) and wrap all rendering in a clip layer
        let clip_path_shape = cx.clip_path_shape();
        let has_clip_path = clip_path_shape.is_some();
        let default_clip = cx.frame.border_box_path();
        let mut clip_path_for_layer = clip_path_shape.unwrap_or(default_clip);
        clip_path_for_layer.apply_affine(Affine::scale(self.scale));

        // CSS 2 `clip` property (absolutely positioned elements only). Applies to the whole of
        // the element's rendering (including outlines and shadows), so it is the outermost layer.
        let css_clip_rect = (node.css_clip_rect()).map(|rect| rect.scale_from_origin(self.scale));
        if css_clip_rect.is_some_and(|rect| rect.is_zero_area()) {
            return;
        }
        let parent_clip = self.text_clip.replace(child_clip_rect);
        let css_clip_layer_pushed = self.layer_manager.maybe_push_layer(
            scene,
            css_clip_rect.is_some(),
            BlendMode::default(),
            1.0,
            cx.transform,
            &css_clip_rect.unwrap_or(Rect::ZERO),
            None,
            None,
        );

        // Use the viewport in scene coordinates so outlines, shadows and overflowing
        // descendants are not clipped to the element's border box.
        let blend = convert_blend_mode(effects.mix_blend_mode);
        let isolate = styles.get_box().isolation == Isolation::Isolate;
        let blend_layer_pushed = self.layer_manager.maybe_push_layer(
            scene,
            isolate || blend != BlendMode::default(),
            blend,
            if isolate { 1.0 - f32::EPSILON } else { 1.0 },
            Affine::IDENTITY,
            &Rect::new(
                self.initial_x,
                self.initial_y,
                self.initial_x + self.width as f64,
                self.initial_y + self.height as f64,
            ),
            None,
            None,
        );

        let paints_own_box = is_visible && !node.is_split_inline();

        if paints_own_box {
            cx.draw_outline(scene);
            cx.swap_frame(&mut own_box);
            cx.draw_outset_box_shadow(scene);
            cx.swap_frame(&mut own_box);
        }

        // clip-path clip ayer
        self.layer_manager.maybe_with_layer(
            scene,
            has_clip_path,
            BlendMode::default(),
            1.0,
            cx.transform,
            &clip_path_for_layer,
            None,
            None,
            |scene| {
                // If the element has a CSS `mask`, then push an isolation layer for the
                // masked content. The mask is applied when the layer is popped below.
                let mask_layer_pushed = cx.maybe_push_css_mask_layer(scene);
                // `cx.transform` is mutated to apply scroll offsets while drawing content.
                // Save it so that the mask can be drawn untransformed by scroll offsets.
                let unscrolled_transform = cx.transform;

                let border_box = cx.frame.border_box_path().bounding_box();
                let filter = convert_filters(&effects.filter.0, border_box).map(Arc::new);
                let backdrop_filter =
                    convert_filters(&effects.backdrop_filter.0, border_box).map(Arc::new);

                // Adjust effect layer clip by filter expansion area
                //
                // Returns a rectangle centered at the origin representing how much the filter
                // expands the processing region in each direction. The rect coordinates are:
                // - x0: negative left expansion
                // - y0: negative top expansion
                // - x1: positive right expansion
                // - y1: positive bottom expansion
                let filter_expansion_area = filter
                    .as_ref()
                    .map(|f| f.expansion_rect())
                    .unwrap_or(Rect::ZERO);

                let mut effect_layer_clip = border_box;
                effect_layer_clip.x0 += filter_expansion_area.x0;
                effect_layer_clip.y0 += filter_expansion_area.y0;
                effect_layer_clip.x1 += filter_expansion_area.x1;
                effect_layer_clip.y1 += filter_expansion_area.y1;

                // Opacity/Filter layer if box has opacity or a filter.
                // Clipped to border-box as it needs to include the background and borders.
                self.layer_manager.maybe_with_layer(
                    scene,
                    has_opacity || filter.is_some() || backdrop_filter.is_some(),
                    BlendMode::default(),
                    opacity,
                    cx.transform,
                    &effect_layer_clip,
                    filter,
                    backdrop_filter,
                    |scene| {
                        if paints_own_box {
                            cx.draw_row_background_of_positioned_cell(scene);
                            cx.swap_frame(&mut own_box);
                            cx.draw_background(scene);
                            cx.draw_inset_box_shadow(scene);
                            cx.swap_frame(&mut own_box);
                            cx.draw_collapsed_borders_of_cell(scene);
                        }
                        cx.draw_table_row_backgrounds(scene);
                        if is_visible {
                            cx.draw_table_borders(scene);
                        }
                        if paints_own_box {
                            cx.swap_frame(&mut own_box);
                            let gap = legend.map(|legend| legend.gap);
                            let gap_layer = cx.maybe_push_border_gap(scene, gap);
                            cx.draw_border(scene);
                            self.layer_manager.maybe_pop_layer(scene, gap_layer);
                            cx.swap_frame(&mut own_box);
                        }
                        cx.stroke_devtools(scene);

                        // TODO: allow layers with opacity to be unclipped (overflow: visible)
                        let clip = if is_text_input {
                            &cx.frame.text_input_clip_shape()
                        } else {
                            &overflow_clip_shape(
                                content_box.as_ref().unwrap_or(&cx.frame),
                                clipped_axes,
                            )
                        };
                        // The legend of a fieldset is not clipped
                        let runs = if should_clip && legend.is_some() {
                            cx.legend_and_content_runs()
                        } else {
                            smallvec![ChildRun {
                                is_legend: false,
                                children: ChildRun::ALL,
                            }]
                        };
                        // Now that background has been drawn, scroll cx in order to draw our contents
                        // scrolled. `content_position` is applied on top of `cx.transform`, so it is
                        // not offset as well.
                        cx.transform = self.scrolled_transform(node, cx.transform);
                        let mut has_own_content = true;
                        for run in runs {
                            cx.painted_children = run.children;
                            if run.is_legend {
                                cx.draw_children(scene, cx.transform, clip_rect);
                                continue;
                            }
                            // Clip layer if box requires clipping. Opacity set to 1.0
                            self.layer_manager.maybe_with_layer(
                                scene,
                                should_clip,
                                BlendMode::default(),
                                1.0, // opacity
                                unscrolled_transform,
                                clip,
                                None,
                                None,
                                |scene| {
                                    if std::mem::take(&mut has_own_content) {
                                        cx.draw_image(scene);
                                        #[cfg(feature = "svg")]
                                        cx.draw_svg(scene);
                                        #[cfg(feature = "custom-widget")]
                                        cx.draw_custom_widget(scene);
                                        cx.draw_sub_document(scene);
                                        cx.draw_input(scene);
                                        cx.draw_text_input_text(scene, content_position);
                                        cx.draw_inline_layout(scene, content_position);
                                        cx.draw_marker(scene, content_position);
                                    }
                                    cx.draw_children(scene, cx.transform, child_clip_rect);
                                },
                            );
                        }

                        // Overlay scrollbars, drawn unscrolled above the
                        // clipped content.
                        #[cfg(feature = "scrollbars")]
                        {
                            cx.transform = unscrolled_transform;
                            if is_visible {
                                cx.draw_scrollbars(scene);
                            }
                        }
                    },
                );

                // Apply the CSS `mask` (if any) to the content drawn above
                cx.transform = unscrolled_transform;
                cx.maybe_pop_css_mask_layer(scene, mask_layer_pushed);
            },
        );

        self.layer_manager
            .maybe_pop_layer(scene, blend_layer_pushed);
        self.layer_manager
            .maybe_pop_layer(scene, css_clip_layer_pushed);
        self.text_clip.set(parent_clip);
    }

    fn render_node(
        &self,
        scene: &mut impl PaintScene,
        node_id: NodeId,
        parent_style_transform: Affine,
        clip_rect: Rect,
    ) {
        let node = &self.dom.as_ref().tree()[node_id];

        match &node.data {
            NodeData::Element(_) | NodeData::AnonymousBlock(_) => {
                self.render_element(scene, node_id, parent_style_transform, clip_rect)
            }
            NodeData::Text(TextNodeData { .. }) => {
                // Text nodes should never be rendered directly
                // (they should always be rendered as part of an inline layout)
                // unreachable!()
            }
            NodeData::Document(_) => {}
            // NodeData::Doctype => {}
            NodeData::Comment { .. } => {} // NodeData::ProcessingInstruction { .. } => {}
        }
    }

    fn element_cx(
        &'dom self,
        node: &'dom Node,
        layout: Layout,
        transform: Affine,
        custom_widget_scene: Option<&'a Scene>,
    ) -> ElementCx<'dom, 'a> {
        let style = node
            .stylo_element_data()
            .primary_styles()
            .as_ref()
            .map(|styles| (*styles).clone())
            .unwrap_or_else(|| {
                ComputedValues::initial_values_with_font_override(Font::initial_values()).to_arc()
            });

        let scale = self.scale;

        // todo: maybe cache this so we don't need to constantly be figuring it out
        // It is quite a bit of math to calculate during render/traverse
        // Also! we can cache the bezpaths themselves, saving us a bunch of work
        let frame = create_css_rect(&style, &layout, scale);

        let element = node.element_data().unwrap();

        ElementCx {
            context: self,
            frame,
            scale,
            style,
            node,
            element,
            transform,
            #[cfg(feature = "svg")]
            svg: match element.image_data() {
                Some(blitz_dom::node::ImageData::Svg(svg)) => Some(svg),
                _ => None,
            },
            text_input: element.text_input_data(),
            list_item: element.list_item_data.as_deref(),
            devtools: self.dom.devtools(),
            custom_widget_scene,
            text_overflow_cuts: OnceCell::new(),
            painted_children: ChildRun::ALL,
        }
    }
}

/// Whether a non-atomic inline box has anything to paint but its text.
fn paints_inline_box(node: &Node) -> bool {
    let Some(style) = node.primary_styles() else {
        return false;
    };
    let background = style.get_background();
    let color = background
        .background_color
        .resolve_to_absolute(&style.clone_color())
        .as_srgb_color();
    let border = node.inline_box_style().border();
    style.get_inherited_box().visibility == StyloVisibility::Visible
        && (color != Color::TRANSPARENT
            || (background.background_image.0.iter())
                .any(|image| !matches!(image, GenericImage::None))
            || [border.left, border.right, border.top, border.bottom]
                .iter()
                .any(|side| side.into_raw().value() > 0.0)
            || !style.get_effects().box_shadow.0.is_empty()
            || has_outline(&style))
}

fn to_image_quality(image_rendering: ImageRendering) -> peniko::ImageQuality {
    match image_rendering {
        ImageRendering::Auto => peniko::ImageQuality::Medium,
        ImageRendering::CrispEdges => peniko::ImageQuality::Low,
        ImageRendering::Pixelated => peniko::ImageQuality::Low,
    }
}

/// The transform from an SVG's rendered tree to a viewport of the given size.
#[cfg(feature = "svg")]
fn svg_viewport_affine(svg: &blitz_dom::node::SvgImageData, width: f32, height: f32) -> Affine {
    let t = svg.viewport_transform(width, height);
    Affine::new([t.sx, t.ky, t.kx, t.sy, t.tx, t.ty].map(f64::from))
}

/// Ensure that the `resized_image` field has a correctly sized image
fn to_peniko_image(image: &RasterImageData, quality: peniko::ImageQuality) -> peniko::ImageBrush {
    peniko::ImageBrush {
        image: ImageData {
            data: image.data.clone(),
            format: peniko::ImageFormat::Rgba8,
            width: image.width,
            height: image.height,
            alpha_type: peniko::ImageAlphaType::Alpha,
        },
        sampler: ImageSampler {
            x_extend: peniko::Extend::Repeat,
            y_extend: peniko::Extend::Repeat,
            quality,
            alpha: 1.0,
        },
    }
}

/// A context of loaded and hot data to draw the element from
struct ElementCx<'dom, 'a> {
    context: &'dom BlitzDomPainter<'dom, 'a>,
    frame: CssBox,
    style: style::servo_arc::Arc<ComputedValues>,
    scale: f64,
    node: &'dom Node,
    element: &'dom ElementData,
    transform: Affine,
    #[cfg(feature = "svg")]
    svg: Option<&'dom blitz_dom::node::SvgImageData>,
    text_input: Option<&'dom TextInputData>,
    list_item: Option<&'dom ListItemLayout>,
    devtools: &'dom DevtoolSettings,
    #[cfg_attr(not(feature = "custom-widget"), expect(unused))]
    custom_widget_scene: Option<&'a Scene>,
    /// See [`ElementCx::text_overflow_cuts`].
    text_overflow_cuts: OnceCell<Vec<(usize, TextOverflowCut)>>,
    /// The children to paint, by their index in painting order
    painted_children: Range<usize>,
}

/// Successive children in painting order that are all in the legend of a fieldset, or all not
struct ChildRun {
    is_legend: bool,
    /// See [`ElementCx::painted_children`]
    children: Range<usize>,
}

impl ChildRun {
    const ALL: Range<usize> = 0..usize::MAX;

    fn new(is_legend: bool, start: usize) -> Self {
        Self {
            is_legend,
            children: start..start,
        }
    }
}

/// Converts parley BoundingBox into peniko Rect
fn convert_rect(rect: &parley::BoundingBox) -> kurbo::Rect {
    peniko::kurbo::Rect::new(rect.x0, rect.y0, rect.x1, rect.y1)
}

impl ElementCx<'_, '_> {
    fn swap_frame(&mut self, frame: &mut Option<CssBox>) {
        if let Some(frame) = frame {
            std::mem::swap(&mut self.frame, frame);
        }
    }

    /// Paint overlay scrollbar thumbs for scroll containers: `overflow:
    /// scroll`, or `auto` when the content overflows (never `hidden`/`clip`,
    /// which scroll only programmatically). Thumbs appear on scroll and fade
    /// out after a delay ([`BaseDocument::scrollbar_opacity`]); never-scrolled
    /// containers paint nothing, keeping thumbs out of static reftest
    /// screenshots.
    ///
    /// Geometry comes from [`Node::scrollbar_thumb`], shared with the
    /// thumb-drag hit testing in blitz-dom.
    #[cfg(feature = "scrollbars")]
    fn draw_scrollbars(&self, scene: &mut impl PaintScene) {
        // css-scrollbars-1 scrollbar-color: author thumb/track colors
        use blitz_dom::node::{ScrollbarColor, ScrollbarRef};
        use taffy::AbsoluteAxis;
        let (custom_thumb, custom_track) = match self.node.scrollbar_color() {
            ScrollbarColor::Auto => (None, None),
            ScrollbarColor::Colors { thumb, track } => {
                (Some(thumb.as_srgb_color()), Some(track.as_srgb_color()))
            }
        };

        let drag_target = self.context.scrollbar_drag_target;
        let hovered_thumb = self.context.hovered_scrollbar;

        // scrollbar-color doesn't affect overlay visibility: persistence is
        // UA policy, not author styling.
        let node_id = self.node.id;
        let opacity = self.context.dom.scrollbar_opacity(node_id);
        if opacity == 0.0 {
            return;
        }

        // Default thumb palette for the used color scheme; thumbs paint as
        // fill plus a thin contrast stroke so they read over same-colored
        // content.
        let dark_scheme =
            self.context.dom.viewport().color_scheme == blitz_traits::shell::ColorScheme::Dark;
        let (thumb_rest, thumb_hover, thumb_active, stroke_color) = if dark_scheme {
            (
                Color::from_rgba8(214, 214, 214, 178),
                Color::from_rgba8(190, 190, 190, 222),
                Color::from_rgba8(172, 172, 172, 255),
                Color::from_rgba8(0, 0, 0, 102),
            )
        } else {
            (
                Color::from_rgba8(128, 128, 128, 178),
                Color::from_rgba8(152, 152, 152, 222),
                Color::from_rgba8(170, 170, 170, 255),
                Color::from_rgba8(255, 255, 255, 102),
            )
        };

        // Chromium's hovered/pressed scrollbar contrast ratios.
        const HOVER_CONTRAST: f32 = 1.8;
        const ACTIVE_CONTRAST: f32 = 1.3;

        for axis in [AbsoluteAxis::Vertical, AbsoluteAxis::Horizontal] {
            if !self.node.wants_scrollbar(axis) {
                continue;
            }
            let Some(thumb) = self.node.scrollbar_thumb(axis) else {
                continue;
            };

            let rect = thumb.scale_from_origin(self.scale);

            // Track (only when the author specified a track color)
            if let Some(track_color) = custom_track {
                let padding_box = self.frame.padding_box();
                let track_rect = match axis {
                    AbsoluteAxis::Horizontal => {
                        Rect::new(padding_box.x0, rect.y0, padding_box.x1, rect.y1)
                    }
                    AbsoluteAxis::Vertical => {
                        Rect::new(rect.x0, padding_box.y0, rect.x1, padding_box.y1)
                    }
                };
                scene.fill(
                    Fill::NonZero,
                    self.transform,
                    track_color.multiply_alpha(opacity),
                    None,
                    &track_rect,
                    AntiAliasing::Enabled,
                );
            }

            let this = ScrollbarRef { node_id, axis };
            let is_active = drag_target == Some(this);
            let is_hovered = hovered_thumb == Some(this);
            let color = match custom_thumb {
                Some(base) if is_active => crate::color::blend_for_contrast(base, ACTIVE_CONTRAST),
                Some(base) if is_hovered => crate::color::blend_for_contrast(base, HOVER_CONTRAST),
                Some(base) => base,
                None if is_active => thumb_active,
                None if is_hovered => thumb_hover,
                None => thumb_rest,
            };
            let radius = match axis {
                AbsoluteAxis::Horizontal => rect.height() / 2.0,
                AbsoluteAxis::Vertical => rect.width() / 2.0,
            };
            scene.fill(
                Fill::NonZero,
                self.transform,
                color.multiply_alpha(opacity),
                None,
                &rect.to_rounded_rect(radius),
                AntiAliasing::Enabled,
            );
            // Contrast stroke, default thumbs only: an author-specified
            // scrollbar-color is rendered exactly as given.
            if custom_thumb.is_none() {
                let stroke_width = self.scale;
                let stroke_rect = rect.inset(-stroke_width / 2.0);
                scene.stroke(
                    &Stroke::new(stroke_width),
                    self.transform,
                    stroke_color.multiply_alpha(opacity),
                    None,
                    &stroke_rect.to_rounded_rect(radius - stroke_width / 2.0),
                    AntiAliasing::Enabled,
                );
            }
        }
    }

    /// Paints the `text-overflow` marker of each truncated line at its cut, on the line's
    /// baseline. The marker is the block container's text, so it is painted like its text.
    fn draw_text_overflow_markers(
        &self,
        scene: &mut impl PaintScene,
        text_layout: &TextLayout,
        transform: Affine,
        options: TextPaintOptions,
        draw_text_context: &mut DrawTextContext,
    ) {
        let cuts = self.text_overflow_cuts();
        if cuts.is_empty() {
            return;
        }
        let block = self.node.text_overflow_block();
        let Some(overflow) = text_layout.text_overflow.as_deref() else {
            return;
        };
        let Some(marker_line) = overflow.marker.get(0) else {
            return;
        };
        let metrics = marker_line.metrics();
        let advance = overflow.marker.full_width();
        let clip = transform
            .inverse()
            .transform_rect_bbox(self.text_clip.get() + Vec2::new(self.initial_x, self.initial_y));
        let scroll_x = (block.scroll_offset().x * self.scale) as f32;
        let left = scroll_x.max(clip.x0 as f32);
        let right = (scroll_x + overflow.max_width).min(clip.x1 as f32);
        // The inverse of a transform that flattens the box is not finite.
        if left >= right || !clip.is_finite() || clip.is_zero_area() {
            return;
        }
        for &(line_index, cut) in cuts {
            let Some(line) = text_layout.layout.get(line_index) else {
                continue;
            };
            let y = line.metrics().baseline - metrics.baseline;
            if y + metrics.content_block_max_coord <= clip.y0 as f32
                || y + metrics.content_block_min_coord >= clip.y1 as f32
                || cut.marker_x >= right
                || cut.marker_x + advance <= left
            {
                continue;
            }
            let offset = Vec2::new(cut.marker_x as f64, y as f64);
            let options = TextPaintOptions {
                marker_clip: (cut.marker_x < left || cut.marker_x + advance > right)
                    .then_some((left - cut.marker_x, right - cut.marker_x)),
                propagate_decorations: false,
                ..options
            };
            crate::text::stroke_text(
                scene,
                std::iter::once(marker_line),
                "",
                self.context.dom,
                transform * Affine::translate(offset),
                options,
                block.id,
                draw_text_context,
                &[],
            );
        }
    }

    /// Where `text-overflow` cuts each truncated line of this inline root at the current scroll
    /// position, as `(line index, cut)` in line order. Resolved once per paint of the element.
    fn text_overflow_cuts(&self) -> &[(usize, TextOverflowCut)] {
        self.text_overflow_cuts
            .get_or_init(|| self.resolve_text_overflow_cuts())
    }

    fn resolve_text_overflow_cuts(&self) -> Vec<(usize, TextOverflowCut)> {
        let Some(text_layout) = self.element.inline_layout_data.as_ref() else {
            return Vec::new();
        };
        let Some(overflow) = text_layout.text_overflow.as_deref() else {
            return Vec::new();
        };

        let block = self.node.text_overflow_block();
        // The text of a focused editing host is being edited, so it is clipped rather than
        // ellipsed: the marker must not hide the text around the caret.
        let editing = self.context.dom.get_focussed_node_id() == Some(block.id)
            && block
                .attr(local_name!("contenteditable"))
                .is_some_and(|value| !value.eq_ignore_ascii_case("false"));
        if editing {
            return Vec::new();
        }
        let scroll_x = (block.scroll_offset().x * self.scale) as f32;

        overflow
            .lines
            .iter()
            .filter_map(|line| {
                let cut = overflow.resolve(&text_layout.layout, line, scroll_x)?;
                Some((line.line_index, cut))
            })
            .collect()
    }

    /// The children of this fieldset, split where the painting order changes between its legend and its
    /// content. The text of the fieldset is painted with the first run of content. That run may have no
    /// children, and it follows what is painted below text in the legend.
    fn legend_and_content_runs(&self) -> SmallVec<[ChildRun; 1]> {
        let tree = self.node.tree();
        let hoisted = self.node.stacking_context.as_ref();
        let neg_z = hoisted
            .into_iter()
            .flat_map(|it| it.neg_z_hoisted_children());
        let pos_z = hoisted
            .into_iter()
            .flat_map(|it| it.pos_z_hoisted_children());
        let children = self.node.paint_children.borrow();
        let ids = (neg_z.map(|child| child.node_id))
            .chain(children.iter().flatten().copied())
            .chain(pos_z.map(|child| child.node_id));

        let mut runs: SmallVec<[ChildRun; 1]> = SmallVec::new();
        let mut has_content = false;
        let mut count = 0;
        for id in ids {
            let is_legend = self.node.rendered_legend_contains(id);
            let is_below_text = tree[id].position() == Position::Static || tree[id].z_index() < 0;
            if !has_content && !(is_legend && is_below_text) {
                has_content = true;
                runs.push(ChildRun::new(false, count));
            }
            if runs.last().is_none_or(|run| run.is_legend != is_legend) {
                runs.push(ChildRun::new(is_legend, count));
            }
            count += 1;
            if let Some(run) = runs.last_mut() {
                run.children.end = count;
            }
        }
        if !has_content {
            runs.push(ChildRun::new(false, count));
        }
        runs
    }

    /// Follow the layout edges skipped by lifting and z-index hoisting, including
    /// the edge into the painter itself. Ordinary children take just one step.
    fn hides_paint_child(&self, mut child: NodeId) -> bool {
        let tree = self.node.tree();
        while let Some(id) = tree[child].layout_parent.get() {
            let parent = &tree[id];
            if parent.flags.is_inline_root()
                && parent
                    .element_data()
                    .and_then(|el| el.inline_layout_data.as_ref())
                    .is_some_and(|layout| layout.text_overflow.is_some())
            {
                let mut cache = self.hidden_inline_boxes.borrow_mut();
                let hidden = cache.entry(id).or_insert_with(|| {
                    if id == self.node.id {
                        self.text_overflow_hidden_boxes()
                    } else {
                        self.element_cx(parent, *parent.final_layout(), Affine::IDENTITY, None)
                            .text_overflow_hidden_boxes()
                    }
                });
                if hidden.contains(&child) {
                    return true;
                }
            }
            if id == self.node.id {
                break;
            }
            child = id;
        }
        false
    }

    /// The in-flow inline boxes of this inline root that `text-overflow` hides.
    fn text_overflow_hidden_boxes(&self) -> HashSet<NodeId> {
        let mut hidden = HashSet::new();
        let Some(text_layout) = self.element.inline_layout_data.as_ref() else {
            return hidden;
        };
        if text_layout.layout.inline_boxes().len() == 0 {
            return hidden;
        }
        for &(line_index, cut) in self.text_overflow_cuts() {
            let Some(line) = text_layout.layout.get(line_index) else {
                continue;
            };
            for item in line.items() {
                if let PositionedLayoutItem::InlineBox(ibox) = item
                    && cut.hides(ibox.x, ibox.x + ibox.width)
                {
                    hidden.insert(NodeId::from_u64(ibox.id));
                }
            }
        }
        hidden
    }

    fn draw_inline_layout(&self, scene: &mut impl PaintScene, pos: Point) {
        if self.node.flags.is_inline_root() {
            let text_layout = self.element
                .inline_layout_data
                .as_ref()
                .unwrap_or_else(|| {
                    panic!("Tried to render node marked as inline root that does not have an inline layout: {:?}", self.node);
                });

            // Text keeps its unrounded position; only box edges are snapped to whole pixels.
            let subpixel_offset = text_layout.content_box_subpixel_offset;
            let pos = Point {
                x: pos.x + subpixel_offset.x as f64,
                y: pos.y + subpixel_offset.y as f64 + text_layout.block_offset as f64,
            };
            let transform =
                self.transform * Affine::translate((pos.x * self.scale, pos.y * self.scale));

            // Render the boxes of inline elements (e.g. `<span style="background: ...">`)
            // behind the text and selection highlight.
            self.draw_inline_boxes(scene, text_layout, transform);
            let mut styles = text_layout.layout.styles().iter();
            if styles.any(|style| style.brush.first_letter.is_some()) {
                crate::text::draw_first_letter_background(
                    scene,
                    text_layout.layout.lines(),
                    self.context.dom,
                    transform,
                    self.node.id,
                    self.scale,
                );
            }

            // Render text selection highlight (if any) using cached selection ranges
            if let Some(&(sel_start, sel_end)) = self.context.selection_ranges.get(&self.node.id) {
                crate::text::draw_text_selection(
                    scene,
                    &text_layout.layout,
                    transform,
                    sel_start,
                    sel_end,
                    self.context.dom,
                    self.node.id,
                );
            }

            // Render text
            let options = TextPaintOptions {
                marker_clip: None,
                scale: self.scale,
                brush_override: None,
                hint: self.visual_zoom == 1.0,
                propagate_decorations: true,
            };
            let mut draw_text_context = self.context.draw_text_context.borrow_mut();
            crate::text::stroke_text(
                scene,
                text_layout.layout.lines(),
                &text_layout.text,
                self.context.dom,
                transform,
                options,
                self.node.id,
                &mut draw_text_context,
                self.text_overflow_cuts(),
            );
            self.draw_text_overflow_markers(
                scene,
                text_layout,
                transform,
                options,
                &mut draw_text_context,
            );
        }
    }

    /// Paints the backgrounds, borders, shadows and outlines of the non-atomic inline boxes in the lines of
    /// this inline root, whose own box is painted like that of any other block.
    fn draw_inline_boxes(
        &self,
        scene: &mut impl PaintScene,
        text_layout: &TextLayout,
        transform: Affine,
    ) {
        let root_id = self.node.id;
        let tree = self.node.tree();
        // Most text has no such boxes
        let mut spans = text_layout.layout.styles().iter().map(|s| s.brush.id);
        if !spans.any(|id| id != root_id && tree.get(id).is_some_and(paints_inline_box)) {
            return;
        }
        for fragment in self.node.inline_fragments(paints_inline_box) {
            let Some(node) = tree.get(fragment.node_id) else {
                continue;
            };
            let offset = crate::text::inline_offset(self.context.dom, node.id, root_id, self.scale);
            let transform = transform * Affine::translate(offset);
            let rect = fragment.rect.map(f64::from);
            let rect = Rect::new(rect.left, rect.top, rect.right, rect.bottom);
            let rect = crate::text::snap_to_pixels(rect, transform);
            let (left, right) = (fragment.has_left_side, fragment.has_right_side);
            let open_at_breaks = |edges: taffy::Rect<f32>| taffy::Rect {
                left: if left { edges.left } else { 0.0 },
                right: if right { edges.right } else { 0.0 },
                ..edges
            };
            let layout = Layout {
                size: taffy::Size {
                    width: (rect.width() / self.scale) as f32,
                    height: (rect.height() / self.scale) as f32,
                },
                border: open_at_breaks(fragment.edges.border),
                padding: open_at_breaks(fragment.edges.padding),
                ..Layout::default()
            };
            let transform = transform * Affine::translate(rect.origin().to_vec2());
            let mut cx = self.context.element_cx(node, layout, transform, None);
            if !left || !right {
                // Those at the open sides don't make the others smaller
                let mut radii = resolve_border_radii(&cx.style, &layout, self.scale);
                if !left {
                    (radii.top_left, radii.bottom_left) = (Vec2::ZERO, Vec2::ZERO);
                }
                if !right {
                    (radii.top_right, radii.bottom_right) = (Vec2::ZERO, Vec2::ZERO);
                }
                let frame = &cx.frame;
                cx.frame = CssBox::new(
                    frame.border_box,
                    frame.border_width,
                    frame.padding_width,
                    radii,
                );
            }
            cx.draw_outline(scene);
            cx.draw_outset_box_shadow(scene);
            cx.draw_background(scene);
            cx.draw_inset_box_shadow(scene);
            cx.draw_border(scene);
        }
    }

    fn draw_text_input_text(&self, scene: &mut impl PaintScene, pos: Point) {
        // Render the text in text inputs
        if let Some(input_data) = self.text_input {
            // For single-line inputs, add an offset to vertically center the text input layout
            // within the content box of it's node.
            let y_offset = self.node.text_input_v_centering_offset();
            let subpixel_offset = input_data.content_box_subpixel_offset;
            let pos = Point {
                x: pos.x + subpixel_offset.x as f64,
                y: pos.y + subpixel_offset.y as f64 + y_offset,
            };

            // Apply the scroll offset (stored in CSS pixels, scaled here to device pixels) so
            // that the caret stays visible. Single-line inputs scroll horizontally; multi-line
            // inputs scroll vertically.
            let scroll_offset = input_data.scroll_offset as f64 * self.scale;
            let (scroll_x, scroll_y) = if input_data.is_multiline {
                (0.0, scroll_offset)
            } else {
                (scroll_offset, 0.0)
            };

            let transform = self.transform
                * Affine::translate((pos.x * self.scale - scroll_x, pos.y * self.scale - scroll_y));

            if self.node.is_focussed() {
                // Render selection/caret
                for (rect, _line_idx) in input_data.editor.selection_geometry().iter() {
                    scene.fill(
                        Fill::NonZero,
                        transform,
                        SELECTION_COLOR,
                        None,
                        &convert_rect(rect),
                        AntiAliasing::Enabled,
                    );
                }
            }

            let placeholder = input_data
                .placeholder
                .as_ref()
                .filter(|_| input_data.editor.displayed_text().is_empty());
            let (layout, brush_override) = match placeholder {
                Some(placeholder) => (
                    placeholder.editor.try_layout(),
                    Some(
                        placeholder
                            .style
                            .get_inherited_text()
                            .color
                            .as_srgb_color()
                            .multiply_alpha(placeholder.style.get_effects().opacity),
                    ),
                ),
                None => (input_data.editor.try_layout(), None),
            };
            if let Some(layout) = layout {
                // A hint may have a different line height from the caret.
                let transform = if placeholder.is_some() && !input_data.is_multiline {
                    let center =
                        (self.frame.content_box().height() - f64::from(layout.height())) / 2.0;
                    transform * Affine::translate((0.0, center - y_offset * self.scale))
                } else {
                    transform
                };
                let mut draw_text_context = self.context.draw_text_context.borrow_mut();
                crate::text::stroke_text(
                    scene,
                    layout.lines(),
                    "",
                    self.context.dom,
                    transform,
                    TextPaintOptions {
                        marker_clip: None,
                        scale: self.scale,
                        brush_override,
                        hint: self.visual_zoom == 1.0,
                        propagate_decorations: false,
                    },
                    self.node.id,
                    &mut draw_text_context,
                    &[],
                );
            }

            // Paint the actual editor's caret over the hint.
            if self.node.is_focussed()
                && input_data.editor.selection_is_collapsed()
                && let Some(cursor) = input_data.editor.cursor_geometry(1.5)
            {
                let color = self.style.get_inherited_text().color;
                let caret_color = match &self.style.get_inherited_ui().caret_color.0 {
                    ColorOrAuto::Auto => color,
                    ColorOrAuto::Color(caret_color) => caret_color.resolve_to_absolute(&color),
                };

                // At an empty right-aligned line's start Parley places the caret outside the clip.
                let mut cursor = convert_rect(&cursor);
                let right = self.frame.content_box().width();
                if input_data.editor.displayed_text().is_empty() && cursor.x1 > right {
                    cursor.x0 = right - cursor.width();
                    cursor.x1 = right;
                }
                scene.fill(
                    Fill::NonZero,
                    transform,
                    caret_color.as_srgb_color(),
                    None,
                    &cursor,
                    AntiAliasing::Enabled,
                );
            }
        }
    }

    fn draw_marker(&self, scene: &mut impl PaintScene, pos: Point) {
        if let Some(ListItemLayout {
            marker,
            position: ListItemLayoutPosition::Outside(layout),
            content_box_subpixel_offset,
            first_baseline,
            ..
        }) = self.list_item
        {
            let x_padding = match marker {
                Marker::Char(_) => 8.0,
                Marker::String(_) => 0.0,
            };
            // Place the marker outside the list item's inline-start border edge
            // (`pos` is the origin of its content box)
            let item_layout = self.node.final_layout();
            let left_inset = item_layout.padding.left + item_layout.border.left;
            let x_offset = match self.style.clone_direction() {
                Direction::Ltr => -(left_inset + x_padding + layout.full_width() / layout.scale()),
                Direction::Rtl => item_layout.size.width - left_inset + x_padding,
            };

            let first_line = self
                .element
                .inline_layout_data
                .as_ref()
                .and_then(|text_layout| Some((text_layout, text_layout.layout.lines().next()?)));
            // A float that shortens the line moves the marker with it
            let float_offset = first_line.as_ref().map_or(0.0, |(_, line)| {
                let metrics = line.metrics();
                match self.style.clone_direction() {
                    Direction::Ltr => metrics.inline_min_coord / layout.scale(),
                    Direction::Rtl => (metrics.inline_max_coord / layout.scale()
                        - item_layout.content_box_width())
                    .min(0.0),
                }
            });
            let x_offset = x_offset + float_offset;

            // Align the marker with the baseline of the first line of text in the list item
            let y_offset = if let Some((text_layout, first_text_line)) = &first_line {
                (first_text_line.metrics().baseline
                    - layout.lines().next().unwrap().metrics().baseline)
                    / layout.scale()
                    + text_layout.block_offset
            } else if let Some(baseline) = first_baseline {
                baseline - layout.lines().next().unwrap().metrics().baseline / layout.scale()
            } else {
                0.0
            };

            let pos = Point {
                x: pos.x + (content_box_subpixel_offset.x + x_offset) as f64,
                y: pos.y + (content_box_subpixel_offset.y + y_offset) as f64,
            };

            let transform =
                self.transform * Affine::translate((pos.x * self.scale, pos.y * self.scale));

            let mut draw_text_context = self.context.draw_text_context.borrow_mut();
            crate::text::stroke_text(
                scene,
                layout.lines(),
                "",
                self.context.dom,
                transform,
                TextPaintOptions {
                    marker_clip: None,
                    scale: self.scale,
                    brush_override: None,
                    hint: self.visual_zoom == 1.0,
                    propagate_decorations: false,
                },
                self.node.id,
                &mut draw_text_context,
                &[],
            );
        }
    }

    fn draw_children(
        &self,
        scene: &mut impl PaintScene,
        parent_style_transform: Affine,
        clip_rect: Rect,
    ) {
        let mut indices = 0..;
        let mut is_hidden = |id: NodeId| {
            let is_painted = indices
                .next()
                .is_some_and(|index| self.painted_children.contains(&index));
            !is_painted || self.hides_paint_child(id)
        };

        // Negative z_index hoisted nodes
        if let Some(hoisted) = &self.node.stacking_context {
            let children = hoisted.neg_z_hoisted_children();
            let children = children.filter(|child| !is_hidden(child.node_id));
            self.draw_hoisted_children(scene, hoisted, children, parent_style_transform, clip_rect);
        }

        // Regular children
        if let Some(children) = &*self.node.paint_children.borrow() {
            for child_id in children {
                if is_hidden(*child_id) {
                    continue;
                }
                // Fixed-position children of the root element are positioned against
                // the viewport and do not scroll with it, so cancel out the viewport
                // scroll (applied in `paint_scene`). A fixed box contained by a
                // transformed ancestor scrolls with it like any out-of-flow box.
                let child = &self.context.dom.as_ref().tree()[*child_id];
                let child_transform = if child.is_fixed_to_viewport() {
                    let scroll = self.context.dom.as_ref().viewport_scroll();
                    parent_style_transform.pre_translate(kurbo::Vec2 {
                        x: scroll.x * self.scale,
                        y: scroll.y * self.scale,
                    })
                } else if let Some(offset) = child.lifted_paint_offset(self.node.id) {
                    parent_style_transform.pre_translate(kurbo::Vec2 {
                        x: offset.x as f64 * self.scale,
                        y: offset.y as f64 * self.scale,
                    })
                } else {
                    parent_style_transform
                };
                self.render_node(scene, *child_id, child_transform, clip_rect);
            }
        }

        // Positive z_index hoisted nodes
        if let Some(hoisted) = &self.node.stacking_context {
            let children = hoisted.pos_z_hoisted_children();
            let children = children.filter(|child| !is_hidden(child.node_id));
            self.draw_hoisted_children(scene, hoisted, children, parent_style_transform, clip_rect);
        }
    }

    /// Draw children inside of the clips of the boxes between them and this stacking-context root.
    /// Neighbours with the same clips share the layers.
    fn draw_hoisted_children<'b>(
        &self,
        scene: &mut impl PaintScene,
        hoisted: &StackingContext,
        children: impl Iterator<Item = &'b HoistedPaintChild>,
        transform: Affine,
        clip_rect: Rect,
    ) {
        let tree = self.node.tree();
        let mut visible_area = None;
        // The clips of the last child, and how many layers there are for them
        let mut current: Option<HoistedClip> = None;
        let mut layers = 0;
        for child in children {
            let position = child.position(tree, self.node.id);
            let position = Vec2::new(position.x as f64, position.y as f64) * self.scale;
            let child_transform = transform.pre_translate(position);

            let key = (child.clipped_by(), hoisted.clip(child, tree, self.node.id));
            if current.as_ref().is_some_and(|it| it.key != key) {
                current = None;
                self.pop_layers(scene, std::mem::take(&mut layers));
            }
            let Some(bounds) = key.1 else {
                self.render_node(scene, child.node_id, child_transform, clip_rect);
                continue;
            };
            let clip = current.get_or_insert_with(|| {
                let visible_area = *visible_area.get_or_insert_with(|| {
                    let origin = Vec2::new(self.context.initial_x, self.context.initial_y);
                    (transform.inverse()).transform_rect_bbox(clip_rect + origin)
                });
                HoistedClip {
                    key,
                    ..self.hoisted_clip(child, bounds, visible_area)
                }
            });
            if clip.bounds.is_zero_area() {
                continue;
            }
            if layers == 0 && !self.paints_within(&tree[child.node_id], position, clip.uncut) {
                layers = self.push_hoisted_clip(scene, clip, transform);
            }
            let bounds = transform.transform_rect_bbox(clip.bounds)
                - Vec2::new(self.context.initial_x, self.context.initial_y);
            let clip_rect = clip_rect.intersect(bounds);
            self.render_node(scene, child.node_id, child_transform, clip_rect);
        }
        self.pop_layers(scene, layers);
    }

    fn pop_layers(&self, scene: &mut impl PaintScene, count: usize) {
        for _ in 0..count {
            self.layer_manager.maybe_pop_layer(scene, true);
        }
    }

    /// The clips of a hoisted child of this stacking-context root, which are all in `bounds`. Leaves
    /// out what does not cut anything in `visible_area`, which is in device pixels relative to the
    /// root. Empty if nothing is visible.
    fn hoisted_clip(
        &self,
        child: &HoistedPaintChild,
        bounds: Rect,
        visible_area: Rect,
    ) -> HoistedClip {
        let bounds = bounds.scale_from_origin(self.scale);
        // The area is not finite if the transform is not invertible.
        if !visible_area.is_finite() || bounds.intersect(visible_area).is_zero_area() {
            return HoistedClip::default();
        }
        let unbounded = Rect::new(
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
            f64::INFINITY,
            f64::INFINITY,
        );
        // An axis without a clip gets edges that are far enough away.
        let reach = visible_area.inflate(UNCLIPPED_REACH, UNCLIPPED_REACH);
        let mut clip = HoistedClip {
            bounds: bounds.intersect(reach),
            uncut: unbounded,
            ..Default::default()
        };
        let mut rect = reach;
        let mut rounded_bounds = visible_area;
        child.visit_clips(self.node.tree(), self.node.id, |it| {
            let bounds = it.rect.scale_from_origin(self.scale);
            let shape = self.rounded_overflow_clip(&it);
            let uncut = shape.as_ref().map_or(bounds, |(_, shape)| {
                bounds.intersect(rounded_rect_inside(shape) + it.position * self.scale)
            });
            if contains_rect(uncut, visible_area) {
                return;
            }
            clip.uncut = clip.uncut.intersect(uncut);
            if let Some(shape) = shape {
                rounded_bounds = rounded_bounds.intersect(bounds);
                clip.rounded.push(shape);
            } else {
                rect = rect.intersect(bounds);
            }
        });
        clip.rect = (!contains_rect(rect, rounded_bounds)).then_some(rect);
        clip
    }

    /// The overflow clip of a box around a hoisted child, if it has rounded corners, and where it is
    fn rounded_overflow_clip(
        &self,
        clip: &AncestorClip,
    ) -> Option<(Vec2, anyrender::NonUniformRoundedRect)> {
        let styles = clip.node.primary_styles().filter(|_| clip.is_overflow)?;
        let mut frame = create_css_rect(&styles, clip.node.final_layout(), self.scale);
        if !frame.has_border_radius() {
            return None;
        }
        if let Some(legend) = clip.node.legend_geometry() {
            frame = fieldset_content_box(&frame, &legend, self.scale);
        }
        let shape = overflow_clip_shape(&frame, clip.node.clipped_axes());
        Some((clip.position * self.scale, shape))
    }

    /// Push the layers of a clip, and return their number.
    fn push_hoisted_clip(
        &self,
        scene: &mut impl PaintScene,
        clip: &HoistedClip,
        transform: Affine,
    ) -> usize {
        let mut count = 0;
        let mut push = |transform, shape: &anyrender::NonUniformRoundedRect| {
            count += self.layer_manager.maybe_push_layer(
                scene,
                true,
                BlendMode::default(),
                1.0,
                transform,
                shape,
                None,
                None,
            ) as usize;
        };
        if let Some(rect) = clip.rect {
            push(transform, &rect.into());
        }
        for (position, shape) in &clip.rounded {
            push(transform.pre_translate(*position), shape);
        }
        count
    }

    /// Whether a box paints only inside of `area`. Just looks at the box itself, so the answer is
    /// no for boxes with content.
    fn paints_within(&self, node: &Node, position: Vec2, area: Rect) -> bool {
        let (Some(element), Some(style)) = (node.element_data(), node.primary_styles()) else {
            return false;
        };
        let size = node.final_layout().size;
        let location = node.visual_location();
        let origin = Point::new(location.x as f64, location.y as f64);
        let border_box = Rect::from_origin_size(origin, (size.width as f64, size.height as f64));
        contains_rect(area, border_box.scale_from_origin(self.scale) + position)
            && node.paint_children.borrow().iter().flatten().next().is_none()
            && (node.stacking_context.as_ref()).is_none_or(|it| it.children.is_empty())
            && element.inline_layout_data.is_none()
            && element.list_item_data.is_none()
            && matches!(element.special_data, SpecialElementData::None)
            // The borders of a cell can reach out of it
            && style.clone_display().inside() != DisplayInside::TableCell
            && node.transform().is_none()
            && style.get_effects().filter.0.is_empty()
            && style.get_effects().box_shadow.0.is_empty()
            && !has_outline(&style)
    }

    #[cfg(feature = "svg")]
    fn draw_svg(&self, scene: &mut impl PaintScene) {
        use style::properties::generated::longhands::object_fit::computed_value::T as ObjectFit;

        let Some(svg) = self.svg else {
            return;
        };

        let content_box = self.frame.content_box();
        let width = content_box.width() as f32;
        let height = content_box.height() as f32;
        let svg_size = svg.tree.size();

        // See https://www.w3.org/TR/SVG2/coords.html#ViewBoxAttribute
        if !(width > 0.0 && height > 0.0) || svg.intrinsic_dimensions.degenerate_view_box {
            return;
        }

        let x = content_box.origin().x;
        let y = content_box.origin().y;

        // An SVG with an aspect ratio but no natural size is sized by the default sizing
        // algorithm, which for `none` and `scale-down` contains it within the content box.
        let object_fit = match self.style.clone_object_fit() {
            ObjectFit::None | ObjectFit::ScaleDown
                if svg.intrinsic_width().is_none()
                    && svg.intrinsic_height().is_none()
                    && svg.viewbox_aspect_ratio().is_some() =>
            {
                ObjectFit::Contain
            }
            object_fit => object_fit,
        };
        let object_position = self.style.get_object_position();

        // Apply object-fit algorithm
        let container_size = taffy::Size { width, height };
        let object_size = taffy::Size {
            width: svg_size.width(),
            height: svg_size.height(),
        };
        let paint_size = compute_object_fit(container_size, Some(object_size), object_fit);

        // Compute object-position
        let x_offset = object_position.horizontal.resolve(
            CSSPixelLength::new(container_size.width - paint_size.width) / self.scale as f32,
        ) * self.scale as f32;
        let y_offset = object_position.vertical.resolve(
            CSSPixelLength::new(container_size.height - paint_size.height) / self.scale as f32,
        ) * self.scale as f32;
        let x = x + x_offset.px() as f64;
        let y = y + y_offset.px() as f64;

        let is_inline = self.node.data.is_element_with_tag_name(&local_name!("svg"));
        // Only a `viewBox` scales the content of an inline `<svg>` to its size, and `zoom` does
        let viewport = if is_inline && svg.viewbox_aspect_ratio().is_none() {
            Affine::scale(self.scale * f64::from(self.style.effective_zoom.value()))
        } else {
            svg_viewport_affine(svg, paint_size.width, paint_size.height)
        };
        let transform = self.transform * Affine::translate(Vec2 { x, y }) * viewport;

        // An inline `<svg>`'s `transform` attribute is applied inside the tree, so its
        // viewport clip is left to `overflow`.
        if is_inline {
            self.with_replaced_content_clip(
                scene,
                container_size,
                paint_size,
                x_offset.px(),
                y_offset.px(),
                |scene| {
                    self.draw_svg_image(scene, svg, transform);
                },
            );
            return;
        }

        // An SVG image's root viewport clips its content, as does the content box when
        // the object-fit rect overflows it. The viewport is rounded out to whole pixels
        // so its clip doesn't anti-alias the content's own edges a second time.
        let viewport_rect = Rect::new(
            x,
            y,
            x + paint_size.width as f64,
            y + paint_size.height as f64,
        )
        .expand();
        self.context.layer_manager.maybe_with_layer(
            scene,
            true,
            BlendMode::default(),
            1.0,
            self.transform,
            &viewport_rect.intersect(content_box),
            None,
            None,
            |scene| {
                self.draw_svg_image(scene, svg, transform);
            },
        );
    }

    /// Clip replaced content to the content box when its object-fit/object-position
    /// rect overflows it.
    fn with_replaced_content_clip<S: PaintScene>(
        &self,
        scene: &mut S,
        container_size: taffy::Size<f32>,
        paint_size: taffy::Size<f32>,
        x_offset: f32,
        y_offset: f32,
        paint: impl FnOnce(&mut S),
    ) {
        let overflows = x_offset < 0.0
            || y_offset < 0.0
            || x_offset + paint_size.width > container_size.width
            || y_offset + paint_size.height > container_size.height;
        self.context.layer_manager.maybe_with_layer(
            scene,
            overflows,
            BlendMode::default(),
            1.0,
            self.transform,
            &self.frame.content_box_path(),
            None,
            None,
            paint,
        );
    }

    fn draw_image(&self, scene: &mut impl PaintScene) {
        if let Some(image) = self.element.raster_image_data() {
            let content_box = self.frame.content_box();
            if content_box.width() <= 0.0 || content_box.height() <= 0.0 {
                return;
            }
            let x = content_box.origin().x;
            let y = content_box.origin().y;

            let object_fit = self.style.clone_object_fit();
            let object_position = self.style.get_object_position();
            let image_rendering = self.style.clone_image_rendering();
            let quality = to_image_quality(image_rendering);

            // Apply object-fit algorithm
            let container_size = taffy::Size {
                width: content_box.width() as f32,
                height: content_box.height() as f32,
            };
            let object_size = taffy::Size {
                width: image.width as f32,
                height: image.height as f32,
            };
            let paint_size = compute_object_fit(container_size, Some(object_size), object_fit);

            // Compute object-position
            let x_offset = object_position.horizontal.resolve(
                CSSPixelLength::new(container_size.width - paint_size.width) / self.scale as f32,
            ) * self.scale as f32;
            let y_offset = object_position.vertical.resolve(
                CSSPixelLength::new(container_size.height - paint_size.height) / self.scale as f32,
            ) * self.scale as f32;
            let x = x + x_offset.px() as f64;
            let y = y + y_offset.px() as f64;

            let x_scale = paint_size.width as f64 / object_size.width as f64;
            let y_scale = paint_size.height as f64 / object_size.height as f64;
            let transform = self
                .transform
                .pre_translate(Vec2 { x, y })
                .pre_scale_non_uniform(x_scale, y_scale);

            self.with_replaced_content_clip(
                scene,
                container_size,
                paint_size,
                x_offset.px(),
                y_offset.px(),
                |scene| {
                    scene.draw_image(to_peniko_image(image, quality).as_ref(), transform);
                },
            );
        }
    }

    #[cfg(feature = "custom-widget")]
    fn draw_custom_widget(&self, scene: &mut impl PaintScene) {
        if let Some(widget_scene) = self.custom_widget_scene {
            let Point { x, y } = self.frame.content_box().origin();
            let transform = self.transform.pre_translate(Vec2 { x, y });

            // TODO: eliminate clone
            scene.append_scene(widget_scene.clone(), transform);
        }
    }

    fn draw_sub_document(&self, scene: &mut impl PaintScene) {
        if let Some(sub_doc) = self.element.sub_doc_data().map(|doc| doc.inner()) {
            let content_box = self.frame.content_box();
            let width = (content_box.width() * self.visual_zoom) as u32;
            let height = (content_box.height() * self.visual_zoom) as u32;

            // TODO: Support arbitrary transforms of subdocuments
            let origin = self.transform * content_box.origin();

            let painter = BlitzDomPainter::new(
                &sub_doc,
                self.visual_zoom,
                width,
                height,
                origin,
                #[cfg(feature = "svg")]
                self.svg_budget,
                self.custom_widget_scenes,
            );
            painter.paint_scene(scene);
        }
    }

    fn stroke_devtools(&self, scene: &mut impl PaintScene) {
        if self.devtools.show_layout {
            let shape = &self.frame.border_box;
            let stroke = Stroke::new(self.scale);

            let display_inside = self
                .node
                .display_style()
                .map_or(DisplayInside::Flow, |display| display.inside());
            let stroke_color = match display_inside {
                DisplayInside::Flow | DisplayInside::FlowRoot | DisplayInside::TableCell => {
                    Color::new([1.0, 0.0, 0.0, 1.0])
                }
                DisplayInside::Grid
                | DisplayInside::GridLanes
                | DisplayInside::Table
                | DisplayInside::None
                | DisplayInside::Contents => Color::new([0.0, 0.0, 1.0, 1.0]),
                // Unmapped display types fall back to flex layout.
                _ => Color::new([0.0, 1.0, 0.0, 1.0]),
            };

            scene.stroke(
                &stroke,
                self.transform,
                stroke_color,
                None,
                &shape,
                AntiAliasing::Enabled,
            );
        }
    }
}
impl<'dom, 'a> std::ops::Deref for ElementCx<'dom, 'a> {
    type Target = BlitzDomPainter<'dom, 'a>;
    fn deref(&self) -> &Self::Target {
        self.context
    }
}

fn insets_from_taffy_rect(input: taffy::Rect<f64>) -> Insets {
    Insets {
        x0: input.left,
        y0: input.top,
        x1: input.right,
        y1: input.bottom,
    }
}

/// The clips that the boxes around a hoisted child have, in device pixels relative to the border box
/// of the stacking-context root
#[derive(Default)]
struct HoistedClip {
    /// Children with the same innermost clipping box and bounds are in the same clips.
    key: (Option<NodeId>, Option<Rect>),
    /// All of them, but for rounded corners
    bounds: Rect,
    /// A box in here is not cut.
    uncut: Rect,
    /// The layers: all clips that are rectangles, and the others with the positions of their boxes
    rect: Option<Rect>,
    rounded: SmallVec<[(Vec2, anyrender::NonUniformRoundedRect); 1]>,
}

/// Whether `inner` is in `outer`, but for rounding errors
fn contains_rect(outer: Rect, inner: Rect) -> bool {
    const TOLERANCE: f64 = 0.01;
    outer.x0 <= inner.x0 + TOLERANCE
        && outer.y0 <= inner.y0 + TOLERANCE
        && outer.x1 >= inner.x1 - TOLERANCE
        && outer.y1 >= inner.y1 - TOLERANCE
}

/// A rectangle that the rounded corners of a shape do not cut
fn rounded_rect_inside(shape: &anyrender::NonUniformRoundedRect) -> Rect {
    // It touches the ellipses of the corners in the middle.
    const INSET: f64 = 1.0 - std::f64::consts::FRAC_1_SQRT_2;
    let (rect, radii) = (shape.rect, shape.radii);
    Rect {
        x0: rect.x0 + INSET * radii.top_left.x.max(radii.bottom_left.x),
        y0: rect.y0 + INSET * radii.top_left.y.max(radii.top_right.y),
        x1: rect.x1 - INSET * radii.top_right.x.max(radii.bottom_right.x),
        y1: rect.y1 - INSET * radii.bottom_left.y.max(radii.bottom_right.y),
    }
}

fn has_outline(style: &ComputedValues) -> bool {
    matches!(style.get_outline().outline_style, OutlineStyle::BorderStyle(it) if !it.none_or_hidden())
}

fn snapped_insets(inset: taffy::Rect<f32>, scale: f64) -> Insets {
    insets_from_taffy_rect(inset.map(|v| (f64::from(v) * scale).round()))
}

/// The box of a fieldset with a rendered legend that its content is clipped to
fn fieldset_content_box(frame: &CssBox, legend: &LegendGeometry, scale: f64) -> CssBox {
    CssBox::new(
        frame.border_box,
        add_insets(
            frame.border_width,
            snapped_insets(legend.content_inset, scale),
        ),
        frame.padding_width,
        frame.border_radii,
    )
}

/// Convert Stylo and Taffy types into Kurbo types
fn create_css_rect(style: &ComputedValues, layout: &Layout, scale: f64) -> CssBox {
    // Resolve and rescale
    // We have to scale since document pixels are not same same as rendered pixels
    let width: f64 = layout.size.width as f64;
    let height: f64 = layout.size.height as f64;
    let border_box = Rect::new(0.0, 0.0, width * scale, height * scale);
    let border = insets_from_taffy_rect(layout.border.map(|p| p as f64 * scale));
    let padding = insets_from_taffy_rect(layout.padding.map(|p| p as f64 * scale));

    let border_radii = resolve_border_radii(style, layout, scale);
    CssBox::new(border_box, border, padding, border_radii)
}

fn resolve_border_radii(
    style: &ComputedValues,
    layout: &Layout,
    scale: f64,
) -> NonUniformRoundedRectRadii {
    // Resolve the radii to a length. need to downscale since the radii are in document pixels
    let resolve_w = CSSPixelLength::new(layout.size.width);
    let resolve_h = CSSPixelLength::new(layout.size.height);
    let resolve_radii = |radius: &BorderCornerRadius| -> Vec2 {
        Vec2 {
            x: scale * radius.0.width.0.resolve(resolve_w).px() as f64,
            y: scale * radius.0.height.0.resolve(resolve_h).px() as f64,
        }
    };
    let s_border = style.get_border();
    NonUniformRoundedRectRadii {
        top_left: resolve_radii(&s_border.border_top_left_radius),
        top_right: resolve_radii(&s_border.border_top_right_radius),
        bottom_right: resolve_radii(&s_border.border_bottom_right_radius),
        bottom_left: resolve_radii(&s_border.border_bottom_left_radius),
    }
}

/// Far enough past any viewport that an unclipped axis never clips, and small enough
/// that f32 path coordinates keep the clipped edges exact.
const UNCLIPPED_REACH: f64 = 1.0e6;

/// The overflow clip shape of a frame: its padding box, opened out along any axis
/// that does not clip.
fn overflow_clip_shape(
    frame: &CssBox,
    clipped_axes: BlitzPoint<bool>,
) -> anyrender::NonUniformRoundedRect {
    match clipped_axes {
        BlitzPoint { x: true, y: false } => {
            let rect = frame.padding_box();
            Rect::new(
                rect.x0,
                rect.y0 - UNCLIPPED_REACH,
                rect.x1,
                rect.y1 + UNCLIPPED_REACH,
            )
            .into()
        }
        BlitzPoint { x: false, y: true } => {
            let rect = frame.padding_box();
            Rect::new(
                rect.x0 - UNCLIPPED_REACH,
                rect.y0,
                rect.x1 + UNCLIPPED_REACH,
                rect.y1,
            )
            .into()
        }
        _ => frame.padding_box_shape(),
    }
}
