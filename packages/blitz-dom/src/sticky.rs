//! `position: sticky`.
//!
//! A sticky box is laid out as if it were `position: relative`; then, once
//! layout and scroll positions are known, it is shifted so that it stays
//! within the inset rectangle of its nearest scrolling ancestor's scrollport,
//! without ever leaving its containing block (its parent's content box).
//!
//! Two phases, so that scrolling is cheap:
//! - after layout ([`BaseDocument::update_sticky_offsets`]): for every
//!   registered sticky box, everything that does not depend on scroll
//!   positions — the scroll container, the box's in-flow rect and margins,
//!   the containing-block rect, the resolved insets, the overconstraint
//!   winners — is computed once into a [`StickyConstraints`];
//! - on every scroll write ([`BaseDocument::refresh_sticky_offsets`]):
//!   a few clamps per affected box ([`axis_offset`]) using the current
//!   scroll offsets. No tree walk, no style access.
//!
//! The list of sticky boxes is maintained by the damage pass
//! ([`BaseDocument::note_sticky`], for every restyled or (re)inserted node),
//! kept sorted by depth so an outer sticky box is always resolved before a
//! nested one. Entries are retired on detach, before a node can be freed.
//!
//! The shift is stored in [`LayoutData::sticky_offset`] and applied by
//! painting, hit testing and CSSOM geometry. Covered: both axes, percentages
//! against the scrollport, the margin box kept inside the containing block,
//! nested sticky boxes, overconstrained insets resolved by writing mode and
//! direction of the containing block, transforms (the shift is applied before
//! the box's own transform), table parts (a sticky cell is constrained by the
//! table; a sticky row/row group is measured from its cells and its shift
//! handed down to them), and viewport-fixed coordinate spaces.
//!
//! [`LayoutData::sticky_offset`]: crate::node::LayoutData::sticky_offset

use blitz_traits::node_id::NodeId;
use std::collections::HashMap;
use style::computed_values::direction::T as Direction;
use style::computed_values::position::T as Position;
use style::logical_geometry::WritingModeProperty as WritingMode;
use style::values::computed::LengthPercentage;
use style::values::computed::Overflow;
use style::values::computed::length::CSSPixelLength;
use style::values::generics::position::Inset as GenericInset;

use crate::BaseDocument;
use crate::node::NodeFlags;
use crate::scrolling::ScrollTarget;

/// A rectangle in the coordinate space of some ancestor's border box.
#[derive(Clone, Copy, Debug)]
struct Rect {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

fn resolve_inset<P>(val: &GenericInset<P, LengthPercentage>, basis: f32) -> Option<f32> {
    match val {
        GenericInset::LengthPercentage(lp) => Some(lp.resolve(CSSPixelLength::new(basis)).px()),
        _ => None,
    }
}

fn scrolls(overflow: Overflow) -> bool {
    !matches!(overflow, Overflow::Visible | Overflow::Clip)
}

/// Everything about one sticky box that does not depend on scroll positions.
#[derive(Clone, Debug)]
pub struct StickyConstraints {
    /// Nearest scroll container; `None` = the viewport.
    container: Option<NodeId>,
    viewport_fixed: bool,
    /// Nearest sticky moving this box and its containing block respectively.
    sticky_ancestor: Option<NodeId>,
    cb_sticky_ancestor: Option<NodeId>,
    /// In-flow border-box position and size in the container's space.
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    margin: taffy::Rect<f32>,
    /// Containing block (content box), same space.
    cb: Rect,
    /// Resolved insets (against the scrollport size).
    top: Option<f32>,
    bottom: Option<f32>,
    left: Option<f32>,
    right: Option<f32>,
    start_wins_x: bool,
    start_wins_y: bool,
    /// A sticky row / row group: hand the shift down to the cells.
    shift_targets: Vec<NodeId>,
    inline_root: Option<NodeId>,
}

/// Registry entry: depth keeps outer boxes before nested ones.
#[derive(Clone, Debug)]
pub struct StickyEntry {
    depth: u32,
    constraints: Option<StickyConstraints>,
    /// Including ancestors, so nested boxes take constant time per scroll.
    total: (f32, f32),
}

impl BaseDocument {
    /// The damage pass registers restyled and reinserted nodes without a tree walk.
    pub(crate) fn note_sticky(&mut self, id: NodeId, sticky: bool) {
        if self.nodes[id].flags.contains(NodeFlags::IS_STICKY) == sticky {
            return;
        }
        self.nodes[id].flags.set(NodeFlags::IS_STICKY, sticky);
        if sticky {
            self.sticky_nodes.insert(
                id,
                StickyEntry {
                    depth: 0,
                    constraints: None,
                    total: (0., 0.),
                },
            );
        } else if let Some(entry) = self.sticky_nodes.remove(&id)
            && let Some(c) = entry.constraints
        {
            self.clear_sticky_offset(id, &c);
            if let Some(group) = self.sticky_by_scroller.get_mut(&c.container) {
                group.retain(|&other| other != id);
                if group.is_empty() {
                    self.sticky_by_scroller.remove(&c.container);
                }
            }
        }
    }

    /// A scroller, inline root or cell may disappear before the next layout.
    pub(crate) fn forget_sticky(&mut self, id: NodeId) {
        // The mutator visits DOM children, but not generated content.
        for pseudo in [self.nodes[id].before(), self.nodes[id].after()]
            .into_iter()
            .flatten()
        {
            if self.nodes.contains_key(pseudo) {
                self.note_sticky(pseudo, false);
            }
        }
        self.note_sticky(id, false);
        if !self.nodes[id].flags.contains(NodeFlags::STICKY_DEPENDENCY) {
            return;
        }
        self.nodes[id].flags.remove(NodeFlags::STICKY_DEPENDENCY);
        self.sticky_by_scroller.remove(&Some(id));
        let mut entries = std::mem::take(&mut self.sticky_nodes);
        for (&other, entry) in &mut entries {
            let Some(c) = &mut entry.constraints else {
                continue;
            };
            if c.container == Some(id)
                || c.inline_root == Some(id)
                || c.sticky_ancestor == Some(id)
                || c.cb_sticky_ancestor == Some(id)
            {
                self.clear_sticky_offset(other, c);
                if let Some(group) = self.sticky_by_scroller.get_mut(&c.container) {
                    group.retain(|&node| node != other);
                }
                entry.constraints = None;
            } else {
                c.shift_targets.retain(|&target| target != id);
            }
        }
        self.sticky_nodes = entries;
        if let Some(data) = self.nodes[id].try_layout_data_mut() {
            data.sticky_source = None;
        }
    }

    /// Recompute constraints after layout, then apply current scroll positions.
    pub fn update_sticky_offsets(&mut self) {
        if self.sticky_nodes.is_empty() {
            return;
        }
        let viewport_size = self.sticky_viewport_size();
        let mut entries = std::mem::take(&mut self.sticky_nodes);
        for (&id, entry) in &entries {
            if let Some(c) = &entry.constraints {
                self.clear_sticky_offset(id, c);
            }
        }
        let mut groups = std::mem::take(&mut self.sticky_by_scroller);
        groups.clear();
        let mut boxes_in_tables = HashMap::new();
        entries.retain(|&id, entry| {
            let n = &mut self.nodes[id];
            if !n.has_boxes() || n.position() != Position::Sticky {
                n.flags.remove(NodeFlags::IS_STICKY);
                return false;
            }
            entry.depth = 0;
            let mut parent = n.parent;
            while let Some(p) = parent {
                entry.depth += 1;
                parent = self.nodes[p].parent;
            }
            entry.constraints =
                self.constraints_for(id, self.root_node_id, viewport_size, &mut boxes_in_tables);
            if let Some(c) = &entry.constraints {
                groups.entry(c.container).or_default().push(id);
                for dependency in [
                    c.container,
                    c.inline_root,
                    c.sticky_ancestor,
                    c.cb_sticky_ancestor,
                ]
                .into_iter()
                .flatten()
                .chain(c.shift_targets.iter().copied())
                {
                    self.nodes[dependency]
                        .flags
                        .insert(NodeFlags::STICKY_DEPENDENCY);
                }
                if let Some(root) = c.inline_root {
                    self.nodes[root].flags.insert(NodeFlags::HAS_STICKY_INLINES);
                }
            }
            true
        });
        self.sticky_nodes = entries;
        for group in groups.values_mut() {
            group.sort_by_key(|id| self.sticky_nodes[id].depth);
            // Outer first, so a cell shared by a row and its group ends up
            // referring to the row. Scroll writes never visit these targets.
            for &id in group.iter() {
                let c = self.sticky_nodes[&id].constraints.as_ref().unwrap();
                for &target in &c.shift_targets {
                    self.nodes[target].layout_data_mut().sticky_source = Some(id);
                }
            }
            self.apply_sticky_offsets(group);
        }
        self.sticky_by_scroller = groups;
    }

    fn sticky_viewport_size(&self) -> (f32, f32) {
        let viewport = self.viewport();
        let scale = viewport.scale_f64() as f32;
        (
            viewport.window_size.0 as f32 / scale,
            viewport.window_size.1 as f32 / scale,
        )
    }

    pub(crate) fn sticky_resolved_insets(&self, id: NodeId) -> Option<taffy::Rect<Option<f32>>> {
        let c = self.sticky_nodes.get(&id)?.constraints.as_ref()?;
        Some(taffy::Rect {
            left: c.left,
            right: c.right,
            top: c.top,
            bottom: c.bottom,
        })
    }

    /// Scroll writes are synchronous. No paint-time sweep is needed.
    pub(crate) fn refresh_sticky_offsets(&mut self, container: Option<NodeId>) {
        if self.sticky_by_scroller.is_empty() {
            return;
        }
        let groups = std::mem::take(&mut self.sticky_by_scroller);
        if let Some(group) = groups.get(&container) {
            self.apply_sticky_offsets(group);
        }
        self.sticky_by_scroller = groups;
    }

    fn apply_sticky_offsets(&mut self, group: &[NodeId]) {
        let viewport_size = self.sticky_viewport_size();
        let vs = self.viewport_scroll();
        let viewport_scroll = (vs.x as f32, vs.y as f32);
        for id in group {
            let Some(c) = &self.sticky_nodes[id].constraints else {
                continue;
            };
            let (dx, dy) = self.ancestor_shift(c.sticky_ancestor);
            let (cb_dx, cb_dy) = self.ancestor_shift(c.cb_sticky_ancestor);
            let (x, y) =
                self.shift_for(c, viewport_size, viewport_scroll, (dx, dy), (cb_dx, cb_dy));
            let data = self.nodes[*id].layout_data_mut();
            data.sticky_offset = crate::Point { x, y };
            // The containing block's shift is already applied by normal painting.
            data.flattened_sticky_offset = crate::Point {
                x: x + dx - cb_dx,
                y: y + dy - cb_dy,
            };
            self.sticky_nodes.get_mut(id).unwrap().total = (x + dx, y + dy);
        }
    }

    fn ancestor_shift(&self, id: Option<NodeId>) -> (f32, f32) {
        id.and_then(|id| self.sticky_nodes.get(&id))
            .map_or((0., 0.), |e| e.total)
    }

    fn clear_sticky_offset(&mut self, id: NodeId, c: &StickyConstraints) {
        if let Some(data) = self.nodes[id].try_layout_data_mut() {
            data.sticky_offset = crate::Point { x: 0., y: 0. };
            data.flattened_sticky_offset = crate::Point { x: 0., y: 0. };
        }
        if let Some(root) = c.inline_root {
            self.nodes[root].flags.remove(NodeFlags::HAS_STICKY_INLINES);
        }
        for target in &c.shift_targets {
            if let Some(data) = self.nodes[*target].try_layout_data_mut() {
                data.sticky_source = None;
            }
        }
    }

    /// The shift of a row or row group, which have no layout box of their own, by its own sticky
    /// position and by that of the row group around it
    pub(crate) fn sticky_shift_of_table_part(&self, id: NodeId) -> crate::Point<f32> {
        std::iter::successors(Some(&self.nodes[id]), |node| node.parent_node())
            .take_while(|node| node.is_boxless_table_part() || !node.has_boxes())
            .find(|node| node.flags.contains(NodeFlags::IS_STICKY))
            .map_or(crate::Point { x: 0., y: 0. }, |node| {
                node.layout_data().flattened_sticky_offset
            })
    }

    /// The out-of-flow boxes that each row and row group of `table` carries along: those whose
    /// containing block is in it, or is the part itself. Their layout is that of children of the
    /// table.
    fn hoisted_boxes_of_parts(&self, table: NodeId) -> BoxesOfParts {
        let mut boxes = BoxesOfParts::new();
        for &id in self.nodes[table].hoisted_children.borrow().iter() {
            let Some(node) = self.nodes.get(id) else {
                continue;
            };
            let position = stylo_taffy::convert::position(node.position());
            if let Some(part) = self.containing_table_part(table, id, position) {
                boxes.entry(part).or_default().push(id);
                for around in self.nodes[part].parts_around() {
                    boxes.entry(around.id).or_default().push(id);
                }
            }
        }
        boxes
    }

    /// The layout-invariant part: where the box and its containing block sit
    /// relative to the scroll container, and what the insets resolve to.
    fn constraints_for(
        &self,
        id: NodeId,
        root: NodeId,
        viewport_size: (f32, f32),
        boxes_in_tables: &mut HashMap<NodeId, BoxesOfParts>,
    ) -> Option<StickyConstraints> {
        let node = &self.nodes[id];
        let styles = node.primary_styles()?;
        let parent_id = node.parent?;
        let layout = node.final_layout();
        let boxless = node.is_boxless_table_part();
        let mut shift_targets = Vec::new();
        let inline_root = if node.is_non_atomic_inline() {
            Some(node.inline_root_ancestor()?)
        } else {
            None
        };
        let is_split = node.is_split_inline();
        let (own_x, own_y, width, height, margin) = if inline_root.is_some() || is_split {
            let rect = node.inline_bounds(false)?;
            // Blocks that split the box are in its layout box, which moves as a whole
            let origin = if inline_root.is_some() {
                self.inline_shift_targets(id, &mut shift_targets);
                taffy::Point::ZERO
            } else {
                layout.location
            };
            (
                origin.x + rect.left,
                origin.y + rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                taffy::Rect::zero(),
            )
        } else if !boxless {
            (
                layout.location.x,
                layout.location.y,
                layout.size.width,
                layout.size.height,
                layout.margin,
            )
        } else {
            let (x0, y0, x1, y1) = self.cells_extent(id, &mut shift_targets)?;
            let table = self.nodes[*shift_targets.first()?].layout_parent.get()?;
            let boxes = boxes_in_tables
                .entry(table)
                .or_insert_with(|| self.hoisted_boxes_of_parts(table));
            shift_targets.extend(boxes.get(&id).into_iter().flatten());
            (x0, y0, x1 - x0, y1 - y0, taffy::Rect::zero())
        };

        // Walk up the *layout* parent chain (locations are relative to it: an
        // inline-level box's layout parent is the inline root, not its span)
        // to the nearest scroll container, noting sticky
        // ancestors on the way; positions stay in-flow here — the ancestors'
        // shifts are applied at refresh time.
        let mut x = own_x;
        let mut y = own_y;
        let mut container: Option<NodeId> = None;
        let mut viewport_fixed = false;
        let mut sticky_ancestors = Vec::new();
        let mut child = id;
        let mut cur = self.layout_ancestor(id);
        while let Some(a) = cur {
            self.skipped_sticky_ancestors(child, a, &mut sticky_ancestors);
            if a == root {
                break;
            }
            let anc = self.nodes.get(a)?;
            if let Some(s) = anc.primary_styles() {
                let position = s.get_box().position;
                let overflow = anc.used_overflow();
                if (scrolls(overflow.x) || scrolls(overflow.y))
                    && !anc.is_boxless_table_part()
                    && !anc.is_non_atomic_inline()
                    && !anc.is_split_inline()
                    && self.canonical_scroll_target(ScrollTarget::Node(a)) != ScrollTarget::Viewport
                {
                    container = Some(a);
                    break;
                }
                if anc.is_fixed_to_viewport() {
                    viewport_fixed = true;
                }
                if position == Position::Sticky {
                    sticky_ancestors.push(a);
                }
            }
            let l = anc.final_layout();
            x += l.location.x;
            y += l.location.y;
            child = a;
            cur = self.layout_ancestor(a);
        }
        // The scrollport is the padding box, excluding scrollbar gutters.
        let (port_w, port_h) = match container {
            Some(c) => (self.nodes[c].client_width(), self.nodes[c].client_height()),
            None => viewport_size,
        };

        // Containing block: the content box of the nearest layout ancestor
        // that has a box (for a cell in a row: the table).
        let mut cb_id = self.layout_ancestor(id).unwrap_or(parent_id);
        let mut parent_x = x - own_x;
        let mut parent_y = y - own_y;
        while cb_id != root
            && (self.nodes.get(cb_id)?.is_boxless_table_part()
                || self.nodes.get(cb_id)?.is_non_atomic_inline()
                || self.nodes.get(cb_id)?.is_split_inline())
        {
            let Some(up) = self.layout_ancestor(cb_id) else {
                break;
            };
            let l = self.nodes[cb_id].final_layout();
            parent_x -= l.location.x;
            parent_y -= l.location.y;
            cb_id = up;
        }
        let parent = self.nodes.get(cb_id)?;
        let mut cb_sticky_ancestor = None;
        let mut cur = Some(cb_id);
        while let Some(a) = cur {
            if sticky_ancestors.contains(&a) {
                cb_sticky_ancestor = Some(a);
                break;
            }
            cur = self.nodes[a].parent;
        }
        let pl = parent.final_layout();
        let mut cb = Rect {
            x0: parent_x + pl.border.left + pl.padding.left,
            y0: parent_y + pl.border.top + pl.padding.top,
            x1: parent_x + pl.size.width - pl.border.right - pl.padding.right,
            y1: parent_y + pl.size.height - pl.border.bottom - pl.padding.bottom,
        };
        if container == Some(cb_id)
            || (container.is_none()
                && self.canonical_scroll_target(ScrollTarget::Node(cb_id))
                    == ScrollTarget::Viewport)
        {
            // Scrolling overflow extends towards the start edge in RTL.
            let (min, max) = parent.scroll_range();
            cb.x0 += min.x as f32;
            cb.y0 += min.y as f32;
            cb.x1 += max.x as f32 - pl.scrollbar_size.width;
            cb.y1 += max.y as f32 - pl.scrollbar_size.height;
        }

        let pos = styles.get_position();
        let (writing_mode, direction) = match parent.primary_styles() {
            Some(s) => (
                s.get_inherited_box().writing_mode,
                s.get_inherited_box().direction,
            ),
            None => (
                styles.get_inherited_box().writing_mode,
                styles.get_inherited_box().direction,
            ),
        };
        let (start_wins_x, start_wins_y) = overconstraint_winners(writing_mode, direction);
        Some(StickyConstraints {
            container,
            viewport_fixed,
            sticky_ancestor: sticky_ancestors.first().copied(),
            cb_sticky_ancestor,
            x,
            y,
            width,
            height,
            margin,
            cb,
            top: resolve_inset(&pos.top, port_h),
            bottom: resolve_inset(&pos.bottom, port_h),
            left: resolve_inset(&pos.left, port_w),
            right: resolve_inset(&pos.right, port_w),
            start_wins_x,
            start_wins_y,
            shift_targets,
            inline_root: inline_root.map(|node| node.id),
        })
    }

    /// The node whose coordinate space `final_layout().location` is relative
    /// to: the containing block (the out-of-flow containing block for a box
    /// hoisted by Taffy, otherwise the layout parent), falling back to the
    /// DOM parent for nodes that are not in the layout tree (boxless table
    /// parts).
    pub(crate) fn layout_ancestor(&self, id: NodeId) -> Option<NodeId> {
        let node = self.nodes.get(id)?;
        // A table that has no element is not among the DOM ancestors.
        let anonymous_table = || {
            let table = self.table_of_part(id).filter(|table| table.is_anonymous());
            table.map(|table| table.id)
        };
        (node.containing_block())
            .or_else(|| anonymous_table().filter(|_| node.is_boxless_table_part()))
            .or(node.parent)
    }

    fn skipped_sticky_ancestors(&self, id: NodeId, parent: NodeId, ancestors: &mut Vec<NodeId>) {
        let mut cur = self.nodes[id].parent;
        while let Some(a) = cur {
            let node = &self.nodes[a];
            if a == parent || !(node.is_boxless_table_part() || node.is_non_atomic_inline()) {
                break;
            }
            if node.flags.contains(crate::node::NodeFlags::IS_STICKY) {
                ancestors.push(a);
            }
            cur = node.parent;
        }
    }

    fn inline_shift_targets(&self, id: NodeId, targets: &mut Vec<NodeId>) {
        let mut stack = vec![id];
        while let Some(parent) = stack.pop() {
            let node = &self.nodes[parent];
            for child in node
                .children
                .iter()
                .copied()
                .chain(node.before())
                .chain(node.after())
            {
                let node = &self.nodes[child];
                if node.element_data().is_none() || !node.has_boxes() || node.is_out_of_flow() {
                    continue;
                }
                targets.push(child);
                if node.is_non_atomic_inline() {
                    stack.push(child);
                }
            }
        }
    }

    /// The scroll-dependent part: the shift for the current scroll offsets.
    fn shift_for(
        &self,
        c: &StickyConstraints,
        viewport_size: (f32, f32),
        viewport_scroll: (f32, f32),
        (dx, dy): (f32, f32),
        (cb_dx, cb_dy): (f32, f32),
    ) -> (f32, f32) {
        let viewport_scroll = if c.viewport_fixed {
            (0.0, 0.0)
        } else {
            viewport_scroll
        };
        // Ancestors' shifts (already resolved, outer first) move the in-flow
        // position and the containing block alike.

        let scrollport = match c.container {
            Some(id) => scrollport_of(&self.nodes[id]),
            None => Rect {
                x0: viewport_scroll.0,
                y0: viewport_scroll.1,
                x1: viewport_scroll.0 + viewport_size.0,
                y1: viewport_scroll.1 + viewport_size.1,
            },
        };
        let cb = Rect {
            x0: c.cb.x0 + cb_dx,
            y0: c.cb.y0 + cb_dy,
            x1: c.cb.x1 + cb_dx,
            y1: c.cb.y1 + cb_dy,
        };
        (
            axis_offset(
                Axis {
                    pos: c.x + dx,
                    size: c.width,
                    margin_start: c.margin.left,
                    margin_end: c.margin.right,
                    start_inset: c.left,
                    end_inset: c.right,
                    start_wins: c.start_wins_x,
                },
                scrollport.x0,
                scrollport.x1,
                cb.x0,
                cb.x1,
            ),
            axis_offset(
                Axis {
                    pos: c.y + dy,
                    size: c.height,
                    margin_start: c.margin.top,
                    margin_end: c.margin.bottom,
                    start_inset: c.top,
                    end_inset: c.bottom,
                    start_wins: c.start_wins_y,
                },
                scrollport.y0,
                scrollport.y1,
                cb.y0,
                cb.y1,
            ),
        )
    }

    /// Border-box extent (x0, y0, x1, y1) of the cells under a boxless table
    /// part, in its table's coordinate space.
    fn cells_extent(&self, id: NodeId, cells: &mut Vec<NodeId>) -> Option<(f32, f32, f32, f32)> {
        let mut extent: Option<(f32, f32, f32, f32)> = None;
        let mut stack: Vec<NodeId> = self.nodes[id].children.iter().copied().collect();
        while let Some(c) = stack.pop() {
            let node = &self.nodes[c];
            if node.element_data().is_none() || !node.has_boxes() || node.is_out_of_flow() {
                continue;
            }
            if !node.is_boxless_table_part() {
                cells.push(c);
                let l = node.final_layout();
                // The place of the row does not depend on where its cells are moved to.
                let (own, row) = self.cell_in_part(node, id).unwrap_or_default();
                let size = row.map_or(l.size, |row| l.size.f32_min(row));
                let (x0, y0) = (l.location.x - own.x, l.location.y - own.y);
                let (x1, y1) = (x0 + size.width, y0 + size.height);
                extent = Some(match extent {
                    None => (x0, y0, x1, y1),
                    Some(e) => (e.0.min(x0), e.1.min(y0), e.2.max(x1), e.3.max(y1)),
                });
            } else {
                stack.extend(node.children.iter().copied());
            }
        }
        extent
    }
}

/// Out-of-flow boxes by the table row or row group that they move with
type BoxesOfParts = HashMap<NodeId, Vec<NodeId>>;

/// Padding box in the scroll container's unscrolled coordinates.
fn scrollport_of(node: &crate::node::Node) -> Rect {
    let l = node.final_layout();
    let so = node.scroll_offset();
    let inset = node.scrollport_inset();
    let x0 = inset.left + so.x as f32;
    let y0 = inset.top + so.y as f32;
    Rect {
        x0,
        y0,
        x1: x0 + l.size.width - inset.horizontal_axis_sum() - l.scrollbar_size.width,
        y1: y0 + l.size.height - inset.vertical_axis_sum() - l.scrollbar_size.height,
    }
}

/// Which inset wins when both are given and cannot both be honoured: the
/// block-start and inline-start insets, per writing mode and direction.
/// Returns (`left` wins on x, `top` wins on y).
fn overconstraint_winners(writing_mode: WritingMode, direction: Direction) -> (bool, bool) {
    let ltr = direction == Direction::Ltr;
    match writing_mode {
        WritingMode::HorizontalTb => (ltr, true),
        // Vertical: the block axis is horizontal (block-start = right for *-rl),
        // the inline axis is vertical (inline-start = top when ltr).
        WritingMode::VerticalRl => (false, ltr),
        WritingMode::VerticalLr => (true, ltr),
        // `sideways-*` only exists in Gecko builds of Stylo; treat any other
        // mode like its vertical counterpart.
        #[allow(unreachable_patterns)]
        _ => (false, ltr),
    }
}

/// One axis of the sticky computation.
#[derive(Clone, Copy, Debug)]
struct Axis {
    /// Border-box start position of the box in the scroller's space.
    pos: f32,
    /// Border-box size on this axis.
    size: f32,
    margin_start: f32,
    margin_end: f32,
    start_inset: Option<f32>,
    end_inset: Option<f32>,
    /// When both insets are given and conflict, honour the start one.
    start_wins: bool,
}

/// Positions the box inside the inset edges of the scrollport, then keeps its
/// margin box inside its containing block. Returns the shift to apply.
///
/// The logical end inset is reduced until the sticky view rectangle can fit
/// the border box. Auto insets size the rectangle but do not shift the box.
fn axis_offset(a: Axis, port_start: f32, port_end: f32, cb_start: f32, cb_end: f32) -> f32 {
    let mut start_inset = a.start_inset.unwrap_or(0.0);
    let mut end_inset = a.end_inset.unwrap_or(0.0);
    let deficit = (a.size - (port_end - port_start - start_inset - end_inset)).max(0.0);
    if a.start_wins {
        end_inset -= deficit;
    } else {
        start_inset -= deficit;
    }
    let mut position = a.pos;
    let apply_start = |position: &mut f32| {
        if a.start_inset.is_some() {
            let limit = port_start + start_inset;
            if *position < limit {
                *position = limit;
            }
        }
    };
    let apply_end = |position: &mut f32| {
        if a.end_inset.is_some() {
            let limit = port_end - end_inset - a.size;
            if *position > limit {
                *position = limit;
            }
        }
    };
    if a.start_wins {
        apply_end(&mut position);
        apply_start(&mut position);
    } else {
        apply_start(&mut position);
        apply_end(&mut position);
    }

    // Never leave the containing block (margin box), and never move a box that
    // would only be moved by the containing-block clamp itself.
    let min = cb_start + a.margin_start;
    let max = cb_end - a.margin_end - a.size;
    if position > a.pos {
        position = position.min(max.max(a.pos));
    } else if position < a.pos {
        position = position.max(min.min(a.pos));
    }
    position - a.pos
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_retires_unstyled_boxes_and_directly_freed_nodes() {
        let mut doc = BaseDocument::new(Default::default());
        let id = doc
            .mutate()
            .create_element(crate::qual_name!("div"), vec![]);
        doc.note_sticky(id, true);
        doc.discard_layout_box(id);
        assert!(!doc.sticky_nodes.contains_key(&id));
        doc.note_sticky(id, true);
        doc.remove_node_from_tree(id);
        assert!(!doc.sticky_nodes.contains_key(&id));
    }

    #[test]
    fn registry_drops_references_to_a_freed_scrollport() {
        use crate::{Attribute, qual_name};
        let mut doc = BaseDocument::new(Default::default());
        let root = doc.root_node_id;
        let style = |value: &str| Attribute {
            name: qual_name!("style"),
            value: value.into(),
        };
        let mut m = doc.mutate();
        let html = m.create_element(qual_name!("html", html), vec![]);
        let port = m.create_element(
            qual_name!("div", html),
            vec![style("height:100px;overflow:auto")],
        );
        let child = m.create_element(
            qual_name!("div", html),
            vec![style("position:sticky;top:10px;height:20px")],
        );
        m.append_children(port, &[child]);
        m.append_children(html, &[port]);
        m.append_children(root, &[html]);
        drop(m);
        doc.resolve_at_time_origin();
        assert_eq!(doc.sticky_by_scroller[&Some(port)], [child]);
        // The slab can release a parent before releasing its children.
        doc.remove_node_from_tree(port);
        assert!(!doc.sticky_by_scroller.contains_key(&Some(port)));
        assert!(doc.sticky_nodes[&child].constraints.is_none());
    }

    fn axis(pos: f32, size: f32, start: Option<f32>, end: Option<f32>) -> Axis {
        Axis {
            pos,
            size,
            margin_start: 0.0,
            margin_end: 0.0,
            start_inset: start,
            end_inset: end,
            start_wins: true,
        }
    }

    #[test]
    fn sticks_to_top_and_stops_at_containing_block_end() {
        // Box at y=100, 20px tall, containing block 0..=400, viewport scrolled to 150 with top: 10.
        assert_eq!(
            axis_offset(
                axis(100.0, 20.0, Some(10.0), None),
                150.0,
                750.0,
                0.0,
                400.0
            ),
            60.0
        );
        // Scrolled past the containing block: the box stops at cb_end - size.
        assert_eq!(
            axis_offset(
                axis(100.0, 20.0, Some(10.0), None),
                600.0,
                1200.0,
                0.0,
                400.0
            ),
            280.0
        );
        // Not yet reached: no shift.
        assert_eq!(
            axis_offset(axis(100.0, 20.0, Some(10.0), None), 0.0, 600.0, 0.0, 400.0),
            0.0
        );
    }

    #[test]
    fn sticks_to_bottom() {
        // Box at y=900 in a 600px viewport at scroll 0 with bottom: 0 → pulled up to 580.
        assert_eq!(
            axis_offset(axis(900.0, 20.0, None, Some(0.0)), 0.0, 600.0, 0.0, 1000.0),
            -320.0
        );
        // Cannot move above its containing block start.
        assert_eq!(
            axis_offset(
                axis(900.0, 20.0, None, Some(0.0)),
                0.0,
                600.0,
                700.0,
                1000.0
            ),
            -200.0
        );
    }

    #[test]
    fn margins_stay_inside_the_containing_block() {
        let mut a = axis(100.0, 20.0, Some(0.0), None);
        a.margin_end = 10.0;
        // Without the margin the box could reach y=380; the 10px margin stops it at 370.
        assert_eq!(axis_offset(a, 600.0, 1200.0, 0.0, 400.0), 270.0);
    }

    #[test]
    fn overconstrained_insets_follow_the_winner() {
        // A 20px box with top: 0 and bottom: 0 in a 10px-tall scrollport: both pull.
        let mut a = axis(50.0, 20.0, Some(0.0), Some(0.0));
        assert_eq!(axis_offset(a, 100.0, 110.0, 0.0, 1000.0), 50.0); // top wins → y = 100
        a.start_wins = false;
        assert_eq!(axis_offset(a, 100.0, 110.0, 0.0, 1000.0), 40.0); // bottom wins → y = 90
    }

    #[test]
    fn writing_mode_and_direction_pick_the_winner() {
        assert_eq!(
            overconstraint_winners(WritingMode::HorizontalTb, Direction::Ltr),
            (true, true)
        );
        assert_eq!(
            overconstraint_winners(WritingMode::HorizontalTb, Direction::Rtl),
            (false, true)
        );
        assert_eq!(
            overconstraint_winners(WritingMode::VerticalRl, Direction::Ltr),
            (false, true)
        );
        assert_eq!(
            overconstraint_winners(WritingMode::VerticalLr, Direction::Rtl),
            (true, false)
        );
    }

    #[test]
    fn taller_than_the_space_between_insets_follows_the_winner() {
        // WPT top-and-bottom-overconstrained: 200px box, scroller 100px, top: 20, bottom: 0,
        // in-flow at y=200 in a 600px containing block.
        let a = |start_wins| Axis {
            pos: 200.0,
            size: 200.0,
            margin_start: 0.0,
            margin_end: 0.0,
            start_inset: Some(20.0),
            end_inset: Some(0.0),
            start_wins,
        };
        assert_eq!(200.0 + axis_offset(a(true), 0.0, 100.0, 0.0, 600.0), 20.0);
        assert_eq!(
            200.0 + axis_offset(a(true), 160.0, 260.0, 0.0, 600.0),
            180.0
        );
        assert_eq!(
            200.0 + axis_offset(a(true), 220.0, 320.0, 0.0, 600.0),
            240.0
        );
        assert_eq!(
            200.0 + axis_offset(a(true), 500.0, 600.0, 0.0, 600.0),
            400.0
        );
    }

    #[test]
    fn auto_insets_do_nothing() {
        assert_eq!(
            axis_offset(axis(100.0, 20.0, None, None), 500.0, 1100.0, 0.0, 400.0),
            0.0
        );
    }

    #[test]
    fn oversized_box_reduces_only_the_logical_end_inset() {
        let a = axis(200.0, 200.0, None, Some(0.0));
        assert_eq!(axis_offset(a, 150.0, 250.0, 0.0, 1000.0), -50.0);
        let a = Axis {
            start_wins: false,
            ..axis(100.0, 200.0, Some(0.0), None)
        };
        assert_eq!(axis_offset(a, 250.0, 350.0, 0.0, 1000.0), 50.0);
    }
}
