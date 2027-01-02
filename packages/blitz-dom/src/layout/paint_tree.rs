//! Construction of the paint tree (`Node::paint_children` and
//! `Node::stacking_context`) from the laid-out box tree.
//!
//! The pass runs once per frame after layout and builds *topology* only: which
//! node ids each node paints itself and which z-indexed descendants are hoisted
//! to the nearest stacking-context root. Geometry (a hoisted box's offset from
//! its stacking-context root) is derived at use time from `final_layout()` and
//! memoised per geometry generation, so replaying a cached list for a clean
//! subtree can never paint or hit-test a box where layout no longer puts it.

use blitz_traits::node_id::NodeId;
use kurbo::{Rect as KurboRect, Vec2};
use std::cell::Cell;
use std::collections::HashMap;
use std::range::Range;
use stylo_taffy::CopyStyleGetters;
use thin_vec::ThinVec;

use crate::layout::damage::ALL_DAMAGE;
use crate::node::{NodeFlags, UNCLIPPED};
use crate::tree::NodeTree;
use crate::{BaseDocument, Node};
use style::properties::generated::longhands::position::computed_value::T as Position;
use style::selector_parser::RestyleDamage;
use style::values::computed::{Display, Float};
use style::values::specified::box_::DisplayInside;
use taffy::{Point, Rect};

/// A fixed-position box whose containing block is the root element is
/// positioned against the viewport and does not scroll with it: this cancels the
/// scroll that the root element applies to its children.
/// A fixed box contained by a transformed ancestor scrolls with it.
fn fixed_offset(tree: &NodeTree, child: &Node) -> Point<f32> {
    if !child.is_fixed_to_viewport() {
        return Point::ZERO;
    }
    let Some(cb) = child.containing_block().and_then(|id| tree.get(id)) else {
        return Point::ZERO;
    };
    let scroll_offset = *cb.scroll_offset();
    let viewport_scroll = tree.viewport_scroll();
    Point {
        x: scroll_offset.x as f32 + viewport_scroll.x as f32,
        y: scroll_offset.y as f32 + viewport_scroll.y as f32,
    }
}

/// Offset of the hoisted child `child_id` from the border box of its
/// stacking-context root `sc_root_id`, excluding the child's own
/// `final_layout().location`: the sum of `location - scroll_offset` of every
/// box strictly between the two on the child's positioning chain.
///
/// Walks `Node::containing_block` (the out-of-flow containing block for boxes
/// hoisted by Taffy, otherwise `layout_parent`, which is set for every layout
/// child by `resolve_layout_children`, anonymous blocks included).
pub fn hoisted_child_position(tree: &NodeTree, sc_root_id: NodeId, child_id: NodeId) -> Point<f32> {
    let child = &tree[child_id];
    let mut position = fixed_offset(tree, child);
    let mut current = child.containing_block();

    while let Some(id) = current {
        if id == sc_root_id {
            break;
        }
        let Some(node) = tree.get(id) else {
            break;
        };
        // Where the box is drawn: a `position: sticky` ancestor carries its
        // hoisted descendants along with its shift.
        let location = node.visual_location();
        let scroll_offset = *node.scroll_offset();
        position.x += location.x - scroll_offset.x as f32;
        position.y += location.y - scroll_offset.y as f32;
        current = node.containing_block();
    }
    position
}

/// A child with a z_index that is hoisted up to it's containing Stacking Context for paint purposes
#[derive(Debug, Clone)]
pub struct HoistedPaintChild {
    pub node_id: NodeId,
    pub z_index: i32,
    /// The box whose place in tree order this has: the node itself, or the positioned table row or
    /// row group that it is painted for
    place: NodeId,
    /// `(geometry generation, offset from the stacking-context root)`, see
    /// [`Self::position`]. Generation `0` is never current.
    position: Cell<(u64, Point<f32>)>,
    /// Boxed, as few children are clipped
    clip: Option<Box<HoistedChildClip>>,
}

#[derive(Debug, Clone)]
struct HoistedChildClip {
    /// The innermost box that clips the child on its way to the stacking-context root. All boxes
    /// that do are between this one and the root, on the containing block chain.
    ///
    /// The child itself, if it is fixed and the `clip` of boxes that it is in applies. They need not
    /// be on that chain.
    clipped_by: NodeId,
    /// The same as `position` for [`StackingContext::clip`]
    rect: Cell<(u64, KurboRect)>,
}

impl HoistedPaintChild {
    fn new(node_id: NodeId, z_index: i32) -> Self {
        Self {
            node_id,
            z_index,
            place: node_id,
            position: Cell::new((0, Point::ZERO)),
            clip: None,
        }
    }

    /// The child's offset from the border box of its stacking-context root
    /// (`sc_root_id`), excluding the child's own `final_layout().location`.
    /// Computed at most once per geometry generation.
    pub fn position(&self, tree: &NodeTree, sc_root_id: NodeId) -> Point<f32> {
        let generation = tree.geometry_generation();
        let (stamp, cached) = self.position.get();
        if stamp == generation {
            return cached;
        }
        let position = hoisted_child_position(tree, sc_root_id, self.node_id);
        self.position.set((generation, position));
        position
    }

    /// The innermost box that clips the child, if there is one below the stacking-context root
    pub fn clipped_by(&self) -> Option<NodeId> {
        self.clip.as_ref().map(|clip| clip.clipped_by)
    }

    /// Call `visit` for all clips that [`StackingContext::clip`] is made of, from the inside out.
    pub fn visit_clips<'a>(
        &self,
        tree: &'a NodeTree,
        sc_root_id: NodeId,
        mut visit: impl FnMut(AncestorClip<'a>),
    ) {
        // A DOM mutation since the last `resolve` can have dropped the box.
        let Some(mut node) = self.clipped_by().and_then(|id| tree.get(id)) else {
            return;
        };
        if node.id == self.node_id {
            for around in node.clips_around_fixed() {
                let mut position = hoisted_child_position(tree, sc_root_id, around.id);
                // There can be a fixed box between that one and the root.
                let chain = std::iter::successors(around.containing_block(), |id| {
                    tree.get(*id).and_then(|node| node.containing_block())
                });
                for id in chain.take_while(|id| *id != sc_root_id) {
                    let offset = tree.get(id).map(|node| fixed_offset(tree, node));
                    position = position + offset.unwrap_or(Point::ZERO);
                }
                let location = around.visual_location();
                let position = Vec2::new(
                    (position.x + location.x) as f64,
                    (position.y + location.y) as f64,
                );
                if let Some(rect) = around.css_clip_rect() {
                    visit(AncestorClip {
                        node: around,
                        position,
                        rect: rect + position,
                        is_overflow: false,
                    });
                }
            }
            let outer = node.containing_block().filter(|&id| id != sc_root_id);
            let Some(outer) = outer.and_then(|id| tree.get(id)) else {
                return;
            };
            node = outer;
        }
        let position = hoisted_child_position(tree, sc_root_id, node.id);
        let mut position = Vec2::new(position.x as f64, position.y as f64);
        let mut content = self.node_id;
        loop {
            let location = node.visual_location();
            let location = Vec2::new(location.x as f64, location.y as f64);
            let mut visit = |rect: Option<KurboRect>, is_overflow| {
                if let Some(rect) = rect {
                    visit(AncestorClip {
                        node,
                        position: position + location,
                        rect: rect + position + location,
                        is_overflow,
                    });
                }
            };
            let overflow = node.overflow_clip_rect();
            visit(
                overflow.filter(|_| !node.rendered_legend_contains(content)),
                true,
            );
            visit(node.css_clip_rect(), false);

            let Some(outer) = node
                .containing_block()
                .filter(|&id| id != sc_root_id)
                .and_then(|id| tree.get(id))
            else {
                break;
            };
            // `position` is the sum of `location - scroll_offset` of the boxes further out.
            let location = outer.visual_location();
            let scroll_offset = *outer.scroll_offset();
            position.x -= location.x as f64 - scroll_offset.x;
            position.y -= location.y as f64 - scroll_offset.y;
            (content, node) = (node.id, outer);
        }
    }

    /// Whether [`Self::position`] is memoised for the current geometry generation.
    pub fn position_is_cached(&self, tree: &NodeTree) -> bool {
        self.position.get().0 == tree.geometry_generation()
    }
}

/// A box that clips a hoisted child, see [`HoistedPaintChild::visit_clips`]
pub struct AncestorClip<'a> {
    pub node: &'a Node,
    /// The border box of `node` in CSS pixels relative to the stacking-context root, like `rect`
    pub position: Vec2,
    pub rect: KurboRect,
    /// Whether this is the overflow clip, which can have rounded corners, and not that of the
    /// `clip` property
    pub is_overflow: bool,
}

#[derive(Debug)]
pub struct StackingContext {
    pub children: ThinVec<HoistedPaintChild>,
    /// The number of hoisted point children with negative z_index
    pub negative_z_count: u32,
    /// `(geometry generation, bounding box of the hoisted children)`, see
    /// [`Self::hoisted_content_bbox`].
    hoisted_content_bbox: Cell<(u64, Rect<f32>)>,
    /// `(geometry generation, clipping box, clip)`: the last result of [`Self::clip`], as
    /// neighbours are often in the same box.
    last_clip: Cell<(u64, Option<NodeId>, KurboRect)>,
}

impl StackingContext {
    /// Build a sorted stacking context from the hoisted entries collected for it.
    fn from_children(children: ThinVec<HoistedPaintChild>) -> Self {
        let mut sc = Self {
            children,
            negative_z_count: 0,
            hoisted_content_bbox: Cell::new((0, Rect::ZERO)),
            last_clip: Cell::new((0, None, UNCLIPPED)),
        };
        sc.sort();
        sc
    }

    /// What the boxes between a hoisted child and the stacking-context root (`sc_root_id`) clip it
    /// to, in CSS pixels relative to the border box of the root. Without rounded corners, and
    /// without bounds where there is no clip. Computed at most once per geometry generation.
    pub fn clip(
        &self,
        child: &HoistedPaintChild,
        tree: &NodeTree,
        sc_root_id: NodeId,
    ) -> Option<KurboRect> {
        let HoistedChildClip { clipped_by, rect } = child.clip.as_deref()?;
        let generation = tree.geometry_generation();
        let (stamp, cached) = rect.get();
        if stamp == generation {
            return Some(cached);
        }
        // A fieldset clips less of its legend than of its content.
        let has_legend = (tree.get(*clipped_by)).is_some_and(|it| it.rendered_legend().is_some());
        let (stamp, last, mut clip) = self.last_clip.get();
        if has_legend || stamp != generation || last != Some(*clipped_by) {
            clip = UNCLIPPED;
            child.visit_clips(tree, sc_root_id, |it| clip = clip.intersect(it.rect));
            self.last_clip.set((generation, Some(*clipped_by), clip));
        }
        rect.set((generation, clip));
        Some(clip)
    }

    /// Bounding box (in CSS pixels relative to the stacking-context root
    /// `sc_root_id`, unscrolled) of the scrollable overflow of all hoisted
    /// children, including their transforms and the clips of the boxes around
    /// them. `scale` is the device pixel ratio `scrollable_overflow` is stored
    /// in. Computed at most once per geometry generation.
    pub fn hoisted_content_bbox(
        &self,
        tree: &NodeTree,
        sc_root_id: NodeId,
        scale: f64,
    ) -> Rect<f32> {
        let generation = tree.geometry_generation();
        let (stamp, cached) = self.hoisted_content_bbox.get();
        if stamp == generation {
            return cached;
        }

        let child_rect = |child: &HoistedPaintChild| -> Option<Rect<f32>> {
            let node = tree.get(child.node_id)?;
            let position = child.position(tree, sc_root_id);
            let location = node.visual_location();
            let mut overflow = *node.scrollable_overflow();
            if let Some(transform) = node.transform().as_deref() {
                overflow = transform.transform_rect_bbox(overflow);
            }
            let left = position.x + location.x;
            let top = position.y + location.y;
            let mut rect = Rect {
                left: left + (overflow.x0 / scale) as f32,
                top: top + (overflow.y0 / scale) as f32,
                right: left + (overflow.x1 / scale) as f32,
                bottom: top + (overflow.y1 / scale) as f32,
            };
            if let Some(clip) = self.clip(child, tree, sc_root_id) {
                rect.left = rect.left.max(clip.x0 as f32);
                rect.top = rect.top.max(clip.y0 as f32);
                rect.right = rect.right.min(clip.x1 as f32);
                rect.bottom = rect.bottom.min(clip.y1 as f32);
            }
            Some(rect)
        };

        // Children dropped by a DOM mutation since the last `resolve` yield
        // `None` and are left out, like hit testing skips them.
        let mut rects = self.children.iter().filter_map(child_rect);
        let mut area = rects.next().unwrap_or(Rect::ZERO);
        for pos in rects {
            area.left = area.left.min(pos.left);
            area.top = area.top.min(pos.top);
            area.right = area.right.max(pos.right);
            area.bottom = area.bottom.max(pos.bottom);
        }
        self.hoisted_content_bbox.set((generation, area));
        area
    }

    pub fn sort(&mut self) {
        self.children.sort_by_key(|c| c.z_index);
        self.negative_z_count = self.children.iter().take_while(|c| c.z_index < 0).count() as u32;
    }

    pub fn neg_z_range(&self) -> Range<usize> {
        Range::from(0..self.negative_z_count as usize)
    }

    pub fn pos_z_range(&self) -> Range<usize> {
        Range::from(self.negative_z_count as usize..self.children.len())
    }

    pub fn neg_z_hoisted_children(
        &self,
    ) -> impl ExactSizeIterator<Item = &HoistedPaintChild> + DoubleEndedIterator {
        self.children[self.neg_z_range()].iter()
    }

    pub fn pos_z_hoisted_children(
        &self,
    ) -> impl ExactSizeIterator<Item = &HoistedPaintChild> + DoubleEndedIterator {
        self.children[self.pos_z_range()].iter()
    }
}

impl BaseDocument {
    /// Rebuild `paint_children` and `stacking_context` for the tree rooted at
    /// `root_id` from the laid-out box tree.
    ///
    /// Each node's layout children are placed either in its `paint_children`
    /// (sorted by paint order) or, when they have a non-zero `z-index` and are
    /// positioned or flex/grid items, in the nearest ancestor stacking context.
    ///
    /// Subtrees whose stored damage lacks `REBUILD_STACKING_CONTEXT` are skipped: their
    /// own lists are still valid and the entries they contributed to the
    /// enclosing stacking context are replayed from `Node::sc_contribution_cache`.
    pub(crate) fn build_paint_tree(&mut self, root_id: NodeId) {
        self.build_paint_tree_impl(root_id, None);
    }

    /// `stacking_context` is the entry list of the nearest ancestor stacking
    /// context, or `None` when `node_id` is itself a stacking-context root.
    fn build_paint_tree_impl(
        &mut self,
        node_id: NodeId,
        stacking_context: Option<&mut ThinVec<HoistedPaintChild>>,
    ) {
        {
            let node = &self.nodes[node_id];
            // `propagate_damage_flags` stores the union of a node's own and
            // its descendants' damage on the node, so the absence of
            // `REBUILD_STACKING_CONTEXT` (which every heavier level implies)
            // means nothing in the subtree can have changed a paint list.
            // Anonymous boxes are never skipped: damage marking walks the DOM
            // parent chain, which bypasses them.
            //
            // Whether a node is a stacking-context root also depends on its
            // parent (z-indexed flex/grid items), which does not damage the
            // node itself, so the role the caller resolved must match the one
            // this node was last built with.
            let role_unchanged = node.stacking_context.is_some() == stacking_context.is_none();
            let clean = role_unchanged
                && !node
                    .damage()
                    .unwrap_or(ALL_DAMAGE)
                    .contains(RestyleDamage::REBUILD_STACKING_CONTEXT)
                && !node.is_anonymous();
            if clean {
                if let Some(stacking_context) = stacking_context {
                    stacking_context.extend(node.sc_contribution_cache.borrow().iter().cloned());
                }
                return;
            }
        }

        let Some(display) = self.nodes[node_id].display_style() else {
            return;
        };

        // Entries hoisted out of this subtree are collected directly into the
        // storage that will hold them afterwards: the node's own stacking
        // context for a root, otherwise its contribution cache (from which
        // they are copied into the enclosing stacking context below).
        let mut entries = {
            let node = &mut self.nodes[node_id];
            let mut entries = match stacking_context {
                None => node
                    .stacking_context
                    .take()
                    .map(|sc| sc.children)
                    .unwrap_or_default(),
                Some(_) => std::mem::take(&mut *node.sc_contribution_cache.borrow_mut()),
            };
            entries.clear();
            entries
        };

        let children = self.nodes[node_id].layout_children.borrow_mut().take();
        if let Some(children) = children {
            let is_flex_or_grid = matches!(
                display.inside(),
                DisplayInside::Flex | DisplayInside::Grid | DisplayInside::GridLanes
            );

            // Out-of-flow boxes are laid out (and painted) relative to their
            // containing block, as recorded by Taffy's out-of-flow pass in the
            // containing block's `hoisted_children`. A box whose containing
            // block is not its layout parent is owned by the containing block;
            // its layout parent neither visits nor lists it.
            let owned_here = |doc: &Self, child_id: NodeId| -> bool {
                doc.nodes[child_id]
                    .oof_containing_block
                    .get()
                    .is_none_or(|cb| cb == node_id)
            };
            // Boxes hoisted to this node from further down the tree, keyed by
            // the index of the layout child they descend from: they are visited
            // and listed in tree order, directly after that child (CSS 2.1
            // Appendix E). Boxes whose layout-parent chain does not lead through
            // a layout child of this node come after all of them.
            let hoisted: Vec<NodeId> = self.nodes[node_id]
                .hoisted_children
                .borrow()
                .iter()
                .copied()
                .filter(|&id| {
                    self.nodes
                        .get(id)
                        .is_some_and(|n| n.layout_parent.get() != Some(node_id))
                })
                .collect();
            // A long table can have a box in every row.
            let child_indices: Option<HashMap<NodeId, usize>> = (hoisted.len() > 16)
                .then(|| children.iter().enumerate().map(|(i, &c)| (c, i)).collect());
            let mut hoisted_past_parent: Vec<(usize, NodeId)> = hoisted
                .into_iter()
                .map(|id| {
                    let anchor = self
                        .layout_child_containing(node_id, id)
                        .and_then(|anchor| match &child_indices {
                            Some(indices) => indices.get(&anchor).copied(),
                            None => children.iter().position(|&c| c == anchor),
                        })
                        .unwrap_or(children.len());
                    (anchor, id)
                })
                .collect();
            hoisted_past_parent.sort_by_key(|&(anchor, _)| anchor);
            let mut next_hoisted = 0;

            let is_layer_root =
                stacking_context.is_none() || self.nodes[node_id].is_paint_layer_root();
            let keyed_base = self.scratch.keyed_children.len();
            let is_flex = display.inside() == DisplayInside::Flex;
            let is_table = self.nodes[node_id].flags.is_table_root();
            let mut parts = PositionedParts::default();

            for (index, &child_id) in children.iter().enumerate() {
                let entries_base = entries.len();
                let mut lifted_base = self.scratch.keyed_children.len();
                if !owned_here(self, child_id) {
                } else if is_table && self.nodes[child_id].is_collapsed_cell() {
                    self.build_unpainted(child_id);
                } else if is_table
                    && let Some(part) = self.positioned_part_around(node_id, child_id)
                {
                    self.build_in_positioned_part(child_id, part, &mut parts);
                } else {
                    let is_sc_root = self.nodes[child_id].is_stacking_context_root(is_flex_or_grid);
                    let first_entry = entries.len();
                    self.build_paint_tree_impl(
                        child_id,
                        match is_sc_root {
                            true => None,
                            false => Some(&mut entries),
                        },
                    );

                    // Only stacking contexts with a non-zero z-index are lifted
                    // out of tree order into the enclosing stacking context's
                    // z-sorted list (CSS 2.1 Appendix E).
                    let child = &self.nodes[child_id];
                    // `z-index` does not apply to other boxes
                    let z_index = if is_flex_or_grid || child.is_positioned() {
                        child.z_index()
                    } else {
                        0
                    };
                    let mut paint_order = node_to_paint_order(child, is_flex_or_grid);
                    if is_sc_root {
                        // A stacking context, for example because of `opacity` or a transform,
                        // is painted like a positioned box, even if it is not one.
                        paint_order.0 = 2;
                    }
                    if is_flex && child.is_collapsed_flex_item() {
                        // Its lists are kept up to date, but none of it is painted.
                        entries.truncate(first_entry);
                    } else if is_sc_root && z_index != 0 {
                        entries.push(HoistedPaintChild::new(child_id, z_index))
                    } else if !is_layer_root && (is_sc_root || child.is_positioned()) {
                        // Positioned boxes paint above all in-flow content of
                        // the nearest positioned (or clipping) ancestor, not just
                        // of their parent: lift them out of this static box.
                        entries.push(HoistedPaintChild::new(child_id, 0))
                    } else {
                        let child = HoistedPaintChild::new(child_id, 0);
                        self.scratch.keyed_children.push((paint_order, child));
                    }
                    lifted_base = self.scratch.keyed_children.len();

                    // Positioned descendants lifted out of the static boxes of
                    // this child's subtree join this node's positioned paint
                    // level, in tree order after the child.
                    if is_layer_root && entries.len() > first_entry {
                        let subtree_entries: ThinVec<_> = entries.drain(first_entry..).collect();
                        for entry in subtree_entries {
                            if entry.z_index == 0 {
                                self.scratch
                                    .keyed_children
                                    .push(((2, paint_order.1), entry));
                            } else {
                                entries.push(entry);
                            }
                        }
                    }
                }

                let lifted = (entries.len(), self.scratch.keyed_children.len());
                while let Some(&(anchor, hoisted_id)) = hoisted_past_parent.get(next_hoisted)
                    && anchor == index
                {
                    next_hoisted += 1;
                    if is_table && let Some(part) = self.positioned_part_around(node_id, hoisted_id)
                    {
                        if self.nodes[part].is_in_collapsed_part() {
                            self.build_unpainted(hoisted_id);
                        } else {
                            self.build_in_positioned_part(hoisted_id, part, &mut parts);
                        }
                        continue;
                    }
                    self.attach_hoisted_past_parent(
                        hoisted_id,
                        is_flex_or_grid,
                        is_layer_root,
                        &mut entries,
                    );
                }
                // Both kinds of boxes come from the same subtree: put them in tree order.
                if lifted.0 > entries_base && entries.len() > lifted.0 {
                    entries[entries_base..].sort_by_cached_key(|e| self.paint_tree_path(e.place));
                }
                if lifted.1 > lifted_base && self.scratch.keyed_children.len() > lifted.1 {
                    let mut boxes = self.scratch.keyed_children.split_off(lifted_base);
                    boxes.sort_by_cached_key(|(_, e)| self.paint_tree_path(e.place));
                    self.scratch.keyed_children.append(&mut boxes);
                }
            }
            for &(_, hoisted_id) in &hoisted_past_parent[next_hoisted..] {
                self.attach_hoisted_past_parent(
                    hoisted_id,
                    is_flex_or_grid,
                    is_layer_root,
                    &mut entries,
                );
            }

            self.scratch.keyed_children[keyed_base..].sort_by_key(|&(paint_order, _)| paint_order);
            if !parts.order.is_empty() {
                // The rows and row groups come between the other positioned boxes of the table.
                for entry in self.paint_order_of_parts(parts) {
                    if entry.z_index == 0 && is_layer_root {
                        self.scratch.keyed_children.push(((2, 0), entry));
                    } else {
                        entries.push(entry);
                    }
                }
                entries.sort_by_cached_key(|e| self.paint_tree_path(e.place));
                let keyed = &self.scratch.keyed_children[keyed_base..];
                let in_flow = keyed.partition_point(|&((level, _), _)| level < 2);
                let mut boxes = self.scratch.keyed_children.split_off(keyed_base + in_flow);
                boxes.sort_by_cached_key(|(_, e)| self.paint_tree_path(e.place));
                self.scratch.keyed_children.append(&mut boxes);
            }

            let keyed = &self.scratch.keyed_children[keyed_base..];
            let clipped = keyed.iter().filter(|(_, child)| child.clip.is_some());
            let clipped: ThinVec<_> = clipped.map(|(_, child)| child.clone()).collect();
            let clipped = (!clipped.is_empty()).then(|| StackingContext::from_children(clipped));
            self.nodes[node_id].clipped_paint_children = clipped.map(Box::new);

            let mut paint_children = self.nodes[node_id]
                .paint_children
                .borrow_mut()
                .take()
                .unwrap_or_default();
            paint_children.clear();
            paint_children.extend(
                self.scratch
                    .keyed_children
                    .drain(keyed_base..)
                    .map(|(_, child)| child.node_id),
            );

            let node = &self.nodes[node_id];
            *node.paint_children.borrow_mut() = Some(paint_children);
            *node.layout_children.borrow_mut() = Some(children);
        }

        // All entries are on the way through this box, which is a containing block for each of them.
        if stacking_context.is_some() && !entries.is_empty() {
            let node = &self.nodes[node_id];
            let clipped = node.clipped_axes();
            if clipped.x || clipped.y || node.css_clip_rect().is_some() {
                for entry in entries.iter_mut().filter(|it| it.clip.is_none()) {
                    entry.clip = Some(Box::new(HoistedChildClip {
                        clipped_by: node_id,
                        rect: Cell::new((0, UNCLIPPED)),
                    }));
                }
            }
        }

        let node = &mut self.nodes[node_id];
        if let Some(stacking_context) = stacking_context {
            node.stacking_context = None;
            stacking_context.extend(entries.iter().cloned());
            *node.sc_contribution_cache.borrow_mut() = entries;
        } else {
            node.sc_contribution_cache.borrow_mut().clear();
            node.stacking_context = Some(Box::new(StackingContext::from_children(entries)));
        }
        let hides_subtree = self.hides_subtree(node_id);
        let node = &mut self.nodes[node_id];
        node.flags.set(NodeFlags::HIDES_SUBTREE, hides_subtree);
    }

    /// Whether a box is hidden, and so is all that is painted along with it
    fn hides_subtree(&self, node_id: NodeId) -> bool {
        let node = &self.nodes[node_id];
        if !node.is_hidden() {
            return false;
        }
        let is_visible = |id: NodeId| (self.nodes.get(id)).is_some_and(|node| !node.is_hidden());
        let text = (node.element_data()).and_then(|element| element.inline_layout_data.as_ref());
        if text.is_some_and(|text| (text.layout.styles().iter()).any(|s| is_visible(s.brush.id))) {
            return false;
        }
        let paint_children = node.paint_children.borrow();
        let hoisted = node.stacking_context.iter().flat_map(|it| &it.children);
        (paint_children.iter().flatten().copied())
            .chain(hoisted.map(|child| child.node_id))
            .map(|id| &self.nodes[id])
            .all(|node| {
                node.element_data().is_none() || node.flags.contains(NodeFlags::HIDES_SUBTREE)
            })
    }

    /// The place of a box in tree order, or in order-modified document order below flex and grid
    /// containers. An anonymous box is where its first child is.
    fn paint_tree_path(&self, id: NodeId) -> Vec<(i32, usize)> {
        let node = &self.nodes[id];
        let first = node.children.first().filter(|_| node.is_anonymous());
        let mut node = first.map_or(node, |&id| &self.nodes[id]);
        let mut path = Vec::with_capacity(16);
        // The `order` of the item that the path goes through. An item can be in elements without
        // a box, which then have to be sorted by its order.
        let mut order = 0;
        while let Some(parent) = node.parent_node() {
            let is_contents = |display: Display| display.inside() == DisplayInside::Contents;
            if !node.display_style().is_some_and(is_contents) {
                order = node.order();
            }
            let container = std::iter::successors(Some(parent), |node| node.parent_node())
                .find_map(|node| node.display_style().filter(|&d| !is_contents(d)));
            let is_item = container.is_some_and(|display| {
                matches!(
                    display.inside(),
                    DisplayInside::Flex | DisplayInside::Grid | DisplayInside::GridLanes
                )
            });
            // `::before` comes before all children, and `::after` after them.
            let index = if parent.before() == Some(node.id) {
                0
            } else {
                node.child_index().map_or(usize::MAX, |index| index + 1)
            };
            path.push((if is_item { order } else { 0 }, index));
            node = parent;
        }
        path.reverse();
        path
    }

    /// The innermost positioned row or row group of `table` that a cell of it is in, or that an
    /// out-of-flow box laid out by it is in
    fn positioned_part_around(&self, table: NodeId, child: NodeId) -> Option<NodeId> {
        let child = &self.nodes[child];
        let is_positioned = |part: &&Node| part.position() != Position::Static;
        if !child.is_out_of_flow() {
            return child.row_and_group().find(is_positioned).map(|p| p.id);
        }
        let position = stylo_taffy::convert::position(child.position());
        let part = &self.nodes[self.containing_table_part(table, child.id, position)?];
        std::iter::once(part)
            .chain(part.parts_around())
            .find(is_positioned)
            .map(|part| part.id)
    }

    /// Keep the lists of a box up to date that is in none itself, as it is not painted.
    fn build_unpainted(&mut self, child_id: NodeId) {
        let is_sc_root = self.nodes[child_id].is_stacking_context_root(false);
        let mut entries = ThinVec::new();
        self.build_paint_tree_impl(child_id, (!is_sc_root).then_some(&mut entries));
    }

    /// Visit a child of a table for the positioned row or row group that it is in, which has no
    /// box that could hold the lists of its content.
    fn build_in_positioned_part(
        &mut self,
        child_id: NodeId,
        part: NodeId,
        parts: &mut PositionedParts,
    ) {
        let lists = parts.lists_of(part);
        let is_sc_root = self.nodes[child_id].is_stacking_context_root(false);
        self.build_paint_tree_impl(child_id, (!is_sc_root).then_some(&mut lists.lifted));
        let child = &self.nodes[child_id];
        let is_positioned = child.is_positioned();
        let z_index = if is_positioned { child.z_index() } else { 0 };
        let entry = HoistedPaintChild::new(child_id, z_index);
        if is_sc_root || is_positioned {
            lists.lifted.push(entry);
        } else {
            lists.cells.push(entry);
        }
    }

    /// Put the content of the positioned rows and row groups of a table in painting order (CSS 2.1
    /// Appendix E). That of a stacking context gets its `z-index` and its place in the tree.
    fn paint_order_of_parts(&self, mut parts: PositionedParts) -> Vec<HoistedPaintChild> {
        let mut result = Vec::new();
        let group_of = |part: NodeId| {
            let mut around = self.nodes[part].parts_around();
            around.find(|part| part.position() != Position::Static)
        };
        for &part in &parts.order.clone() {
            if let Some(group) = group_of(part) {
                parts.lists_of(group.id);
            }
        }
        // Rows first, as their boxes go into the lists of their group.
        let order = std::mem::take(&mut parts.order);
        let (rows, groups): (Vec<_>, Vec<_>) = order
            .into_iter()
            .partition(|&part| group_of(part).is_some());
        for part in rows.into_iter().chain(groups) {
            let Some(lists) = parts.lists.remove(&part) else {
                continue;
            };
            let PartLists { cells, mut lifted } = lists;
            lifted.sort_by_cached_key(|e| self.paint_tree_path(e.place));
            let z_index = self.nodes[part].stacking_z_index();
            let below = if z_index.is_some() {
                lifted.sort_by_key(|e| e.z_index);
                lifted.partition_point(|e| e.z_index < 0)
            } else {
                0
            };
            let mut above = lifted.split_off(below);
            let mut painted = lifted;
            painted.extend(cells.into_iter().map(|cell| HoistedPaintChild {
                place: part,
                ..cell
            }));
            painted.append(&mut above);
            if let Some(z_index) = z_index {
                for entry in &mut painted {
                    (entry.z_index, entry.place) = (z_index, part);
                }
            }
            match group_of(part) {
                Some(group) => parts.lists_of(group.id).lifted.append(&mut painted),
                None => result.extend(painted),
            }
        }
        result
    }

    /// The layout child of `node_id` whose subtree contains `id`, following
    /// `layout_parent`.
    fn layout_child_containing(&self, node_id: NodeId, id: NodeId) -> Option<NodeId> {
        let mut current = id;
        loop {
            let parent = self.nodes.get(current)?.layout_parent.get()?;
            if parent == node_id {
                return Some(current);
            }
            current = parent;
        }
    }

    /// Visit an out-of-flow box hoisted to its containing block past its
    /// layout parent and place it in the paint lists: z-indexed boxes go to
    /// the enclosing stacking context like any other z-indexed positioned
    /// child, the rest join `paint_children` at the same paint level as other
    /// positioned boxes (the caller's stable sort keeps tree order).
    fn attach_hoisted_past_parent(
        &mut self,
        child_id: NodeId,
        is_flex_or_grid: bool,
        is_layer_root: bool,
        entries: &mut ThinVec<HoistedPaintChild>,
    ) {
        self.build_paint_tree_impl(
            child_id,
            match self.nodes[child_id].is_stacking_context_root(false) {
                true => None,
                false => Some(entries),
            },
        );

        let node = &self.nodes[child_id];
        let z_index = node.z_index();
        let mut child = HoistedPaintChild::new(child_id, z_index);
        if node.position() == Position::Fixed && node.clips_around_fixed().next().is_some() {
            child.clip = Some(Box::new(HoistedChildClip {
                clipped_by: child_id,
                rect: Cell::new((0, UNCLIPPED)),
            }));
        }
        // A static table owns the boxes that its positioned rows contain.
        if z_index != 0 || !is_layer_root {
            entries.push(child);
        } else {
            let paint_order = node_to_paint_order(node, is_flex_or_grid);
            self.scratch.keyed_children.push((paint_order, child));
        }
    }
}

/// What the positioned rows and row groups of a table contain
#[derive(Default)]
struct PositionedParts {
    lists: HashMap<NodeId, PartLists>,
    /// The rows and row groups in the order in which they were found
    order: Vec<NodeId>,
}

#[derive(Default)]
struct PartLists {
    /// Static cells, which are painted first
    cells: ThinVec<HoistedPaintChild>,
    /// Boxes with a stacking level of their own
    lifted: ThinVec<HoistedPaintChild>,
}

impl PositionedParts {
    fn lists_of(&mut self, part: NodeId) -> &mut PartLists {
        self.lists.entry(part).or_insert_with(|| {
            self.order.push(part);
            PartLists::default()
        })
    }
}

impl Node {
    /// Whether this node paints its positioned descendants itself (CSS 2.1
    /// Appendix E step 8) rather than leaving them to an ancestor: positioned
    /// boxes, and boxes that clip their contents. Stacking-context roots are
    /// handled by the caller.
    fn is_paint_layer_root(&self) -> bool {
        let Some(style) = self.primary_styles() else {
            return true;
        };
        let clipped = self.clipped_axes();
        style.clone_position() != Position::Static || clipped.x || clipped.y
    }

    /// The boxes around this fixed box, up to its containing block, whose `clip` property applies. It
    /// clips all descendants, as opposed to `overflow`.
    fn clips_around_fixed(&self) -> impl Iterator<Item = &Node> {
        let containing_block = self.containing_block();
        let parent = |node: &Node| node.layout_parent.get();
        std::iter::successors(parent(self), move |id| parent(self.tree().get(*id)?))
            .take_while(move |id| Some(*id) != containing_block)
            .filter_map(|id| self.tree().get(id))
            .filter(|node| node.css_clip_rect().is_some())
    }

    fn is_positioned(&self) -> bool {
        self.is_in_flow_positioned() || self.is_out_of_flow()
    }

    /// Whether this is a `position: relative` or `sticky` box.
    fn is_in_flow_positioned(&self) -> bool {
        self.primary_styles().is_some_and(|style| {
            matches!(
                style.clone_position(),
                Position::Relative | Position::Sticky
            )
        })
    }

    /// The offset from the border box of `painter_id` at which this node is
    /// painted, excluding its own `final_layout().location`, when it is in the
    /// paint list of `painter_id` without being laid out relative to it (a
    /// positioned box lifted past static ancestors).
    pub fn lifted_paint_offset(&self, painter_id: NodeId) -> Option<Point<f32>> {
        match self.containing_block() {
            Some(id) if id == painter_id => None,
            None => None,
            Some(_) => Some(hoisted_child_position(self.tree(), painter_id, self.id)),
        }
    }
}

#[inline(always)]
fn position_to_order(pos: Position) -> i32 {
    match pos {
        Position::Static => 0,
        // All positioned descendants with z-index: auto share one paint
        // level (CSS 2.1 Appendix E step 8); the stable sort keeps them in
        // tree order among themselves, above in-flow content and floats.
        Position::Relative | Position::Sticky | Position::Absolute | Position::Fixed => 2,
    }
}
#[inline(always)]
fn float_to_order(pos: Float) -> i32 {
    match pos {
        Float::None => 0,
        _ => 1,
    }
}

/// Paint sort key: (paint level, order-modified position). Positioned
/// (z-index: auto) descendants paint above in-flow content (CSS 2.1
/// Appendix E step 8); within a level the stable sort preserves
/// (order-modified) document order.
#[inline(always)]
fn node_to_paint_order(node: &Node, is_flex_or_grid: bool) -> (i32, i32) {
    let Some(style) = node.primary_styles() else {
        return (0, 0);
    };
    let position = style.clone_position();
    if is_flex_or_grid {
        match position {
            Position::Static => (0, style.clone_order()),
            Position::Relative | Position::Sticky => (2, style.clone_order()),
            // Out-of-flow children are not flex/grid items: `order` does
            // not apply; tree order does.
            Position::Absolute | Position::Fixed => (2, 0),
        }
    } else {
        (
            position_to_order(position) + float_to_order(style.clone_float()),
            0,
        )
    }
}
