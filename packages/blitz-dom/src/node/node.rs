use super::SpecialElementData;
use crate::Document;
use crate::layout::damage::ALL_DAMAGE;
use crate::layout::inline::{InlineFragment, padded_fragments};
use crate::layout::paint_tree::{HoistedPaintChild, StackingContext};
use crate::stylo::BlitzNode;
use bitflags::bitflags;
use blitz_traits::events::{
    BlitzPointerEvent, BlitzPointerId, BlitzScrollEvent, DomEventData, HitResult, PointerCoords,
};
use blitz_traits::node_id::NodeId;
use blitz_traits::shell::ShellProvider;
use keyboard_types::Modifiers;
use kurbo::{Affine, Rect as KurboRect};
use markup5ever::{LocalName, local_name};
use parley::{BreakReason, Cluster, ClusterSide, PositionedLayoutItem};
use selectors::matching::ElementSelectorFlags;
use smallvec::SmallVec;
use std::cell::{Cell, RefCell};
use std::fmt::Write;
use std::ops::Deref;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use style::computed_values::flex_direction::T as FlexDirection;
use style::computed_values::isolation::T as Isolation;
use style::computed_values::overflow_x::T as Overflow;
use style::computed_values::visibility::T as Visibility;
use style::computed_values::white_space_collapse::T as WhiteSpaceCollapse;
use style::dom::{OpaqueNode, TDocument};
use style::invalidation::element::restyle_hints::RestyleHint;
use style::properties::ComputedValues;
use style::properties::generated::longhands::position::computed_value::T as Position;
use style::selector_parser::{PseudoElement, RestyleDamage};
use style::servo_arc::Arc as ServoArc;
use style::shared_lock::SharedRwLock;
use style::stylesheets::UrlExtraData;
use style::values::computed::Display as StyloDisplay;
use style::values::computed::{Contain, Rotate};
use style::values::generics::transform::{Scale, Translate};
use style::values::specified::box_::{DisplayInside, DisplayOutside};
use style_dom::ElementState;
use style_traits::values::ToCss;
use stylo_taffy::CopyStyleGetters;
use stylo_taffy::WritingModeExt;
use taffy::{Cache, prelude::Layout};
use thin_vec::ThinVec;

use super::stylo_data::{ComputedStyleRef, StyloData};
use super::{Attribute, DocumentData, ElementData, LayoutData, ListItemLayout};

/// A clip without bounds
pub(crate) const UNCLIPPED: KurboRect = KurboRect {
    x0: f64::NEG_INFINITY,
    y0: f64::NEG_INFINITY,
    x1: f64::INFINITY,
    y1: f64::INFINITY,
};

/// Whether a point is inside of a clip or on its edge. Nothing is in an empty one.
fn clip_contains(clip: KurboRect, x: f32, y: f32) -> bool {
    clip.x0 < clip.x1
        && clip.y0 < clip.y1
        && (clip.x0..=clip.x1).contains(&(x as f64))
        && (clip.y0..=clip.y1).contains(&(y as f64))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplayOuter {
    Block,
    Inline,
    None,
}

bitflags! {
    #[derive(Clone, Copy, PartialEq)]
    pub struct NodeFlags: u32 {
        /// Whether the node is the root node of an Inline Formatting Context
        const IS_INLINE_ROOT = 0b00000001;
        /// Whether the node is the root node of an Table formatting context
        const IS_TABLE_ROOT = 0b00000010;
        /// Whether the node is "in the document" (~= has a parent and isn't a template node)
        const IS_IN_DOCUMENT = 0b00000100;
        /// Whether the node is an inline box that block-level boxes in it split (CSS 2.1 §9.2.1.1). It is
        /// laid out as a block box without any edges, which holds these boxes and anonymous blocks.
        const IS_SPLIT_INLINE = 0b00100000;
        /// Registered in the document's `position: sticky` list (`sticky.rs`).
        const IS_STICKY = 0b00001000;
        const HAS_STICKY_INLINES = 0b00010000;
        /// A cached constraint may refer to this node even if it is not sticky.
        const STICKY_DEPENDENCY = 0b01000000;
        /// An HTML image with no usable source or a failed request (not pending).
        const IMAGE_UNAVAILABLE = 1 << 8;
        /// Between a `::first-letter` rule's block and the text it styles, both ends included:
        /// the letter's style is cascaded from this node's.
        const ON_FIRST_LETTER_PATH = 1 << 9;
        /// Negative margins may bring content of the block above its top. Set by layout, for
        /// blocks that take part in the block formatting context of an ancestor.
        const CONTENT_MAY_REACH_UP = 1 << 10;
        /// Layout changed the size of the box, or the geometry of a box that it holds. Set by
        /// rounding, as such a box can be undamaged, for `resolve_transforms`.
        const GEOMETRY_CHANGED = 1 << 11;
        /// The first or the last in-flow box in the split inline box around it. Only set on anonymous
        /// blocks and on split inline boxes, by the construction of the box around them.
        const STARTS_SPLIT_INLINE = 1 << 12;
        const ENDS_SPLIT_INLINE = 1 << 13;
        /// The box is hidden and has nothing visible in it, so painting and hit testing skip it. Set
        /// with the paint lists.
        const HIDES_SUBTREE = 1 << 14;
        /// For a table cell: all of its rows or columns have `visibility: collapse`, or some of them
        /// do. Set by the construction of the table.
        const COLLAPSED_CELL = 1 << 15;
        const CUT_CELL = 1 << 16;
        /// The element decides its `direction` from its content or its value (`auto_direction.rs`).
        const HAS_AUTO_DIRECTION = 1 << 17;
        /// What it decided.
        const AUTO_DIRECTION_IS_RTL = 1 << 18;
        /// It has to decide again before the next style traversal.
        const AUTO_DIRECTION_IS_STALE = 1 << 19;
        /// An anonymous block that starts with the marker of the list item around it, which is inside
        /// of that box. Set when the block is created.
        const HOLDS_MARKER = 1 << 20;
        /// The `overflow` of the element applies to the viewport instead of to its box. Set after each
        /// style pass, by `BaseDocument::update_viewport_overflow`.
        const OVERFLOW_ON_VIEWPORT = 1 << 21;
    }
}

impl NodeFlags {
    #[inline(always)]
    pub fn is_inline_root(&self) -> bool {
        self.contains(Self::IS_INLINE_ROOT)
    }

    #[inline(always)]
    pub fn is_table_root(&self) -> bool {
        self.contains(Self::IS_TABLE_ROOT)
    }

    #[inline(always)]
    pub fn is_in_document(&self) -> bool {
        self.contains(Self::IS_IN_DOCUMENT)
    }

    #[inline(always)]
    pub fn reset_construction_flags(&mut self) {
        self.remove(Self::IS_INLINE_ROOT);
        self.remove(Self::IS_TABLE_ROOT);
        self.remove(Self::IS_SPLIT_INLINE);
        self.remove(Self::ON_FIRST_LETTER_PATH);
    }
}

#[cfg(test)]
thread_local! {
    pub(crate) static INDEX_COMPARISONS: Cell<usize> = const { Cell::new(0) };
}

pub struct Node {
    // The actual tree we belong to. This is unsafe!!
    tree: *mut crate::NodeTree,

    /// Our Id
    pub id: NodeId,
    /// Our parent's ID
    pub parent: Option<NodeId>,
    /// Position in the DOM parent's children, never the layout child list.
    pub(crate) child_index_hint: AtomicUsize,
    // What are our children?
    pub children: ThinVec<NodeId>,
    /// Our parent in the layout hierachy: a separate list that includes anonymous collections of inline elements
    pub layout_parent: Cell<Option<NodeId>>,
    /// A separate child list that includes anonymous collections of inline elements
    pub layout_children: RefCell<Option<ThinVec<NodeId>>>,
    /// Out-of-flow (absolutely/fixed positioned) boxes for which this node is the
    /// containing block. Recorded by Taffy's out-of-flow positioning pass. The
    /// `Layout.location` of these boxes is relative to this node's border box.
    pub hoisted_children: RefCell<ThinVec<NodeId>>,
    /// For an out-of-flow box that was hoisted by Taffy's out-of-flow positioning
    /// pass, the node whose `hoisted_children` list contains it (its containing
    /// block). The box's `Layout.location` is relative to this node rather than
    /// to its `layout_parent`. `None` for in-flow boxes.
    pub oof_containing_block: Cell<Option<NodeId>>,
    /// Anonymous block boxes created for this node during layout construction.
    ///
    /// Anonymous blocks live only in the slab (they are not part of the DOM
    /// `children` list), so we track the ones we own here to be able to
    /// deallocate them when this node is reconstructed.
    pub anonymous_blocks: ThinVec<NodeId>,
    /// The same as layout_children, but sorted by z-index
    pub paint_children: RefCell<Option<ThinVec<NodeId>>>,
    pub stacking_context: Option<Box<StackingContext>>,
    /// Those of `paint_children` that boxes in between clip, in the same order
    pub clipped_paint_children: Option<Box<StackingContext>>,
    /// The hoisted entries this node's subtree pushed into the enclosing
    /// stacking context on its last (non-skipped) paint-tree build. Replayed
    /// when the subtree is skipped as clean. Empty for stacking-context roots.
    pub sc_contribution_cache: RefCell<ThinVec<HoistedPaintChild>>,

    // Flags
    pub flags: NodeFlags,
    /// Whether the node's box is out of flow (absolutely positioned and not `display: none`).
    /// Written by the style traversal from the node's new primary style, so that layout
    /// passes can test it without reading styles.
    pub out_of_flow: AtomicBool,

    /// Node type (Element, TextNode, etc) specific data.
    ///
    /// For element nodes this holds the [`ElementData`], which stores most of
    /// the per-node style/layout state. For the document node it holds the
    /// [`DocumentData`]. Access the moved fields through the forwarding methods
    /// on [`Node`] (e.g. [`Node::primary_styles`], [`Node::final_layout`]).
    pub data: NodeData,
}

unsafe impl Send for Node {}
unsafe impl Sync for Node {}

/// Selector matching on different Stylo workers can set bits on the same node.
#[derive(Default)]
pub struct AtomicSelectorFlags(AtomicUsize);

impl AtomicSelectorFlags {
    pub fn get(&self) -> ElementSelectorFlags {
        ElementSelectorFlags::from_bits_retain(self.0.load(Ordering::Relaxed))
    }

    pub fn insert(&self, flags: ElementSelectorFlags) {
        self.0.fetch_or(flags.bits(), Ordering::Relaxed);
    }
}

/// Generates forwarding accessors for fields that live on both [`ElementData`]
/// (element / anonymous block nodes) and [`DocumentData`] (the document node).
macro_rules! universal_accessors {
    ($($(#[$meta:meta])* $field:ident / $field_mut:ident : $ty:ty),* $(,)?) => {
        impl Node {
            $(
                $(#[$meta])*
                #[inline]
                pub fn $field(&self) -> &$ty {
                    match &self.data {
                        NodeData::Element(data) | NodeData::AnonymousBlock(data) => &data.$field,
                        NodeData::Document(data) => &data.$field,
                        _ => panic!(concat!("`", stringify!($field), "` is not available on this node kind")),
                    }
                }

                $(#[$meta])*
                #[inline]
                pub fn $field_mut(&mut self) -> &mut $ty {
                    match &mut self.data {
                        NodeData::Element(data) | NodeData::AnonymousBlock(data) => &mut data.$field,
                        NodeData::Document(data) => &mut data.$field,
                        _ => panic!(concat!("`", stringify!($field), "` is not available on this node kind")),
                    }
                }
            )*
        }
    };
}

universal_accessors! {
    stylo_element_data / stylo_element_data_mut: StyloData,
    transform / transform_mut: Option<Box<Affine>>,
    display_constructed_as / display_constructed_as_mut: StyloDisplay,
    // The document node is styled/snapshotted like an element, so it also
    // carries these:
    element_state / element_state_mut: ElementState,
    snapshot_handled / snapshot_handled_mut: AtomicBool,
    // `apply_selector_flags` deposits `for_parent()` flags on the parent node,
    // and the parent of the root <html> element is the document -- so the
    // document has to be able to hold selector flags too.
    selector_flags / selector_flags_mut: AtomicSelectorFlags,
}

impl Node {
    /// This node's layout output state, or a shared default if layout has
    /// never written to this node.
    ///
    /// Panics for node kinds which do not participate in layout (text and
    /// comment nodes).
    #[inline]
    pub fn layout_data(&self) -> &LayoutData {
        match &self.data {
            NodeData::Element(data) | NodeData::AnonymousBlock(data) => data.layout_data(),
            NodeData::Document(data) => data.layout_data(),
            _ => panic!("`layout_data` is not available on this node kind"),
        }
    }

    /// Mutable access to this node's layout output state, allocating it if it
    /// does not yet exist.
    ///
    /// Panics for node kinds which do not participate in layout (text and
    /// comment nodes).
    #[inline]
    pub fn layout_data_mut(&mut self) -> &mut LayoutData {
        match &mut self.data {
            NodeData::Element(data) | NodeData::AnonymousBlock(data) => data.layout_data_mut(),
            NodeData::Document(data) => data.layout_data_mut(),
            _ => panic!("`layout_data` is not available on this node kind"),
        }
    }

    /// This node's layout output state, if it has been allocated. Returns
    /// `None` for node kinds which do not participate in layout.
    #[inline]
    pub fn try_layout_data(&self) -> Option<&LayoutData> {
        match &self.data {
            NodeData::Element(data) | NodeData::AnonymousBlock(data) => data.layout_data.as_deref(),
            NodeData::Document(data) => data.layout_data.as_deref(),
            _ => None,
        }
    }

    /// Mutable access to this node's layout output state, if it has been
    /// allocated. Never allocates. Returns `None` for node kinds which do not
    /// participate in layout.
    #[inline]
    pub fn try_layout_data_mut(&mut self) -> Option<&mut LayoutData> {
        match &mut self.data {
            NodeData::Element(data) | NodeData::AnonymousBlock(data) => {
                data.layout_data.as_deref_mut()
            }
            NodeData::Document(data) => data.layout_data.as_deref_mut(),
            _ => None,
        }
    }

    pub(crate) fn set_image_unavailable(&mut self, unavailable: bool) {
        if self.flags.contains(NodeFlags::IMAGE_UNAVAILABLE) != unavailable {
            let had_text = self.alt_fallback().is_some();
            self.flags.set(NodeFlags::IMAGE_UNAVAILABLE, unavailable);
            // Switching between a box and a span also rebuilds the enclosing inline
            // layout. Without a text, such as for a tracking pixel, nothing switches.
            if had_text != self.alt_fallback().is_some() {
                self.insert_damage(ALL_DAMAGE);
            }
        }
    }

    /// Only a non-empty alternative replaces the image box with phrasing content.
    pub fn alt_fallback(&self) -> Option<&str> {
        if !self.flags.contains(NodeFlags::IMAGE_UNAVAILABLE) {
            return None;
        }
        self.attr(local_name!("alt")).filter(|alt| !alt.is_empty())
    }

    /// The anonymous alternative identifies generated text, but the image itself
    /// owns the hit target and paint styles (which can change without reflow).
    pub fn inline_text_owner(&self) -> &Node {
        if self.is_anonymous()
            && let Some(parent) = self.parent.and_then(|id| self.tree().get(id))
            && parent.before() == Some(self.id)
            && parent.alt_fallback().is_some()
        {
            return parent;
        }
        self
    }

    /// Clear any loaded image on this node and invalidate layout/paint.
    pub fn clear_image_data(&mut self) {
        let Some(el) = self.element_data_mut() else {
            return;
        };
        if matches!(el.special_data, SpecialElementData::Image(_)) {
            el.special_data = SpecialElementData::None;
            self.clear_layout_cache();
            self.insert_damage(ALL_DAMAGE);
        }
    }

    /// Clear this node's taffy layout cache without allocating `LayoutData`
    /// for nodes that have never been laid out.
    #[inline]
    pub fn clear_layout_cache(&mut self) {
        if let Some(layout_data) = self.try_layout_data_mut() {
            layout_data.cache.clear();
        }
    }

    /// Clear this node's taffy layout cache and any cached inline
    /// `content_widths`, forcing a full relayout of it on the next pass.
    pub fn invalidate_layout_cache(&mut self) {
        self.clear_layout_cache();
        if let Some(inline_layout) = self
            .data
            .downcast_element_mut()
            .and_then(|el| el.inline_layout_data.as_mut())
        {
            inline_layout.content_widths = None;
        }
    }

    #[inline]
    pub fn cache(&self) -> &Cache {
        &self.layout_data().cache
    }

    #[inline]
    pub fn cache_mut(&mut self) -> &mut Cache {
        &mut self.layout_data_mut().cache
    }

    #[inline]
    pub fn unrounded_layout(&self) -> &Layout {
        &self.layout_data().unrounded_layout
    }

    #[inline]
    pub fn unrounded_layout_mut(&mut self) -> &mut Layout {
        &mut self.layout_data_mut().unrounded_layout
    }

    #[inline]
    pub fn final_layout(&self) -> &Layout {
        &self.layout_data().final_layout
    }

    #[inline]
    pub fn final_layout_mut(&mut self) -> &mut Layout {
        &mut self.layout_data_mut().final_layout
    }

    #[inline]
    pub fn scroll_offset(&self) -> &crate::Point<f64> {
        &self.layout_data().scroll_offset
    }

    #[inline]
    /// The data of a `scroll` or `scrollend` event for this node
    pub fn scroll_event_data(&self) -> BlitzScrollEvent {
        let offset = *self.scroll_offset();
        let layout = *self.final_layout();
        BlitzScrollEvent {
            scroll_top: offset.y,
            scroll_left: offset.x,
            scroll_width: self.scroll_width() as i32,
            scroll_height: self.scroll_height() as i32,
            client_width: layout.size.width as i32,
            client_height: layout.size.height as i32,
        }
    }

    pub fn scroll_offset_mut(&mut self) -> &mut crate::Point<f64> {
        &mut self.layout_data_mut().scroll_offset
    }

    /// Shift of a `position: sticky` box relative to its laid-out position.
    #[inline]
    pub fn sticky_offset(&self) -> crate::Point<f32> {
        let data = self.layout_data();
        let Some(source) = data.sticky_source.and_then(|id| self.tree().get(id)) else {
            return data.sticky_offset;
        };
        let inherited = source.layout_data().flattened_sticky_offset;
        crate::Point {
            x: data.sticky_offset.x + inherited.x,
            y: data.sticky_offset.y + inherited.y,
        }
    }

    /// How far the box is drawn from its layout location, in physical directions: the shift of a
    /// `position: sticky` box, and that of a fieldset's legend, which does not scroll.
    pub(crate) fn visual_shift(&self) -> crate::Point<f32> {
        let sticky = self.sticky_offset();
        let fixed = self.fixed_legend_offset();
        crate::Point {
            x: sticky.x + fixed.x as f32,
            y: sticky.y + fixed.y as f32,
        }
    }

    /// Where the box is drawn relative to its layout parent: the layout
    /// location plus the paint-time `position: sticky` shift. Every geometry
    /// consumer (paint, hit testing, CSSOM, caret and selection) reads this,
    /// so none can drift out of step with what is on screen.
    pub fn visual_location(&self) -> crate::Point<f32> {
        let location = self.final_layout().location;
        let shift = self.visual_shift();
        crate::Point {
            x: location.x + shift.x,
            y: location.y + shift.y,
        }
    }

    /// [`Self::visual_location`] from the unrounded layout (sub-pixel CSSOM).
    pub fn unrounded_visual_location(&self) -> crate::Point<f32> {
        let location = self.unrounded_layout().location;
        let shift = self.visual_shift();
        crate::Point {
            x: location.x + shift.x,
            y: location.y + shift.y,
        }
    }

    #[inline]
    pub fn scrollable_overflow(&self) -> &KurboRect {
        &self.layout_data().scrollable_overflow
    }

    /// The bounds of what the box and its content paint, like [`Self::scrollable_overflow`]
    #[inline]
    pub fn paint_bounds(&self) -> &KurboRect {
        &self.layout_data().paint_bounds
    }

    #[inline]
    pub fn scrollable_overflow_mut(&mut self) -> &mut KurboRect {
        &mut self.layout_data_mut().scrollable_overflow
    }

    /// Style data from stylo, if this node kind carries it (element or document
    /// nodes). Returns `None` for text/comment nodes.
    #[inline]
    pub fn try_stylo_element_data(&self) -> Option<&StyloData> {
        match &self.data {
            NodeData::Element(data) | NodeData::AnonymousBlock(data) => {
                Some(&data.stylo_element_data)
            }
            NodeData::Document(data) => Some(&data.stylo_element_data),
            _ => None,
        }
    }

    #[inline]
    pub fn try_stylo_element_data_mut(&mut self) -> Option<&mut StyloData> {
        match &mut self.data {
            NodeData::Element(data) | NodeData::AnonymousBlock(data) => {
                Some(&mut data.stylo_element_data)
            }
            NodeData::Document(data) => Some(&mut data.stylo_element_data),
            _ => None,
        }
    }

    /// The `dirty_descendants` flag, if this node kind carries it (element or
    /// document nodes). Returns `None` for text/comment nodes.
    #[inline]
    fn dirty_descendants_flag(&self) -> Option<&AtomicBool> {
        match &self.data {
            NodeData::Element(data) | NodeData::AnonymousBlock(data) => {
                Some(&data.dirty_descendants)
            }
            NodeData::Document(data) => Some(&data.dirty_descendants),
            _ => None,
        }
    }

    /// The `damaged_descendants` flag, if this node kind carries it (element or
    /// document nodes). Returns `None` for text/comment nodes.
    #[inline]
    fn damaged_descendants_flag(&self) -> Option<&AtomicBool> {
        match &self.data {
            NodeData::Element(data) | NodeData::AnonymousBlock(data) => {
                Some(&data.damaged_descendants)
            }
            NodeData::Document(data) => Some(&data.damaged_descendants),
            _ => None,
        }
    }

    /// The document's shared style lock. Only available on element and
    /// document nodes.
    #[inline]
    pub fn guard(&self) -> &SharedRwLock {
        let guard = match &self.data {
            NodeData::Element(data) | NodeData::AnonymousBlock(data) => data.guard.as_ref(),
            NodeData::Document(data) => data.guard.as_ref(),
            _ => None,
        };
        guard.expect("`guard` is not available on this node kind")
    }

    #[inline]
    pub fn has_snapshot(&self) -> bool {
        match &self.data {
            NodeData::Element(data) | NodeData::AnonymousBlock(data) => data.has_snapshot,
            NodeData::Document(data) => data.has_snapshot,
            _ => false,
        }
    }

    #[inline]
    pub fn set_has_snapshot(&mut self, value: bool) {
        match &mut self.data {
            NodeData::Element(data) | NodeData::AnonymousBlock(data) => data.has_snapshot = value,
            NodeData::Document(data) => data.has_snapshot = value,
            _ => {}
        }
    }

    #[inline]
    pub fn before(&self) -> Option<NodeId> {
        self.element_data().and_then(|data| data.before)
    }

    #[inline]
    pub fn after(&self) -> Option<NodeId> {
        self.element_data().and_then(|data| data.after)
    }

    #[inline]
    pub(crate) fn list_item(&self) -> Option<&ListItemLayout> {
        self.element_data()?.list_item_data.as_deref()
    }

    /// The node holding the `::marker` style of this list item, if a rule is for it.
    #[inline]
    pub(crate) fn marker(&self) -> Option<NodeId> {
        self.element_data().and_then(|data| data.marker)
    }

    /// Whether the first line in this box has a list marker.
    pub(crate) fn has_marker(&self) -> bool {
        self.list_item().is_some() || self.flags.contains(NodeFlags::HOLDS_MARKER)
    }

    /// The node holding this element's `::first-letter` style, if it has one.
    #[inline]
    pub fn first_letter(&self) -> Option<NodeId> {
        self.element_data().and_then(|data| data.first_letter)
    }
}

impl Node {
    pub(crate) fn new(
        tree: *mut crate::NodeTree,
        id: NodeId,
        guard: SharedRwLock,
        mut data: NodeData,
    ) -> Self {
        // Store a handle to the document's shared style lock on the node data.
        // Both element and document nodes are styled by stylo and so need it.
        match &mut data {
            NodeData::Element(data) | NodeData::AnonymousBlock(data) => {
                data.guard = Some(guard);
            }
            NodeData::Document(data) => data.guard = Some(guard),
            _ => {}
        }

        Self {
            tree,

            id,
            parent: None,
            child_index_hint: AtomicUsize::new(0),
            children: ThinVec::new(),
            layout_parent: Cell::new(None),
            oof_containing_block: Cell::new(None),
            layout_children: RefCell::new(None),
            hoisted_children: RefCell::new(ThinVec::new()),
            anonymous_blocks: ThinVec::new(),
            paint_children: RefCell::new(None),
            stacking_context: None,
            clipped_paint_children: None,
            sc_contribution_cache: RefCell::new(ThinVec::new()),

            flags: NodeFlags::empty(),
            out_of_flow: AtomicBool::new(false),
            data,
        }
    }

    pub fn set_transform(&mut self, scale: f32) -> Option<Affine> {
        let transform = self.primary_styles().and_then(|s| {
            let box_styles = s.get_box();
            let reference_box = crate::stylo_to_kurbo::css_transform_reference_box(
                self.final_layout(),
                box_styles.transform_box,
            );
            // Resolve the transform in CSS pixels, then convert it to device-pixel space
            // (S * T * S^-1): translation components are scaled, linear components are not.
            crate::resolve_2d_transform(box_styles, reference_box).map(|t| {
                let scale = scale as f64;
                let [m11, m12, m21, m22, m41, m42] = t.as_coeffs();
                Affine::new([m11, m12, m21, m22, m41 * scale, m42 * scale])
            })
        });

        let slot = self.transform_mut();
        match (slot.as_deref_mut(), transform) {
            (Some(existing), Some(new)) => *existing = new,
            (None, Some(new)) => *slot = Some(Box::new(new)),
            (_, None) => *slot = None,
        }
        transform
    }

    pub fn pe_by_index(&self, index: usize) -> Option<NodeId> {
        match index {
            0 => self.after(),
            1 => self.before(),
            _ => panic!("Invalid pseudo element index"),
        }
    }

    pub fn set_pe_by_index(&mut self, index: usize, value: Option<NodeId>) {
        let Some(data) = self.element_data_mut() else {
            return;
        };
        match index {
            0 => data.after = value,
            1 => data.before = value,
            _ => panic!("Invalid pseudo element index"),
        }
    }

    /// The computed display, adjusted for button inputs, fieldsets and rendered legends, if the
    /// node has styles.
    pub fn display_style(&self) -> Option<StyloDisplay> {
        let display = self.primary_styles().as_ref()?.clone_display();
        Some(
            if self.element_data().is_some_and(|el| el.is_button_input()) {
                stylo_taffy::convert::button_input_display(display)
            } else if self.is_fieldset() {
                stylo_taffy::convert::fieldset_display(display)
            } else if self.is_rendered_legend() {
                display.equivalent_block_display(false)
            } else {
                display
            },
        )
    }

    pub fn is_or_contains_block(&self) -> bool {
        let display = self.display_style().unwrap_or(StyloDisplay::inline());

        // display: contents generates no box (so its own position and float don't apply):
        // its children participate in the parent's formatting context in its place
        if display.inside() == DisplayInside::Contents {
            return self.any_child_is_or_contains_block();
        }

        let style = self.primary_styles();
        let style = style.as_ref();

        // Ignore out-of-flow items
        let position = style
            .map(|s| s.clone_position())
            .unwrap_or(Position::Relative);
        let is_in_flow = matches!(
            position,
            Position::Static | Position::Relative | Position::Sticky
        );
        if !is_in_flow {
            return false;
        }
        // Floated boxes do not break up the inline flow: they participate in the
        // inline formatting context as out-of-flow inline boxes
        let is_floating = style
            .map(|s| s.clone_float().is_floating())
            .unwrap_or(false);
        if is_floating {
            return false;
        }
        match display.outside() {
            DisplayOutside::None => false,
            DisplayOutside::Block => true,
            _ => display.inside() == DisplayInside::Flow && self.any_child_is_or_contains_block(),
        }
    }

    fn any_child_is_or_contains_block(&self) -> bool {
        self.children
            .iter()
            .any(|&child_id| self.tree()[child_id].is_or_contains_block())
    }

    /// Whether box-tree construction found this to be an inline box that block-level content splits.
    /// Its background and borders are only around its inline content, in the anonymous blocks.
    pub fn is_split_inline(&self) -> bool {
        self.flags.contains(NodeFlags::IS_SPLIT_INLINE)
    }

    /// The used value of `overflow`: `visible` if that of the element applies to the viewport, and the
    /// computed value otherwise.
    pub fn used_overflow(&self) -> crate::Point<Overflow> {
        let style = (self.primary_styles())
            .filter(|_| !self.flags.contains(NodeFlags::OVERFLOW_ON_VIEWPORT));
        style.map_or(
            crate::Point {
                x: Overflow::Visible,
                y: Overflow::Visible,
            },
            |style| crate::Point {
                x: style.clone_overflow_x(),
                y: style.clone_overflow_y(),
            },
        )
    }

    /// The axes in which this box clips its content. That of the root element is clipped by the
    /// viewport.
    pub fn clipped_axes(&self) -> crate::Point<bool> {
        let Some(styles) = self.primary_styles() else {
            return crate::Point { x: false, y: false };
        };
        let contain_paint = styles
            .get_box()
            .slow_clone_contain()
            .contains(Contain::PAINT)
            && {
                let display = styles.clone_display();
                let is_internal_table_box_other_than_cell = display.outside()
                    == DisplayOutside::InternalTable
                    && display.inside() != DisplayInside::TableCell;
                !display.is_inline_flow() && !is_internal_table_box_other_than_cell
            };
        let clips_both_axes = contain_paint
            || self.is_cut_cell()
            || self.element_data().is_some_and(|element| {
                element.raster_image_data().is_some()
                    || element.sub_doc_data().is_some()
                    || element.text_input_data().is_some()
            });
        // Any axis whose overflow is not `visible` clips, which covers scroll containers
        // (hidden, scroll, auto) as well as `clip`. Scroll containers always clip both axes,
        // because those values force a `visible` partner axis to compute to `auto`. So only
        // `overflow: clip` can leave one axis clipped and the other visible.
        let overflow = self.used_overflow();
        let x = clips_both_axes || overflow.x != Overflow::Visible;
        let y = clips_both_axes || overflow.y != Overflow::Visible;
        // `overflow` does not apply to non-atomic inline boxes
        let applies = (x || y) && !self.is_split_inline() && !self.is_root_element();
        crate::Point {
            x: x && applies,
            y: y && applies,
        }
    }

    /// What this box clips its content to, but not the rendered legend of a fieldset: the padding
    /// box, without bounds in an axis that is not clipped. Relative to the border box.
    pub(crate) fn overflow_clip_rect(&self) -> Option<KurboRect> {
        let clipped = self.clipped_axes();
        if !clipped.x && !clipped.y {
            return None;
        }
        let size = self.final_layout().size;
        let inset = self.scrollport_inset();
        let mut rect = UNCLIPPED;
        if clipped.x {
            (rect.x0, rect.x1) = (inset.left as f64, (size.width - inset.right) as f64);
        }
        if clipped.y {
            (rect.y0, rect.y1) = (inset.top as f64, (size.height - inset.bottom) as f64);
        }
        Some(rect)
    }

    /// The rectangle of the CSS 2 `clip` property, which clips the box with all of its content, if
    /// it applies: it is only for absolutely positioned boxes. Relative to the border box, whose
    /// edges `auto` stands for.
    pub fn css_clip_rect(&self) -> Option<KurboRect> {
        use style::values::computed::LengthOrAuto;
        use style::values::generics::ClipRectOrAuto;

        let style = self.primary_styles()?;
        if !matches!(
            style.get_box().position,
            Position::Absolute | Position::Fixed
        ) {
            return None;
        }
        let ClipRectOrAuto::Rect(rect) = &style.get_effects().clip else {
            return None;
        };
        let size = self.final_layout().size;
        let resolve = |component: &LengthOrAuto, auto: f32| match component {
            LengthOrAuto::Auto => auto as f64,
            LengthOrAuto::LengthPercentage(length) => length.px() as f64,
        };
        let (x0, y0) = (resolve(&rect.left, 0.0), resolve(&rect.top, 0.0));
        let x1 = resolve(&rect.right, size.width);
        let y1 = resolve(&rect.bottom, size.height);
        Some(KurboRect::new(x0, y0, x1.max(x0), y1.max(y0)))
    }

    /// Whether this is an anonymous block, and not generated content.
    pub(crate) fn is_anonymous_block(&self) -> bool {
        self.is_anonymous()
            && self
                .parent_node()
                .is_some_and(|it| ![it.before(), it.after()].contains(&Some(self.id)))
    }

    /// The box around this one, without elements that have no box of their own.
    pub(crate) fn parent_box(&self) -> Option<&Node> {
        let mut node = self.parent_node()?;
        while node
            .display_style()
            .is_some_and(|display| display.inside() == DisplayInside::Contents)
        {
            node = node.parent_node()?;
        }
        Some(node)
    }

    /// The split inline boxes around an anonymous block (or this split inline box and the ones around
    /// it), innermost first, with whether they start and end in it.
    pub(crate) fn split_inlines(&self) -> SmallVec<[(NodeId, [bool; 2]); 2]> {
        let mut inlines = SmallVec::new();
        let mut current = Some(self);
        let mut ends = [true; 2];
        while let Some(node) = current
            && (node.is_split_inline() || inlines.is_empty())
        {
            if node.is_split_inline() {
                inlines.push((node.id, ends));
            } else if !node.is_anonymous_block() {
                break;
            }
            ends[0] &= node.flags.contains(NodeFlags::STARTS_SPLIT_INLINE);
            ends[1] &= node.flags.contains(NodeFlags::ENDS_SPLIT_INLINE);
            current = node.parent_box();
            if !node.is_split_inline() && !current.is_some_and(Node::is_split_inline) {
                break;
            }
        }
        inlines
    }

    /// The block container that the inline content of this box is in: the box itself, unless it is an
    /// inline box that is split.
    pub(crate) fn unsplit_container(&self) -> &Node {
        let mut node = self;
        while node.is_split_inline()
            && let Some(parent) = node.parent_box()
        {
            node = parent;
        }
        node
    }

    /// The box that an anonymous box of the kind `pseudo` in this one inherits from. The lines in an inline
    /// box that is split are those of the block around it, but a table there is in the inline box.
    pub(crate) fn anonymous_box_owner(&self, pseudo: &PseudoElement) -> &Node {
        match pseudo {
            PseudoElement::ServoAnonymousBox => self.unsplit_container(),
            _ => self,
        }
    }

    pub fn is_whitespace_node(&self) -> bool {
        match &self.data {
            NodeData::Text(data) => data.content.chars().all(|c| c.is_ascii_whitespace()),
            _ => false,
        }
    }

    /// Whether this is an empty or whitespace-only text node whose whitespace may be collapsed
    /// away under the `white-space-collapse` it inherits from its parent.
    pub fn is_collapsible_whitespace_node(&self) -> bool {
        let NodeData::Text(data) = &self.data else {
            return false;
        };
        if data.content.is_empty() {
            return true;
        }
        if !data.content.chars().all(|c| c.is_ascii_whitespace()) {
            return false;
        }
        let white_space_collapse = self
            .parent
            .and_then(|parent_id| self.with(parent_id).primary_styles())
            .map(|style| style.clone_white_space_collapse());
        match white_space_collapse {
            Some(
                WhiteSpaceCollapse::Preserve
                | WhiteSpaceCollapse::BreakSpaces
                | WhiteSpaceCollapse::PreserveSpaces,
            ) => false,
            Some(WhiteSpaceCollapse::PreserveBreaks) => !data.content.contains('\n'),
            Some(WhiteSpaceCollapse::Collapse) | None => true,
        }
    }

    pub fn is_focussable(&self) -> bool {
        self.data
            .downcast_element()
            .map(|el| el.is_focussable)
            .unwrap_or(false)
    }

    pub fn set_restyle_hint(&mut self, hint: RestyleHint) {
        if let Some(stylo_element_data) = self.try_stylo_element_data_mut() {
            if let Some(mut element_data) = stylo_element_data.get_mut() {
                element_data.hint.insert(hint);
            }
        }
        // Mark all ancestors as having dirty descendants so the style traversal
        // will visit this node's subtree
        self.mark_ancestors_dirty();
    }

    /// Returns whether this node has any descendants that need restyling.
    pub fn has_dirty_descendants(&self) -> bool {
        self.dirty_descendants_flag()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
    }

    /// Sets the dirty_descendants flag on this node.
    pub fn set_dirty_descendants(&self) {
        if let Some(flag) = self.dirty_descendants_flag() {
            flag.store(true, Ordering::Relaxed);
        }
    }

    /// Clears the dirty_descendants flag on this node.
    pub fn unset_dirty_descendants(&self) {
        if let Some(flag) = self.dirty_descendants_flag() {
            flag.store(false, Ordering::Relaxed);
        }
    }

    /// Marks all ancestors of this node as having dirty descendants.
    /// This propagates the dirty flag up the tree so that the style traversal
    /// knows to visit the subtree containing this node.
    pub fn mark_ancestors_dirty(&self) {
        let mut current_id = self.parent;
        while let Some(parent_id) = current_id {
            let parent = &self.tree()[parent_id];
            // If this ancestor already has dirty_descendants set, we can stop
            // because all further ancestors must also have it set
            if let Some(flag) = parent.dirty_descendants_flag() {
                if flag.swap(true, Ordering::Relaxed) {
                    break;
                }
            }
            current_id = parent.parent;
        }
    }

    /// Returns whether this node or any of its descendants may carry damage.
    pub fn has_damaged_descendants(&self) -> bool {
        self.damaged_descendants_flag()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
    }

    /// Clears the damaged_descendants flag on this node.
    pub fn unset_damaged_descendants(&self) {
        if let Some(flag) = self.damaged_descendants_flag() {
            flag.store(false, Ordering::Relaxed);
        }
    }

    /// Marks this node and all of its ancestors as (potentially) carrying
    /// damage, so that the damage propagation pass visits this node's subtree.
    ///
    /// The invariant is: if a node carries damage (or needs damage-phase
    /// processing such as pseudo-element style syncing), then it and all of
    /// its ancestors have `damaged_descendants` set.
    pub fn mark_damaged(&self) {
        if let Some(flag) = self.damaged_descendants_flag() {
            if flag.swap(true, Ordering::Relaxed) {
                return;
            }
        }
        let mut current_id = self.parent;
        while let Some(parent_id) = current_id {
            let parent = &self.tree()[parent_id];
            // If this ancestor already has damaged_descendants set, we can stop
            // because all further ancestors must also have it set
            if let Some(flag) = parent.damaged_descendants_flag() {
                if flag.swap(true, Ordering::Relaxed) {
                    break;
                }
            }
            current_id = parent.parent;
        }
    }

    // pub fn damage_mut(&mut self) -> Option<&mut RestyleDamage> {
    //     self.stylo_element_data
    //         .get_mut()
    //         .map(|mut data: ElementDataMut<'a>| &'a mut data.damage)
    // }

    pub fn damage(&self) -> Option<RestyleDamage> {
        self.try_stylo_element_data()
            .and_then(|stylo| stylo.get().map(|data| data.damage))
    }

    pub fn set_damage(&mut self, damage: RestyleDamage) {
        if let Some(stylo) = self.try_stylo_element_data_mut() {
            if let Some(mut data) = stylo.get_mut() {
                data.damage = damage;
            }
        }
    }

    pub fn insert_damage(&mut self, damage: RestyleDamage) {
        if let Some(stylo) = self.try_stylo_element_data_mut() {
            if let Some(mut data) = stylo.get_mut() {
                data.damage |= damage;
            }
        }
        if !damage.is_empty() {
            self.mark_damaged();
        }
    }

    pub fn remove_damage(&mut self, damage: RestyleDamage) {
        if let Some(stylo) = self.try_stylo_element_data_mut() {
            if let Some(mut data) = stylo.get_mut() {
                data.damage.remove(damage);
            }
        }
    }

    pub fn clear_damage_mut(&mut self) {
        if let Some(stylo) = self.try_stylo_element_data_mut() {
            if let Some(mut data) = stylo.get_mut() {
                data.damage = RestyleDamage::empty();
            }
        }
    }

    // State changes (hover/focus/active/disabled) do not set a restyle hint.
    // Invalidation is driven by element snapshots: the style traversal diffs the
    // snapshotted (pre-change) state against the current state and invalidates
    // only the elements matched by selectors that depend on the changed state
    // bits. Ancestors are marked dirty so the traversal reaches this node.
    pub fn hover(&mut self) {
        if let Some(data) = self.element_data_mut() {
            data.element_state.insert(ElementState::HOVER);
        }
        self.mark_ancestors_dirty();
    }

    pub fn unhover(&mut self) {
        if let Some(data) = self.element_data_mut() {
            data.element_state.remove(ElementState::HOVER);
        }
        self.mark_ancestors_dirty();
    }

    pub fn is_hovered(&self) -> bool {
        self.element_data()
            .is_some_and(|data| data.element_state.contains(ElementState::HOVER))
    }

    /// Mark this node as containing focus (`:focus-within`). Set on the
    /// focused element and all of its DOM ancestors.
    pub fn add_focus_within(&mut self) {
        if let Some(data) = self.element_data_mut() {
            data.element_state.insert(ElementState::FOCUS_WITHIN);
        }
        self.mark_ancestors_dirty();
    }

    /// Mark this node as no longer containing focus (`:focus-within`).
    pub fn remove_focus_within(&mut self) {
        if let Some(data) = self.element_data_mut() {
            data.element_state.remove(ElementState::FOCUS_WITHIN);
        }
        self.mark_ancestors_dirty();
    }

    /// Whether this node is the focused node or one of its DOM ancestors (`:focus-within`).
    pub fn contains_focus(&self) -> bool {
        self.element_data()
            .is_some_and(|data| data.element_state.contains(ElementState::FOCUS_WITHIN))
    }

    pub fn focus(&mut self, shell_provider: Arc<dyn ShellProvider>) {
        if let Some(data) = self.element_data_mut() {
            data.element_state
                .insert(ElementState::FOCUS | ElementState::FOCUSRING);
        }
        self.mark_ancestors_dirty();

        // If focussing a text input, enable IME and set IME area
        if self
            .element_data()
            .and_then(|elem| elem.text_input_data())
            .is_some()
        {
            shell_provider.set_ime_enabled(true);
            let mut pos = self.absolute_position(0.0, 0.0);
            pos.x += self.final_layout().content_box_x();
            pos.y += self.final_layout().content_box_y();
            let width = self.final_layout().content_box_width();
            let height = self.final_layout().content_box_height();
            shell_provider.set_ime_cursor_area(pos.x, pos.y, width, height);
        }
    }

    pub fn blur(&mut self, shell_provider: Arc<dyn ShellProvider>) {
        if let Some(data) = self.element_data_mut() {
            data.element_state
                .remove(ElementState::FOCUS | ElementState::FOCUSRING);
        }
        self.mark_ancestors_dirty();

        // If blurring a text input, disable IME
        if self
            .element_data()
            .and_then(|elem| elem.text_input_data())
            .is_some()
        {
            shell_provider.set_ime_enabled(false);
        }
    }

    pub fn is_focussed(&self) -> bool {
        self.element_data()
            .is_some_and(|data| data.element_state.contains(ElementState::FOCUS))
    }

    pub fn active(&mut self) {
        if let Some(data) = self.element_data_mut() {
            data.element_state.insert(ElementState::ACTIVE);
        }
        self.mark_ancestors_dirty();
    }

    pub fn unactive(&mut self) {
        if let Some(data) = self.element_data_mut() {
            data.element_state.remove(ElementState::ACTIVE);
        }
        self.mark_ancestors_dirty();
    }

    pub fn is_active(&self) -> bool {
        self.element_data()
            .is_some_and(|data| data.element_state.contains(ElementState::ACTIVE))
    }

    // Marks the node as disabled if it can be.
    // It does not disable any children which should be disabled as well (relevant for the `select` element).
    pub fn disable(&mut self) {
        if let Some(data) = self.element_data_mut() {
            if data.can_be_disabled() {
                data.element_state.insert(ElementState::DISABLED);
                data.element_state.remove(ElementState::ENABLED);
            }
        }
        self.mark_ancestors_dirty();
    }

    // Marks the node as enabled if it can be.
    // It does not enable any children which should be enabled as well (relevant for the `select` element).
    pub fn enable(&mut self) {
        if let Some(data) = self.element_data_mut() {
            if data.can_be_disabled() {
                data.element_state.insert(ElementState::ENABLED);
                data.element_state.remove(ElementState::DISABLED);
            }
        }
        self.mark_ancestors_dirty();
    }

    pub fn subdoc(&self) -> Option<&dyn Document> {
        self.element_data().and_then(|el| el.sub_doc_data())
    }

    pub fn subdoc_mut(&mut self) -> Option<&mut dyn Document> {
        self.element_data_mut().and_then(|el| el.sub_doc_data_mut())
    }

    pub fn text_input_v_centering_offset(&self) -> f64 {
        self.element_data()
            .and_then(|el| el.text_input_data())
            .map_or(0.0, |input| {
                f64::from(input.vertical_centering_offset(self.final_layout().content_box_height()))
            })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NodeKind {
    Document,
    Element,
    AnonymousBlock,
    Text,
    Comment,
}

/// The different kinds of nodes in the DOM.
#[derive(Debug, Clone)]
pub enum NodeData {
    /// The `Document` itself - the root node of a HTML document.
    Document(Box<DocumentData>),

    /// An element with attributes.
    Element(Box<ElementData>),

    /// An anonymous block box
    AnonymousBlock(Box<ElementData>),

    /// A text node.
    Text(TextNodeData),

    /// A comment.
    Comment {
        /// The textual content of the comment
        contents: String,
    },
    // /// A `DOCTYPE` with name, public id, and system id. See
    // /// [document type declaration on wikipedia][https://en.wikipedia.org/wiki/Document_type_declaration]
    // Doctype { name: String, public_id: String, system_id: String },

    // /// A Processing instruction.
    // ProcessingInstruction { target: String, contents: String },
}

impl NodeData {
    pub fn downcast_element(&self) -> Option<&ElementData> {
        match self {
            Self::Element(data) => Some(data),
            Self::AnonymousBlock(data) => Some(data),
            _ => None,
        }
    }

    pub fn downcast_element_mut(&mut self) -> Option<&mut ElementData> {
        match self {
            Self::Element(data) => Some(data),
            Self::AnonymousBlock(data) => Some(data),
            _ => None,
        }
    }

    pub fn is_element_with_tag_name(&self, name: &impl PartialEq<LocalName>) -> bool {
        let Some(elem) = self.downcast_element() else {
            return false;
        };
        *name == elem.name.local
    }

    pub fn attrs(&self) -> Option<&[Attribute]> {
        Some(&self.downcast_element()?.attrs)
    }

    pub fn attr(&self, name: impl PartialEq<LocalName>) -> Option<&str> {
        self.downcast_element()?.attr(name)
    }

    pub fn has_attr(&self, name: impl PartialEq<LocalName>) -> bool {
        self.downcast_element()
            .is_some_and(|elem| elem.has_attr(name))
    }

    pub fn kind(&self) -> NodeKind {
        match self {
            NodeData::Document(_) => NodeKind::Document,
            NodeData::Element(_) => NodeKind::Element,
            NodeData::AnonymousBlock(_) => NodeKind::AnonymousBlock,
            NodeData::Text(_) => NodeKind::Text,
            NodeData::Comment { .. } => NodeKind::Comment,
        }
    }
}

#[derive(Debug, Clone)]
pub struct TextNodeData {
    /// The textual content of the text node
    pub content: String,
}

impl TextNodeData {
    pub fn new(content: String) -> Self {
        Self { content }
    }
}

/*
-> Computed styles
-> Layout
-----> Needs to happen only when styles are computed
*/

// type DomRefCell<T> = RefCell<T>;

// pub struct DomData {
//     // ... we can probs just get away with using the html5ever types directly. basically just using the servo dom, but without the bindings
//     local_name: html5ever::LocalName,
//     tag_name: html5ever::QualName,
//     namespace: html5ever::Namespace,
//     prefix: DomRefCell<Option<html5ever::Prefix>>,
//     attrs: DomRefCell<Vec<Attr>>,
//     // attrs: DomRefCell<Vec<Dom<Attr>>>,
//     id_attribute: DomRefCell<Option<Atom>>,
//     is: DomRefCell<Option<LocalName>>,
//     // style_attribute: DomRefCell<Option<Arc<Locked<PropertyDeclarationBlock>>>>,
//     // attr_list: MutNullableDom<NamedNodeMap>,
//     // class_list: MutNullableDom<DOMTokenList>,
//     state: Cell<ElementState>,
// }

impl Node {
    pub fn tree(&self) -> &crate::NodeTree {
        unsafe { &*self.tree }
    }

    #[track_caller]
    pub fn with(&self, id: NodeId) -> &Node {
        self.tree().get(id).unwrap()
    }

    /// The node's DOM parent.
    pub fn parent_node(&self) -> Option<&Node> {
        self.parent.map(|id| self.with(id))
    }

    /// The node's first DOM child that is an element.
    pub fn first_element_child(&self) -> Option<&Node> {
        self.children
            .iter()
            .map(|id| self.with(*id))
            .find(|child| child.is_element())
    }

    /// The root of the tree containing the node: the document node, for a node in the document.
    pub fn owner_doc(&self) -> &Node {
        // Walk up the (layout-)parent chain to the root Document node.
        let mut node = self;
        while let Some(parent) = node.parent_node() {
            node = parent;
        }
        node
    }

    /// The node's identity in Stylo (the key of its snapshot).
    pub(crate) fn opaque(&self) -> OpaqueNode {
        OpaqueNode(self.id.as_u64() as usize)
    }

    pub fn print_tree(&self, level: usize) {
        println!(
            "{} {} {:?} {} {:?}",
            "  ".repeat(level),
            self.id,
            self.parent,
            self.node_debug_str().replace('\n', ""),
            self.children
        );
        // println!("{} {:?}", "  ".repeat(level), self.children);
        for child_id in self.children.iter() {
            let child = self.with(*child_id);
            child.print_tree(level + 1)
        }
    }

    // Get the index of the current node in the parents child list
    pub fn index_of_child(&self, child_id: NodeId) -> Option<usize> {
        self.children.iter().position(|id| *id == child_id)
    }

    // Get the index of the current node in the parents child list
    pub fn child_index(&self) -> Option<usize> {
        let children = &self.parent_node()?.children;
        let hint = self.child_index_hint.load(Ordering::Relaxed);
        #[cfg(test)]
        INDEX_COMPARISONS.set(INDEX_COMPARISONS.get() + 1);
        if children.get(hint) == Some(&self.id) {
            return Some(hint);
        }
        // A splice can shift every sibling. Repair them together so the next
        // sibling walk doesn't do a linear search at each step.
        let mut index = None;
        for (i, id) in children.iter().copied().enumerate() {
            #[cfg(test)]
            INDEX_COMPARISONS.set(INDEX_COMPARISONS.get() + 1);
            if id == self.id {
                index = Some(i);
            }
            if let Some(child) = self.tree().get(id) {
                child.child_index_hint.store(i, Ordering::Relaxed);
            }
        }
        index
    }

    // Get the nth node in the parents child list
    pub fn forward(&self, n: usize) -> Option<&Node> {
        let child_idx = self.child_index()?;
        self.tree()[self.parent?]
            .children
            .get(child_idx + n)
            .map(|id| self.with(*id))
    }

    pub fn backward(&self, n: usize) -> Option<&Node> {
        let child_idx = self.child_index()?;
        if child_idx < n {
            return None;
        }

        self.tree()[self.parent?]
            .children
            .get(child_idx - n)
            .map(|id| self.with(*id))
    }

    pub fn is_element(&self) -> bool {
        matches!(self.data, NodeData::Element { .. })
    }

    /// Whether this is the document's root element (`<html>`). Its containing block is the
    /// document node, so `containing_block().is_none()` does not tell it apart.
    pub fn is_root_element(&self) -> bool {
        self.is_element()
            && self
                .parent
                .is_some_and(|parent| matches!(self.with(parent).data, NodeData::Document(_)))
    }

    pub fn is_fixed_to_viewport(&self) -> bool {
        self.position() == Position::Fixed
            && self.containing_block().is_some_and(|id| {
                let cb = self.with(id);
                cb.is_root_element()
                    && !cb.primary_styles().is_some_and(|style| {
                        stylo_taffy::convert::establishes_fixed_containing_block_for_element(
                            &style, true,
                        )
                    })
            })
    }

    /// Whether the viewport positions this box rather than the page: a fixed box whose
    /// containing block is the root element, or a box inside one. Such a box does not move
    /// when the page scrolls.
    pub fn is_viewport_anchored(&self) -> bool {
        let Some(containing_block) = self.containing_block().map(|id| self.with(id)) else {
            return false;
        };
        self.is_fixed_to_viewport() || containing_block.is_viewport_anchored()
    }

    pub fn is_anonymous(&self) -> bool {
        matches!(self.data, NodeData::AnonymousBlock { .. })
    }

    pub fn is_text_node(&self) -> bool {
        matches!(self.data, NodeData::Text { .. })
    }

    pub fn element_data(&self) -> Option<&ElementData> {
        match self.data {
            NodeData::Element(ref data) => Some(data),
            NodeData::AnonymousBlock(ref data) => Some(data),
            _ => None,
        }
    }

    pub fn element_data_mut(&mut self) -> Option<&mut ElementData> {
        match self.data {
            NodeData::Element(ref mut data) => Some(data),
            NodeData::AnonymousBlock(ref mut data) => Some(data),
            _ => None,
        }
    }

    pub fn text_data(&self) -> Option<&TextNodeData> {
        match self.data {
            NodeData::Text(ref data) => Some(data),
            _ => None,
        }
    }

    pub fn text_data_mut(&mut self) -> Option<&mut TextNodeData> {
        match self.data {
            NodeData::Text(ref mut data) => Some(data),
            _ => None,
        }
    }

    pub fn node_debug_str(&self) -> String {
        let mut s = String::new();

        match &self.data {
            NodeData::Document(_) => write!(s, "DOCUMENT"),
            // NodeData::Doctype { name, .. } => write!(s, "DOCTYPE {name}"),
            NodeData::Text(data) => {
                let bytes = data.content.as_bytes();
                write!(
                    s,
                    "TEXT {}",
                    std::str::from_utf8(bytes.split_at(10.min(bytes.len())).0)
                        .unwrap_or("INVALID UTF8")
                )
            }
            NodeData::Comment { .. } => write!(s, "COMMENT"),
            NodeData::AnonymousBlock(_) => write!(s, "AnonymousBlock"),
            NodeData::Element(data) => {
                let name = &data.name;
                let class = self.attr(local_name!("class")).unwrap_or("");
                let id = self.attr(local_name!("id")).unwrap_or("");
                let display = self.display_constructed_as().to_css_string();
                write!(s, "<{}", name.local).unwrap();
                if !id.is_empty() {
                    write!(s, " #{id}").unwrap();
                }
                if !class.is_empty() {
                    if class.contains(' ') {
                        write!(s, " class=\"{class}\"").unwrap()
                    } else {
                        write!(s, " .{class}").unwrap()
                    }
                }
                write!(s, "> ({display})")
            } // NodeData::ProcessingInstruction { .. } => write!(s, "ProcessingInstruction"),
        }
        .unwrap();
        s
    }

    pub fn attrs(&self) -> Option<&[Attribute]> {
        Some(&self.element_data()?.attrs)
    }

    pub fn attr(&self, name: LocalName) -> Option<&str> {
        let attr = self.attrs()?.iter().find(|id| id.name.local == name)?;
        Some(&attr.value)
    }

    pub fn primary_styles(&self) -> Option<impl Deref<Target = ServoArc<ComputedValues>>> {
        self.try_stylo_element_data()
            .and_then(|stylo| stylo.primary_styles())
    }

    /// A lazy Taffy style backed by this node's primary stylo style.
    ///
    /// Panics if the node has no computed styles: layout always runs after
    /// styling, and the only unstyled nodes (text, comments, descendants of
    /// `display: none`) are never queried by Taffy.
    pub fn layout_style(&self) -> stylo_taffy::TaffyStyloStyle<ComputedStyleRef<'_>> {
        let styles = self
            .try_stylo_element_data()
            .and_then(|stylo| stylo.computed_styles())
            .expect("layout_style() called on a node without computed styles");

        let mut flags = stylo_taffy::StyleFlags::empty();
        if let Some(el) = self.data.downcast_element() {
            if self.is_replaced_element() {
                flags |= stylo_taffy::StyleFlags::IS_REPLACED;
            }
            if el.name.local == local_name!("button") {
                flags |= stylo_taffy::StyleFlags::IS_BUTTON;
            }
            if el.is_button_input() {
                flags |= stylo_taffy::StyleFlags::IS_BUTTON_INPUT;
            }
            if el.checkbox_input_checked().is_some() {
                flags |= stylo_taffy::StyleFlags::IS_CHECKBOX_OR_RADIO;
            }
            if self.is_fieldset() {
                flags |= stylo_taffy::StyleFlags::IS_FIELDSET;
            } else if self.is_rendered_legend() {
                flags |= stylo_taffy::StyleFlags::IS_RENDERED_LEGEND;
            }
            if self.is_split_inline() {
                flags |= stylo_taffy::StyleFlags::IS_SPLIT_INLINE;
            }
            if self.flags.contains(NodeFlags::OVERFLOW_ON_VIEWPORT) {
                flags |= stylo_taffy::StyleFlags::OVERFLOW_ON_VIEWPORT;
            }
            if let Some(inline_layout) = el.inline_layout_data.as_deref() {
                flags |= inline_layout.span_cb_flags;
            }
        }

        #[cfg(feature = "writing-mode")]
        {
            // Own-layout_wm by default: the node's own algorithm reads its style in its own axes
            let layout_wm = styles.writing_mode;
            stylo_taffy::TaffyStyloStyle::new_in(styles, flags, layout_wm)
        }
        #[cfg(not(feature = "writing-mode"))]
        {
            stylo_taffy::TaffyStyloStyle::new(styles, flags)
        }
    }

    /// The style of a non-atomic inline box in the lines, also of one that is split.
    pub fn inline_box_style(&self) -> stylo_taffy::TaffyStyloStyle<ComputedStyleRef<'_>> {
        let mut style = self.layout_style();
        style.flags.remove(stylo_taffy::StyleFlags::IS_SPLIT_INLINE);
        style
    }

    /// The node's style for Taffy, expressed in the axes of the writing mode `layout_wm` (the writing
    /// mode of the box laying this node out). Used for the child-style getters.
    #[cfg(feature = "writing-mode")]
    pub fn layout_style_in(
        &self,
        layout_wm: stylo_taffy::WritingMode,
    ) -> stylo_taffy::TaffyStyloStyle<ComputedStyleRef<'_>> {
        let mut style = self.layout_style();
        style.layout_wm = layout_wm;
        style
    }

    /// Whether any containment is active on the box, which blocks the propagation of properties from
    /// `<body>` (css-contain-2 §2).
    pub(crate) fn has_containment(&self) -> bool {
        use style::values::computed::Contain;

        self.primary_styles().is_some_and(|style| {
            let contain = style.clone_contain();
            let is_size_container = style.get_box().container_type.is_size_container_type();
            if contain.is_empty() && !is_size_container {
                return false;
            }
            // Only style containment applies to every element.
            let display = style.clone_display();
            let applicable = match (display.outside(), display.inside()) {
                _ if display.is_inline_flow() => Contain::STYLE,
                (_, DisplayInside::Table | DisplayInside::TableCell) => {
                    Contain::STYLE | Contain::LAYOUT | Contain::PAINT
                }
                (DisplayOutside::InternalTable, _) => Contain::STYLE,
                _ => Contain::all(),
            };
            is_size_container || contain.intersects(applicable)
        })
    }

    /// Whether the node is a flex container with a column `flex-direction`, i.e. aligns its
    /// children's `align-self` in its inline axis.
    #[cfg(feature = "writing-mode")]
    pub(crate) fn is_column_flex_container(&self) -> bool {
        self.primary_styles().is_some_and(|s| {
            s.clone_display().inside() == DisplayInside::Flex
                && !self.element_data().is_some_and(|el| el.is_button_input())
                && matches!(
                    s.get_position().flex_direction,
                    FlexDirection::Column | FlexDirection::ColumnReverse
                )
        })
    }

    /// The node's computed `writing-mode` (horizontal-tb for nodes without styles)
    #[cfg(feature = "writing-mode")]
    pub fn writing_mode(&self) -> stylo_taffy::WritingMode {
        self.primary_styles()
            .map(|s| s.writing_mode)
            .unwrap_or(stylo_taffy::WritingMode::empty())
    }

    /// Whether the node is a grid container whose `subgrid` tracks (if it has any) take effect. Containment
    /// is checked by Taffy.
    pub(crate) fn can_be_subgrid(&self) -> bool {
        use style::values::specified::box_::ContainerType;

        self.taffy_display() == taffy::Display::Grid
            // Its grid container is the box of the content below the legend
            && self.rendered_legend().is_none()
            && !self
                .flags
                .intersects(NodeFlags::IS_INLINE_ROOT | NodeFlags::IS_TABLE_ROOT)
            && self.data.downcast_element().is_some_and(|el| {
                let tag = &el.name.local;
                !crate::layout::replaced::is_replaced_element(tag)
                    && !matches!(&**tag, "input" | "textarea")
            })
            && self.primary_styles().is_some_and(|style| {
                !style
                    .get_box()
                    .container_type
                    .intersects(ContainerType::SIZE | ContainerType::INLINE_SIZE)
            })
    }

    /// The node's `display` as a [`taffy::Display`]. Returns [`taffy::Display::Block`]
    /// for nodes without computed styles (e.g. text nodes).
    pub fn taffy_display(&self) -> taffy::Display {
        self.display_style()
            .map(|display| {
                if self.element_data().is_some_and(|el| el.is_button_input())
                    && !matches!(
                        display.inside(),
                        DisplayInside::None | DisplayInside::Contents
                    )
                {
                    taffy::Display::FlowRoot
                } else {
                    stylo_taffy::convert::display(display)
                }
            })
            .unwrap_or(taffy::Display::Block)
    }

    /// The node's computed `position` (`static` for nodes without styles).
    pub fn position(&self) -> Position {
        self.primary_styles()
            .map(|s| s.get_box().position)
            .unwrap_or(Position::Static)
    }

    /// Whether the node is an out-of-flow box that Taffy positions from its containing
    /// block's hoisted child list rather than from its parent (`display: none` boxes
    /// generate no box and are never hoisted).
    pub fn is_out_of_flow(&self) -> bool {
        self.primary_styles()
            .is_some_and(|s| style_is_out_of_flow(&s))
    }

    /// Whether `visibility` hides the box itself. What is in it can still be visible, unless
    /// [`NodeFlags::HIDES_SUBTREE`] is set.
    pub fn is_hidden(&self) -> bool {
        self.primary_styles()
            .is_some_and(|style| style.clone_visibility() != Visibility::Visible)
    }

    /// Whether this child of a flex container is a collapsed flex item. Nothing of it is rendered,
    /// not even its descendants with `visibility: visible`.
    pub(crate) fn is_collapsed_flex_item(&self) -> bool {
        self.primary_styles().is_some_and(|style| {
            style.clone_visibility() == Visibility::Collapse && !style_is_out_of_flow(&style)
        })
    }

    /// Record in [`Node::out_of_flow`] whether `style` (the node's new primary style)
    /// makes its box out of flow.
    pub(crate) fn record_out_of_flow(&self, style: &ComputedValues) {
        self.out_of_flow
            .store(style_is_out_of_flow(style), Ordering::Relaxed);
    }

    pub fn text_content(&self) -> String {
        let mut out = String::new();
        self.write_text_content(&mut out);
        out
    }

    fn write_text_content(&self, out: &mut String) {
        match &self.data {
            NodeData::Text(data) => {
                out.push_str(&data.content);
            }
            NodeData::Element(..) | NodeData::AnonymousBlock(..) => {
                for child_id in self.children.iter() {
                    self.with(*child_id).write_text_content(out);
                }
            }
            _ => {}
        }
    }

    pub fn flush_style_attribute(&mut self, url_extra_data: &UrlExtraData) {
        let quirks_mode = BlitzNode(self).quirks_mode();
        if let NodeData::Element(ref mut elem_data) = self.data {
            if let Some(guard) = elem_data.guard.clone() {
                elem_data.flush_style_attribute(&guard, url_extra_data, quirks_mode);
            }
        }
    }

    /// The `order` sort key of this node within a flex/grid container's
    /// `layout_children`. The list is stable-sorted by this key when the
    /// container's children are constructed (`collect_layout_children`) and
    /// re-collected when a child's `order` changes (`REORDER_CHILDREN` damage).
    ///
    /// ::before/::after pseudos are flex/grid items and honor `order`. They
    /// sit first/last in the constructed list, and the sort is stable, so
    /// ties keep ::before first and ::after last. Out-of-flow children are
    /// not flex/grid items, so they key as 0 and keep source order.
    pub fn order(&self) -> i32 {
        self.primary_styles()
            .filter(|s| !matches!(s.get_box().position, Position::Absolute | Position::Fixed))
            .map(|s| s.clone_order())
            .unwrap_or(0)
    }

    pub fn z_index(&self) -> i32 {
        self.primary_styles()
            .map(|s| s.clone_z_index().integer_or(0))
            .unwrap_or(0)
    }

    /// The `z-index` at which a positioned box is a stacking context because of its position
    pub(crate) fn stacking_z_index(&self) -> Option<i32> {
        let style = self.primary_styles()?;
        let z_index = style.clone_z_index();
        match style.clone_position() {
            Position::Static => None,
            Position::Sticky | Position::Fixed => Some(z_index.integer_or(0)),
            _ => (!z_index.is_auto()).then(|| z_index.integer_or(0)),
        }
    }

    // https://developer.mozilla.org/en-US/docs/Web/CSS/CSS_positioned_layout/Stacking_context#features_creating_stacking_contexts
    pub fn is_stacking_context_root(&self, is_flex_or_grid_item: bool) -> bool {
        let Some(style) = self.primary_styles() else {
            return false;
        };

        let position = style.clone_position();
        let has_z_index = !style.clone_z_index().is_auto();

        if style.clone_opacity() != 1.0 {
            return true;
        }

        let position_based = match position {
            Position::Fixed | Position::Sticky => true,
            Position::Relative | Position::Absolute => has_z_index,
            Position::Static => has_z_index && is_flex_or_grid_item,
        };
        if position_based {
            return true;
        }

        let box_style = style.get_box();
        if !box_style.transform.0.is_empty()
            || !matches!(box_style.rotate, Rotate::None)
            || !matches!(box_style.scale, Scale::None)
            || !matches!(box_style.translate, Translate::None)
        {
            return true;
        }

        if self.applies_atomic_paint_effect() {
            return true;
        }

        if style.get_box().isolation == Isolation::Isolate {
            return true;
        }

        if style.get_effects().mix_blend_mode != style::computed_values::mix_blend_mode::T::Normal {
            return true;
        }
        // TODO: contain

        false
    }

    /// Whether this node's styles apply an atomic paint effect (opacity, filter,
    /// clip-path, mask) to its subtree.
    pub(crate) fn applies_atomic_paint_effect(&self) -> bool {
        use style::values::computed::basic_shape::ClipPath;
        use style::values::generics::image::GenericImage;

        let Some(style) = self.primary_styles() else {
            return false;
        };

        if style.clone_opacity() != 1.0 {
            return true;
        }

        let effects = style.get_effects();
        if !effects.filter.0.is_empty() {
            return true;
        }

        if !matches!(style.get_clip_path(), ClipPath::None) {
            return true;
        }

        style
            .get_svg()
            .mask_image
            .0
            .iter()
            .any(|image| !matches!(image, GenericImage::None))
    }

    /// Takes an (x, y) position (relative to the *parent's* top-left corner) and returns:
    ///    - None if the position is outside of this node's bounds
    ///    - Some(HitResult) if the position is within the node but doesn't match any children
    ///    - The result of recursively calling child.hit() on the the child element that is
    ///      positioned at that position if there is one.
    ///
    /// Hit testing may run between a DOM mutation and the next `resolve`, so the
    /// paint lists and inline layouts it walks can still name nodes the mutation
    /// dropped; those are skipped.
    ///
    /// TODO: z-index
    /// (If multiple children are positioned at the position then a random one will be recursed into)
    pub fn hit(&self, x: f32, y: f32, scale: f64) -> Option<HitResult> {
        self.hit_inner(x, y, scale, &mut None)
    }

    /// [`hit`](Self::hit), also resolving the innermost overlay scrollbar
    /// thumb under the point into `scrollbar` during the same descent (so
    /// thumb hit-testing shares the exact coordinate handling — transforms
    /// included — of every other hit test).
    pub(crate) fn hit_inner(
        &self,
        x: f32,
        y: f32,
        scale: f64,
        scrollbar: &mut Option<crate::node::ScrollbarRef>,
    ) -> Option<HitResult> {
        use style::computed_values::pointer_events::T as PointerEvents;

        if self.flags.contains(NodeFlags::HIDES_SUBTREE) {
            return None;
        }
        let is_hidden = self.is_hidden();

        // pointer-events:none and visibility:hidden make this element transparent to hits, but its
        // descendants are still tested (one may restore pointer-events:auto).
        let pointer_events_none = is_hidden
            || self
                .primary_styles()
                .is_some_and(|style| style.clone_pointer_events() == PointerEvents::None);

        let visual = self.visual_location();
        let mut x = x - visual.x;
        let mut y = y - visual.y;

        if let Some(t) = self.transform().as_deref() {
            let p = t.inverse() * kurbo::Point::new(x as f64 * scale, y as f64 * scale);
            // A non-invertible transform hides the entire subtree from hit testing.
            if !p.is_finite() {
                return None;
            }
            x = (p.x / scale) as f32;
            y = (p.y / scale) as f32;
        }
        // `clip` is for the whole box.
        if (self.css_clip_rect()).is_some_and(|it| !clip_contains(it, x, y)) {
            return None;
        }
        let (unscrolled_x, unscrolled_y) = (x, y);
        // The scroll translation is inside the box's transform.
        x += self.scroll_offset().x as f32;
        y += self.scroll_offset().y as f32;

        let size = self.final_layout().size;
        let matches_self = !(x < self.scroll_offset().x as f32
            || x > size.width + self.scroll_offset().x as f32
            || y < self.scroll_offset().y as f32
            || y > size.height + self.scroll_offset().y as f32);

        let layout = self.final_layout();
        let overflow_rect = layout.scrollable_overflow_rect;
        // Not `layout_style()`: hit testing also reaches elements that have no computed styles
        // yet (a pointer event before the first resolve). Those count as left-to-right.
        let is_rtl = self.primary_styles().is_some_and(|style| {
            style.clone_direction() == style::computed_values::direction::T::Rtl
        });
        let (gutter_left, gutter_top) = (is_rtl, false);
        #[cfg(feature = "writing-mode")]
        let (gutter_left, gutter_top) = {
            let wm = self.layout_data().writing_mode;
            if wm.swaps_axes() {
                (wm.block_left_is_end(), wm.direction().is_rtl())
            } else {
                (gutter_left, gutter_top)
            }
        };
        let client_x = layout.border.left
            + if gutter_left {
                layout.scrollbar_size.width
            } else {
                0.0
            };
        let client_y = layout.border.top
            + if gutter_top {
                layout.scrollbar_size.height
            } else {
                0.0
            };
        let matches_content = !(x < overflow_rect.left() + client_x
            || x > overflow_rect.right() + client_x
            || y < overflow_rect.top() + client_y
            || y > overflow_rect.bottom() + client_y);

        let matches_hoisted_content = match &self.stacking_context {
            Some(sc) => {
                // Both the point (after the scroll adjustment above) and the
                // bbox are in this node's unscrolled content coordinates.
                let bbox = sc.hoisted_content_bbox(self.tree(), self.id, scale);
                x >= bbox.left && x <= bbox.right && y >= bbox.top && y <= bbox.bottom
            }
            None => false,
        };

        // `scrollable_overflow` is stored in device (scaled) pixels, whereas the
        // coordinates here are in CSS pixels, so unscale it before comparing.
        let overflow = *self.scrollable_overflow();

        let matches_overflow = x >= (overflow.x0 / scale) as f32
            && x <= (overflow.x1 / scale) as f32
            && y >= (overflow.y0 / scale) as f32
            && y <= (overflow.y1 / scale) as f32;

        let is_outside =
            !matches_self && !matches_content && !matches_hoisted_content && !matches_overflow;
        // The fixed boxes of the root element can be outside of it when the page is scrolled.
        if is_outside && !self.is_root_element() {
            return None;
        }

        // Descendants overwrite, so the innermost scroll container's thumb
        // wins. Thumb coords are border-box relative (unscrolled).
        if matches_self
            && !is_hidden
            && let Some(sb) = self.scrollbar_at_local(
                (x - self.scroll_offset().x as f32) as f64,
                (y - self.scroll_offset().y as f32) as f64,
            )
        {
            *scrollbar = Some(sb);
        }

        // Text clusters and callers of the returned coordinates work in the
        // inline root's content box, but embedded boxes store border-box
        // relative locations like every other child; apply the offset only
        // where content-box coordinates are wanted, or atomic inlines in a
        // padded inline root are hit one padding down and right of where
        // they are painted.
        let content_box_offset = if self.flags.is_inline_root() {
            taffy::Point {
                x: self.final_layout().padding.left + self.final_layout().border.left,
                y: self.final_layout().padding.top + self.final_layout().border.top,
            }
        } else {
            taffy::Point { x: 0.0, y: 0.0 }
        };

        // The content is clipped as in painting, but not to rounded corners.
        let clips_point = self
            .overflow_clip_rect()
            .is_some_and(|rect| !clip_contains(rect, unscrolled_x, unscrolled_y));
        let is_clipped = |id: NodeId| clips_point && !self.rendered_legend_contains(id);
        // `x` and `y` are in the coordinates that hoisted children are placed in.
        let is_hoisted_clipped = |child: &HoistedPaintChild, hoisted: &StackingContext| {
            is_clipped(child.node_id)
                || hoisted
                    .clip(child, self.tree(), self.id)
                    .is_some_and(|rect| !clip_contains(rect, x, y))
        };

        // Positive z_index hoisted children
        if matches_hoisted_content {
            if let Some(hoisted) = &self.stacking_context {
                for hoisted_child in hoisted.pos_z_hoisted_children().rev() {
                    if is_hoisted_clipped(hoisted_child, hoisted) {
                        continue;
                    }
                    let Some(child) = self.tree().get(hoisted_child.node_id) else {
                        continue;
                    };
                    let pos = hoisted_child.position(self.tree(), self.id);
                    let x = x - pos.x;
                    let y = y - pos.y;
                    if let Some(hit) = child.hit_inner(x, y, scale, scrollbar) {
                        return Some(hit);
                    }
                }
            }
        }

        // Call `.hit()` on each child in turn. If any return `Some` then return that value. Else return `Some(self.id).
        let clipped_children = self.clipped_paint_children.as_deref();
        let mut clipped = (clipped_children.iter().copied())
            .flat_map(|it| it.children.iter().rev().map(move |child| (child, it)))
            .peekable();
        for child_id in self.paint_children.borrow().iter().flatten().rev() {
            let clipped = clipped.next_if(|(child, _)| child.node_id == *child_id);
            if is_clipped(*child_id)
                || clipped.is_some_and(|(child, all)| is_hoisted_clipped(child, all))
            {
                continue;
            }
            let Some(child) = self.tree().get(*child_id) else {
                continue;
            };
            let mut child_x = x;
            let mut child_y = y;
            // Fixed-position children of the root element are positioned
            // against the viewport and do not scroll with it. (A fixed box
            // whose containing block is a transformed ancestor scrolls with
            // that ancestor like any other out-of-flow box.)
            if child.is_fixed_to_viewport() {
                child_x -= self.scroll_offset().x as f32;
                child_y -= self.scroll_offset().y as f32;
                let viewport_scroll = self.tree().viewport_scroll();
                child_x -= viewport_scroll.x as f32;
                child_y -= viewport_scroll.y as f32;
            } else if let Some(offset) = child.lifted_paint_offset(self.id) {
                child_x -= offset.x;
                child_y -= offset.y;
            }
            if let Some(hit) = child.hit_inner(child_x, child_y, scale, scrollbar) {
                return Some(hit);
            }
        }

        // Negative z_index hoisted children
        if matches_hoisted_content {
            if let Some(hoisted) = &self.stacking_context {
                for hoisted_child in hoisted.neg_z_hoisted_children().rev() {
                    if is_hoisted_clipped(hoisted_child, hoisted) {
                        continue;
                    }
                    let Some(child) = self.tree().get(hoisted_child.node_id) else {
                        continue;
                    };
                    let pos = hoisted_child.position(self.tree(), self.id);
                    let x = x - pos.x;
                    let y = y - pos.y;
                    if let Some(hit) = child.hit_inner(x, y, scale, scrollbar) {
                        return Some(hit);
                    }
                }
            }
        }

        // Inline children
        if self.flags.is_inline_root() && !is_outside {
            let x = x - content_box_offset.x;
            let y = y - content_box_offset.y;
            let element_data = &self.element_data().unwrap();
            if let Some(ild) = element_data.inline_layout_data.as_ref() {
                let y = y - ild.block_offset;

                if !clips_point
                    && let Some((cluster, _side)) = self.text_cluster_at_point(x, y, true)
                    && !ild.is_edge_char(cluster.text_range().start)
                    && !ild.is_bidi_control(cluster.text_range().start)
                {
                    let node_id = cluster.style().brush.id;
                    if let Some(text_node) = self.tree().get(node_id).map(Node::inline_text_owner)
                        && !text_node.primary_styles().is_some_and(|style| {
                            style.clone_pointer_events() == PointerEvents::None
                                || style.clone_visibility() != Visibility::Visible
                        })
                    {
                        return Some(HitResult {
                            node_id: text_node.id,
                            x,
                            y,
                            is_text: true,
                            inline_root: Some(self.id),
                        });
                    }
                }

                // The borders and padding of inline boxes, which can reach out of the line
                if !clips_point {
                    let width = size.width - (layout.padding + layout.border).horizontal_axis_sum();
                    let text_scale = ild.layout.scale();
                    for fragment in padded_fragments(self, ild, width).iter().rev() {
                        let node = self.with(fragment.node_id);
                        let offset = node.sticky_offset();
                        let (x, y) = ((x - offset.x) * text_scale, (y - offset.y) * text_scale);
                        let rect = fragment.rect;
                        let is_hit = (rect.left..=rect.right).contains(&x)
                            && (rect.top..=rect.bottom).contains(&y);
                        let takes_events = node.primary_styles().is_none_or(|style| {
                            style.clone_pointer_events() != PointerEvents::None
                                && style.clone_visibility() == Visibility::Visible
                        });
                        if is_hit && takes_events {
                            return Some(HitResult {
                                node_id: node.id,
                                x: x / text_scale + offset.x,
                                y: y / text_scale + offset.y,
                                is_text: false,
                                inline_root: Some(self.id),
                            });
                        }
                    }
                }
            }
        }

        // Self (this node). An inline box that is split is only beside the blocks in it.
        let is_beside_block = || {
            let boxes = self.split_inline_boxes(|_| Vec::new(), false);
            (boxes.iter()).any(|(rect, is_block)| *is_block && rect.top <= y && y <= rect.bottom)
        };
        if matches_self && !pointer_events_none && (!self.is_split_inline() || is_beside_block()) {
            return Some(HitResult {
                node_id: self.id,
                x: x - content_box_offset.x,
                y: y - content_box_offset.y,
                is_text: false,
                inline_root: self.flags.is_inline_root().then_some(self.id),
            });
        }

        None
    }

    /// Find the inline root ancestor of this node (or self if this is an inline root).
    /// Returns None if no inline root ancestor exists.
    pub fn inline_root_ancestor(&self) -> Option<&Node> {
        let mut node = self;
        loop {
            if node.flags.is_inline_root() {
                return Some(node);
            }
            let id = node.layout_parent.get()?;
            node = self.tree().get(id)?;
        }
    }

    fn text_cluster_at_point(
        &self,
        x: f32,
        y: f32,
        exact: bool,
    ) -> Option<(Cluster<'_, super::TextBrush>, ClusterSide)> {
        let text = self.element_data()?.inline_layout_data.as_ref()?;
        let layout = &text.layout;
        let scale = layout.scale();
        let (x, y) = (x * scale, y * scale);
        if self.flags.contains(NodeFlags::HAS_STICKY_INLINES) {
            let mut hit = None;
            for line in layout.lines() {
                for item in line.items() {
                    let PositionedLayoutItem::GlyphRun(run) = item else {
                        continue;
                    };
                    let id = run.style().brush.id;
                    if id == self.id {
                        continue;
                    }
                    let offset = self
                        .tree()
                        .get(id)
                        .map_or(crate::Point { x: 0.0, y: 0.0 }, Node::sticky_offset);
                    if offset.x == 0.0 && offset.y == 0.0 {
                        continue;
                    }
                    let (px, py) = (x - offset.x * scale, y - offset.y * scale);
                    if px >= run.offset()
                        && px <= run.offset() + run.advance()
                        && py >= line.metrics().block_min_coord
                        && py <= line.metrics().block_max_coord
                    {
                        hit = Cluster::from_point_exact(layout, px, py);
                    }
                }
            }
            if hit.is_some() {
                return hit;
            }
        }
        let hit = if exact {
            Cluster::from_point_exact(layout, x, y)
        } else {
            Cluster::from_point(layout, x, y)
        }?;
        let hit = text.beside_bidi_controls(hit);
        let id = hit.0.style().brush.id;
        let offset = self
            .tree()
            .get(id)
            .map_or(crate::Point { x: 0.0, y: 0.0 }, Node::sticky_offset);
        if exact && id != self.id && (offset.x != 0.0 || offset.y != 0.0) {
            return None;
        }
        Some(hit)
    }

    /// Get the text byte offset at a given point, using coordinates already transformed
    /// to be relative to this inline root's content box.
    /// Returns Some(byte_offset) if the point hits text, None otherwise.
    pub fn text_offset_at_point(&self, x: f32, y: f32) -> Option<usize> {
        if !self.flags.is_inline_root() {
            return None;
        }

        let inline_layout = self.element_data()?.inline_layout_data.as_ref()?;
        let y = y - inline_layout.block_offset;

        // Use Parley's cluster hit testing (from_point is more forgiving than from_point_exact)
        let (cluster, side) = self.text_cluster_at_point(x, y, false)?;

        // Determine byte offset based on which side of the cluster was clicked
        // For LTR text: left side = start of cluster, right side = end of cluster
        // For RTL text: left side = end of cluster, right side = start of cluster
        // Also, explicit line breaks should always use start to avoid cursor appearing on next line
        let is_leading = side == ClusterSide::Left;
        let offset = if cluster.is_rtl() {
            if is_leading {
                cluster.text_range().end
            } else {
                cluster.text_range().start
            }
        } else {
            // LTR text
            if is_leading || cluster.is_line_break() == Some(BreakReason::Explicit) {
                cluster.text_range().start
            } else {
                cluster.text_range().end
            }
        };

        Some(offset)
    }

    pub(crate) fn is_replaced_element(&self) -> bool {
        self.element_data().is_some_and(|el| {
            crate::layout::replaced::is_replaced_element(&el.name.local)
                && self.alt_fallback().is_none()
        })
    }

    pub(crate) fn is_inline_box_element(&self) -> bool {
        self.element_data().is_some_and(|el| {
            crate::layout::replaced::is_inline_box_element(&el.name.local)
                && self.alt_fallback().is_none()
        })
    }

    /// Whether this node is a non-atomic inline element: one that has no layout box of its
    /// own because it is flattened into the containing inline root's text layout as a style
    /// span.
    pub fn is_non_atomic_inline(&self) -> bool {
        if self.flags.is_inline_root()
            || self.is_split_inline()
            || self.is_inline_box_element()
            || self.element_data().is_none()
        {
            return false;
        }
        self.display_style().is_some_and(|display| {
            display.outside() == DisplayOutside::Inline && display.inside() == DisplayInside::Flow
        })
    }

    /// The node whose box this node's `Layout.location` is relative to: the
    /// `oof_containing_block` for a hoisted out-of-flow box, otherwise the
    /// `layout_parent`.
    pub fn containing_block(&self) -> Option<NodeId> {
        self.oof_containing_block
            .get()
            .or_else(|| self.layout_parent.get())
    }

    /// Computes the Document-relative coordinates of the `Node`
    pub fn absolute_position(&self, x: f32, y: f32) -> crate::util::Point<f32> {
        // Where the box is drawn: sticky shifts included (caret, selection, CSSOM).
        let visual = self.visual_location();
        let x = x + visual.x - self.scroll_offset().x as f32;
        let y = y + visual.y - self.scroll_offset().y as f32;

        if self.is_fixed_to_viewport() {
            let scroll = self.tree().viewport_scroll();
            return crate::Point {
                x: x + scroll.x as f32,
                y: y + scroll.y as f32,
            };
        }

        // Recurse up the positioning hierarchy
        self.containing_block()
            .map(|i| self.with(i).absolute_position(x, y))
            .unwrap_or(crate::util::Point { x, y })
    }

    /// Whether this node can act as an [`offset_parent`](Self::offset_parent): a positioned
    /// element, or one of the elements that always qualify (`body`, `td`, `th`).
    pub(crate) fn is_offset_parent(&self) -> bool {
        let Some(styles) = self.primary_styles() else {
            return false;
        };
        if styles.get_box().position != Position::Static {
            return true;
        }
        self.data.is_element_with_tag_name(&local_name!("body"))
            || self.data.is_element_with_tag_name(&local_name!("td"))
            || self.data.is_element_with_tag_name(&local_name!("th"))
    }

    /// Whether this node is a non-positioned `body` element. When such an element is the
    /// `offsetParent`, `offsetLeft`/`offsetTop` are measured from the initial containing
    /// block origin rather than from the `body`'s padding edge.
    pub(crate) fn is_static_body(&self) -> bool {
        self.data.is_element_with_tag_name(&local_name!("body"))
            && self
                .primary_styles()
                .is_some_and(|styles| styles.get_box().position == Position::Static)
    }

    /// The nearest layout ancestor that is an offset parent, as in CSSOM View's
    /// `offsetParent`.
    pub fn offset_parent(&self) -> Option<&Node> {
        let mut node = self;
        loop {
            node = self.with(node.containing_block()?);
            if node.is_offset_parent() {
                return Some(node);
            }
        }
    }

    /// The node that the boxes of [`inline_fragment_boxes`](Self::inline_fragment_boxes) are
    /// relative to: the inline root, or the element itself if blocks split it.
    pub(crate) fn inline_fragments_origin(&self) -> Option<&Node> {
        if self.is_split_inline() {
            return Some(self);
        }
        self.inline_root_ancestor()
    }

    /// The fragment boxes of a non-atomic inline element, in CSS pixels relative
    /// to the border box of its inline root. If blocks split it, there is also one around each run of
    /// blocks, and they are relative to its own layout box.
    ///
    /// Returns `None` for nodes that have their own layout box.
    pub fn inline_fragment_boxes(&self) -> Option<impl Iterator<Item = taffy::Rect<f32>> + '_> {
        self.inline_fragment_boxes_with_offsets(true)
    }

    pub(crate) fn inline_fragment_boxes_with_offsets(
        &self,
        apply_offsets: bool,
    ) -> Option<impl Iterator<Item = taffy::Rect<f32>> + '_> {
        // The layout box of a split inline box is shifted as a whole
        let mut offset = crate::Point { x: 0.0, y: 0.0 };
        let rects = if self.is_split_inline() {
            let boxes = self.split_inline_boxes(|root| root.fragment_boxes_of(self.id), false);
            boxes.into_iter().map(|(rect, _)| rect).collect()
        } else if self.is_non_atomic_inline() {
            if apply_offsets {
                offset = self.sticky_offset();
            }
            let inline_root = self.inline_root_ancestor()?;
            inline_root.element_data()?.inline_layout_data.as_ref()?;
            inline_root.fragment_boxes_of(self.id)
        } else {
            return None;
        };
        Some(rects.into_iter().map(move |rect| taffy::Rect {
            left: rect.left + offset.x,
            top: rect.top + offset.y,
            right: rect.right + offset.x,
            bottom: rect.bottom + offset.y,
        }))
    }

    /// What is around the boxes of a non-atomic inline element.
    pub(crate) fn inline_bounds(&self, apply_offsets: bool) -> Option<taffy::Rect<f32>> {
        (self.inline_fragment_boxes_with_offsets(apply_offsets)?).reduce(|a, b| taffy::Rect {
            left: a.left.min(b.left),
            right: a.right.max(b.right),
            top: a.top.min(b.top),
            bottom: a.bottom.max(b.bottom),
        })
    }

    /// The boxes of the inline element `id` in the lines of this inline root, in CSS pixels relative
    /// to its border box. Bidirectional text can split the box on a line.
    pub(crate) fn fragment_boxes_of(&self, id: NodeId) -> Vec<taffy::Rect<f32>> {
        let Some(inline_layout) =
            (self.element_data()).and_then(|el| el.inline_layout_data.as_ref())
        else {
            return Vec::new();
        };
        let scale = inline_layout.layout.scale();
        let layout = self.unrounded_layout();
        let x = layout.padding.left + layout.border.left;
        let y = layout.padding.top + layout.border.top + inline_layout.block_offset;
        let fragments = self.inline_fragments(|node| node.id == id);
        (fragments.iter().map(|fragment| fragment.rect))
            .map(|rect| taffy::Rect {
                left: x + rect.left / scale,
                top: y + rect.top / scale,
                right: x + rect.right / scale,
                bottom: y + rect.bottom / scale,
            })
            .collect()
    }

    /// The fragments of the `wanted` non-atomic inline boxes in the lines of this inline root, in
    /// the coordinates of its text layout. A box comes before the ones inside it.
    pub fn inline_fragments(&self, wanted: impl Fn(&Node) -> bool) -> Vec<InlineFragment> {
        let Some(text) = self
            .element_data()
            .and_then(|el| el.inline_layout_data.as_deref())
        else {
            return Vec::new();
        };
        let layout = self.unrounded_layout();
        let width = layout.size.width - (layout.padding + layout.border).horizontal_axis_sum();
        crate::layout::inline::inline_fragments(self, text, width, wanted)
    }

    /// CSSOM View's `offsetLeft`/`offsetTop`: the offset of this node's border box from the
    /// padding edge of its [`offset_parent`](Self::offset_parent).
    pub fn offset_top_left(&self) -> crate::util::Point<f32> {
        let mut x = 0.0;
        let mut y = 0.0;
        let mut current = self;

        // Non-atomic inlines have no layout box of their own: start from the first
        // fragment box (relative to the inline root's border box) and continue the
        // walk from the inline root.
        if let Some(mut fragments) = self.inline_fragment_boxes() {
            if let Some(first) = fragments.next() {
                x += first.left;
                y += first.top;
            }
            let Some(inline_root) = self.inline_fragments_origin() else {
                return crate::util::Point { x, y };
            };
            if inline_root.id != self.id
                && inline_root.is_offset_parent()
                && !inline_root.is_static_body()
            {
                let border = inline_root.final_layout().border;
                return crate::util::Point {
                    x: x - border.left,
                    y: y - border.top,
                };
            }
            current = inline_root;
        }

        loop {
            // `offsetTop` of a sticky box reports where it is drawn.
            let visual = current.visual_location();
            x += visual.x;
            y += visual.y;

            let Some(parent_id) = current.containing_block() else {
                break;
            };
            let parent = self.with(parent_id);
            if parent.is_offset_parent() && !parent.is_static_body() {
                let border = parent.final_layout().border;
                x -= border.left;
                y -= border.top;
                // Its padding edge is that of its first box
                let first =
                    parent.split_inline_boxes(|root| root.fragment_boxes_of(parent.id), true);
                if let Some((first, _)) = first.first() {
                    let edges = crate::layout::inline::InlineBoxEdges::new(parent, None);
                    x -= first.left + edges.border.left;
                    y -= first.top + edges.border.top;
                }
                break;
            }
            current = parent;
        }
        crate::util::Point { x, y }
    }

    /// CSSOM View's `clientWidth`: the width of the padding box (border box minus
    /// borders and scrollbar)
    pub fn client_width(&self) -> f32 {
        if self.is_split_inline() {
            return 0.0;
        }
        let layout = self.final_layout();
        layout.size.width - layout.border.left - layout.border.right - layout.scrollbar_size.width
    }

    /// CSSOM View's `clientHeight`: the height of the padding box (border box minus
    /// borders and scrollbar)
    pub fn client_height(&self) -> f32 {
        if self.is_split_inline() {
            return 0.0;
        }
        let layout = self.final_layout();
        layout.size.height - layout.border.top - layout.border.bottom - layout.scrollbar_size.height
    }

    /// CSSOM View's `scrollWidth`: the width of the node's content, including
    /// content not visible due to overflow
    pub fn scroll_width(&self) -> f32 {
        self.cssom_scroll_size().width
    }

    /// CSSOM View's `scrollHeight`: the height of the node's content, including
    /// content not visible due to overflow
    pub fn scroll_height(&self) -> f32 {
        self.cssom_scroll_size().height
    }

    fn cssom_scroll_size(&self) -> taffy::Size<f32> {
        if self.is_split_inline() {
            return taffy::Size::ZERO;
        }
        let size = self.scroll_size_with_legend();
        // The legend is no part of the scrolling area
        match self.legend_geometry() {
            Some(legend) => size - legend.content_inset.sum_axes(),
            None => size,
        }
    }

    fn scroll_size_with_legend(&self) -> taffy::Size<f32> {
        let layout = self.final_layout();
        if self.primary_styles().is_none() {
            return taffy::Size {
                width: self.client_width() + layout.scroll_width(),
                height: self.client_height() + layout.scroll_height(),
            };
        }
        let overflow = taffy::CoreStyle::overflow(&self.layout_style());
        if overflow.x.is_scroll_container() || overflow.y.is_scroll_container() {
            return taffy::Size {
                width: self.client_width() + layout.scroll_width(),
                height: self.client_height() + layout.scroll_height(),
            };
        }

        // Non-scroll containers retain both sides for propagation and hit testing, but do not
        // carry scroll-origin flags. CSSOM still measures their scrolling area from its origin.
        let reversed = self.overflow_is_reversed();
        let overflow = layout.scrollable_overflow_rect;
        taffy::Size {
            width: if reversed.x {
                self.client_width() - overflow.left()
            } else {
                self.client_width().max(overflow.right())
            },
            height: if reversed.y {
                self.client_height() - overflow.top()
            } else {
                self.client_height().max(overflow.bottom())
            },
        }
    }

    /// The axes on which the scrolling area of a box that is no scroll container goes on to the left or
    /// to the top. For the root element it is that of the viewport, whose origin only depends on the
    /// principal writing mode.
    pub(crate) fn overflow_is_reversed(&self) -> crate::Point<bool> {
        let mut inline = false;
        let mut block = false;
        let mut vertical = false;
        if let Some(style) = self.primary_styles() {
            let is_root = self.is_root_element();
            let wm = match is_root {
                true => crate::scrolling::principal_writing_mode(self),
                false => style.writing_mode,
            };
            inline = wm.direction().is_rtl();
            block = wm.block_left_is_end();
            vertical = wm.swaps_axes();
            if !is_root
                && self.display_style().is_some_and(|display| {
                    matches!(
                        display.inside(),
                        DisplayInside::Flex | DisplayInside::WebkitBox
                    )
                })
            {
                let position = style.get_position();
                let row = matches!(
                    position.flex_direction,
                    FlexDirection::Row | FlexDirection::RowReverse
                );
                let reverse = matches!(
                    position.flex_direction,
                    FlexDirection::RowReverse | FlexDirection::ColumnReverse
                );
                let wrap_reverse = position
                    .flex_wrap
                    .contains(style::values::computed::FlexWrap::WRAP_REVERSE);
                inline ^= if row { reverse } else { wrap_reverse };
                block ^= if row { wrap_reverse } else { reverse };
            }
        }
        let (x, y) = if vertical {
            (block, inline)
        } else {
            (inline, block)
        };
        crate::Point { x, y }
    }

    /// Signed CSSOM scroll offsets, with zero at the initial scroll position.
    pub(crate) fn scroll_range(&self) -> (crate::Point<f64>, crate::Point<f64>) {
        let layout = self.final_layout();
        let reversed = layout.scrollable_overflow_rect.is_reversed();
        let width = layout.scroll_width() as f64;
        let height = layout.scroll_height() as f64;
        (
            crate::Point {
                x: if reversed.x { -width } else { 0.0 },
                y: if reversed.y { -height } else { 0.0 },
            },
            crate::Point {
                x: if reversed.x { 0.0 } else { width },
                y: if reversed.y { 0.0 } else { height },
            },
        )
    }

    /// Whether the node is a scroll container: its `overflow` is not `visible` or `clip` on
    /// at least one axis.
    pub fn is_scroll_container(&self) -> bool {
        if self.is_split_inline() {
            return false;
        }
        let overflow = self.used_overflow();
        overflow.x.is_scrollable() || overflow.y.is_scrollable()
    }

    /// Whether the node's `overscroll-behavior` stops scroll chaining on each axis.
    /// `contain` and `none` both do, as Blitz draws no overscroll effect.
    pub(crate) fn contains_overscroll(&self) -> crate::Point<bool> {
        use style::values::computed::OverscrollBehavior;
        let contains = |behavior| {
            matches!(
                behavior,
                OverscrollBehavior::Contain | OverscrollBehavior::None
            )
        };
        match self.primary_styles() {
            Some(styles) => crate::Point {
                x: contains(styles.get_box().overscroll_behavior_x),
                y: contains(styles.get_box().overscroll_behavior_y),
            },
            None => crate::Point { x: false, y: false },
        }
    }

    /// Does the node generate any boxes? (e.g. `getClientRects()` returns an empty
    /// list for boxless nodes, such as `display: none`, `display: contents`, or
    /// detached elements)
    pub fn has_boxes(&self) -> bool {
        self.flags.is_in_document()
            && !self.display_style().is_some_and(|display| {
                matches!(
                    display.inside(),
                    style::values::specified::box_::DisplayInside::None
                        | style::values::specified::box_::DisplayInside::Contents
                )
            })
    }

    /// Creates a synthetic click event
    pub fn synthetic_click_event(&self, mods: Modifiers) -> DomEventData {
        DomEventData::Click(self.synthetic_click_event_data(mods))
    }

    pub fn synthetic_click_event_data(&self, mods: Modifiers) -> BlitzPointerEvent {
        let absolute_position = self.absolute_position(0.0, 0.0);
        let x = absolute_position.x + (self.final_layout().size.width / 2.0);
        let y = absolute_position.y + (self.final_layout().size.height / 2.0);

        BlitzPointerEvent {
            id: BlitzPointerId::MOUSE,
            is_primary: true,
            coords: PointerCoords {
                page_x: x,
                page_y: y,

                // TODO: should these be different?
                screen_x: x,
                screen_y: y,
                client_x: x,
                client_y: y,
            },
            mods,
            button: Default::default(),
            buttons: Default::default(),
            details: Default::default(),
            element: Default::default(),
            active_pointers: Default::default(),
        }
    }
}

/// It might be wrong to expose this since what does *equality* mean outside the dom?
impl PartialEq for Node {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for Node {}

impl std::fmt::Debug for Node {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // FIXME: update to reflect changes to fields
        f.debug_struct("NodeData")
            .field("parent", &self.parent)
            .field("id", &self.id)
            .field("is_inline_root", &self.flags.is_inline_root())
            .field("children", &self.children)
            .field("layout_children", &self.layout_children.borrow())
            // .field("style", &self.style)
            .field("node", &self.data)
            .field("stylo_element_data", &self.try_stylo_element_data())
            // .field("unrounded_layout", &self.unrounded_layout)
            // .field("final_layout", &self.final_layout)
            .finish()
    }
}

/// Whether a box with `style` is out of flow: Taffy positions it from its containing
/// block's hoisted child list rather than from its parent (`display: none` boxes generate
/// no box and are never hoisted).
pub(crate) fn style_is_out_of_flow(style: &ComputedValues) -> bool {
    let box_style = style.get_box();
    matches!(box_style.position, Position::Absolute | Position::Fixed)
        && !box_style.display.is_none()
}

#[cfg(test)]
mod test {
    use style_dom::ElementState;

    use crate::{Attribute, BaseDocument, DocumentConfig, ElementData, NodeData, qual_name};

    #[test]
    fn create_node_with_disabled_attr() {
        let mut document = BaseDocument::new(DocumentConfig::default());
        let node = document.create_node(NodeData::Element(Box::new(ElementData::new(
            qual_name!("button"),
            vec![Attribute {
                name: qual_name!("disabled"),
                value: "".into(),
            }],
        ))));
        let node = document.get_node(node).unwrap();

        assert!(
            node.element_state().contains(ElementState::DISABLED),
            "form node is disabled"
        );
        assert!(
            !node.element_state().contains(ElementState::ENABLED),
            "form node is not enabled"
        );
    }

    #[test]
    fn ignore_disabled_attr_content() {
        let mut document = BaseDocument::new(DocumentConfig::default());
        let node = document.create_node(NodeData::Element(Box::new(ElementData::new(
            qual_name!("button"),
            vec![Attribute {
                name: qual_name!("disabled"),
                value: "false".into(),
            }],
        ))));
        let node = document.get_node(node).unwrap();

        assert!(
            node.element_state().contains(ElementState::DISABLED),
            "form node is disabled"
        );
        assert!(
            !node.element_state().contains(ElementState::ENABLED),
            "form node is not enabled"
        );
    }

    #[test]
    fn create_node_with_ignored_disable() {
        let mut document = BaseDocument::new(DocumentConfig::default());
        let node = document.create_node(NodeData::Element(Box::new(ElementData::new(
            qual_name!("a"),
            vec![Attribute {
                name: qual_name!("disabled"),
                value: "".into(),
            }],
        ))));
        let node = document.get_node(node).unwrap();

        assert!(
            !node.element_state().contains(ElementState::DISABLED),
            "Non form node cannot be disabled"
        );
        assert!(
            !node.element_state().contains(ElementState::ENABLED),
            "Non form node cannot be enabled"
        );
    }

    #[test]
    fn create_empty_enabled_node() {
        let mut document = BaseDocument::new(DocumentConfig::default());
        let node = document.create_node(NodeData::Element(Box::new(ElementData::new(
            qual_name!("button"),
            vec![],
        ))));
        let node = document.get_node(node).unwrap();

        assert!(
            node.element_state().contains(ElementState::ENABLED),
            "Button should be enabled by default"
        );
    }
}
