//! Relative selector (`:has()`) invalidation.
//!
//! Stylo's snapshot-driven invalidation run by the style traversal does not
//! handle relative selectors: a change inside a `:has()` argument must be
//! propagated *up* (to ancestors and earlier siblings) to find the anchors
//! whose match may have changed. As in Gecko (`Servo_StyleSet_MaybeInvalidate
//! RelativeSelector*` in `ports/geckolib/glue.rs`), this is done separately
//! with Stylo's `RelativeSelectorInvalidator`, which sets restyle hints on the
//! affected anchors (Selectors 4 §4.5).

use blitz_traits::node_id::NodeId;
use markup5ever::{QualName, local_name, ns};
use selectors::{Element, matching::ElementSelectorFlags};
use smallvec::SmallVec;
use style::Atom;
use style::dom::TElement;
use style::invalidation::element::invalidation_map::TSStateForInvalidation as TreeState;
use style::invalidation::element::invalidator::{InvalidationResult, SiblingTraversalMap};
use style::invalidation::element::relative_selector::{
    DomMutationOperation, RelativeSelectorInvalidator,
};
use style::invalidation::element::restyle_hints::RestyleHint;
use style_dom::ElementState;

use super::dom::BlitzNode;
use crate::node::{Node, parse_classes};

/// Above this many siblings a change of their indices restyles the anchors around them.
const MAX_PRECISE_SIBLINGS: usize = 32;

#[cfg(test)]
thread_local! {
    pub(super) static TREE_STATE_CHECKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl crate::document::BaseDocument {
    /// Whether any stylesheet contains a relative selector. Documents without
    /// `:has()` rules skip relative selector invalidation entirely.
    fn has_relative_selector_dependencies(&self) -> bool {
        self.stylist
            .iter_origins()
            .any(|(data, _)| data.relative_invalidation_map_attributes().used)
    }

    fn relative_invalidator(
        &self,
        id: NodeId,
    ) -> RelativeSelectorInvalidator<'_, '_, BlitzNode<'_>> {
        RelativeSelectorInvalidator {
            element: BlitzNode(&self.nodes[id]),
            quirks_mode: self.stylist.quirks_mode(),
            snapshots: None,
            invalidated: relative_selector_invalidated,
            sibling_traversal_map: SiblingTraversalMap::default(),
        }
    }

    /// An unstyled element has no snapshot, and a removal can discard one.
    /// Find the anchors while the element is still at the site of the change.
    pub(crate) fn invalidate_relative_selectors_for_state(&self, id: NodeId, state: ElementState) {
        if !self.has_relative_selector_dependencies()
            || !self.nodes[id].flags.is_in_document()
            || !self.nodes[id].is_element()
        {
            return;
        }
        self.relative_invalidator(id)
            .invalidate_relative_selectors_for_this(
                &self.stylist,
                |element, scope, data, quirks_mode, collector| {
                    data.relative_selector_invalidation_map()
                        .state_affecting_selectors
                        .lookup_with_additional(
                            *element,
                            quirks_mode,
                            None,
                            &[],
                            state,
                            |dependency| {
                                if dependency.state.intersects(state) {
                                    collector.add_dependency(&dependency.dep, *element, scope);
                                }
                                true
                            },
                        );
                },
            );
    }

    fn invalidate_tree_state(&self, id: NodeId, state: TreeState) {
        #[cfg(test)]
        TREE_STATE_CHECKS.set(TREE_STATE_CHECKS.get() + 1);
        self.relative_invalidator(id)
            .invalidate_relative_selectors_for_this(
                &self.stylist,
                |element, scope, data, quirks_mode, collector| {
                    data.relative_invalidation_map_attributes()
                        .ts_state_to_selector
                        .lookup(*element, quirks_mode, None, |dependency| {
                            if dependency.state.intersects(state) {
                                collector.add_dependency(&dependency.dep, *element, scope);
                            }
                            true
                        });
                },
            );
    }

    pub(crate) fn invalidate_relative_selectors_for_empty(&self, parent: NodeId) {
        if self.nodes[parent]
            .selector_flags()
            .get()
            .contains(ElementSelectorFlags::HAS_EMPTY_SELECTOR)
            && self.has_relative_selector_dependencies()
        {
            self.invalidate_tree_state(parent, TreeState::EMPTY);
        }
    }

    /// Existing children outside a changed range can gain or lose an edge or index.
    pub(crate) fn invalidate_relative_selectors_for_children(
        &self,
        parent: NodeId,
        changed: std::range::Range<usize>,
    ) {
        use ElementSelectorFlags as Flags;
        let parent = &self.nodes[parent];
        let flags = parent.selector_flags().get();
        if !flags.intersects(
            Flags::HAS_EMPTY_SELECTOR
                | Flags::HAS_EDGE_CHILD_SELECTOR
                | Flags::HAS_SLOW_SELECTOR_NTH,
        ) || !self.stylist.iter_origins().any(|(data, _)| {
            !data
                .relative_invalidation_map_attributes()
                .ts_state_to_selector
                .is_empty()
        }) {
            return;
        }
        let before = &parent.children[..changed.start];
        let after = &parent.children[changed.end..];
        if flags.contains(Flags::HAS_EMPTY_SELECTOR)
            && !before.iter().chain(after).any(|id| {
                let node = &self.nodes[*id];
                node.is_element()
                    || node
                        .text_data()
                        .is_some_and(|text| !text.content.is_empty())
            })
        {
            self.invalidate_tree_state(parent.id, TreeState::EMPTY);
        }
        let element = |id: &&NodeId| self.nodes[**id].is_element();
        if changed.start != changed.end
            && !parent.children[changed.start..changed.end]
                .iter()
                .any(|id| self.nodes[*id].is_element())
        {
            return;
        }
        if flags.contains(Flags::HAS_EDGE_CHILD_SELECTOR) {
            let prev = before.iter().rev().find(element);
            let next = after.iter().find(element);
            match (prev, next) {
                (None, Some(id)) => self.invalidate_tree_state(*id, TreeState::NTH_EDGE_FIRST),
                (Some(id), None) => self.invalidate_tree_state(*id, TreeState::NTH_EDGE_LAST),
                _ => {}
            }
        }
        if flags.contains(Flags::HAS_SLOW_SELECTOR_NTH) {
            let earlier = if flags.contains(Flags::HAS_SLOW_SELECTOR) {
                before
            } else {
                &[]
            };
            let later = if flags.contains(Flags::HAS_SLOW_SELECTOR_LATER_SIBLINGS) {
                after
            } else {
                &[]
            };
            // Each precise invalidation walks up to the same anchors, so clearing a long
            // list from the front would repeat that walk for every remaining sibling.
            if earlier.len() + later.len() <= MAX_PRECISE_SIBLINGS {
                for id in earlier.iter().chain(later).filter(element) {
                    self.invalidate_tree_state(*id, TreeState::NTH);
                }
            } else {
                let directions = earlier
                    .iter()
                    .chain(later)
                    .filter(element)
                    .map(|id| BlitzNode(&self.nodes[*id]).relative_selector_search_direction())
                    .fold(Flags::empty(), |all, one| all | one);
                self.restyle_relative_anchors_above(parent.id, directions);
            }
        }
    }

    /// Restyle every anchor whose search can have reached a child of `parent`, whether or not
    /// its match changed. `directions` is how searches reached the children.
    fn restyle_relative_anchors_above(&self, parent: NodeId, mut directions: ElementSelectorFlags) {
        use ElementSelectorFlags as Flags;
        let restyle = |node: &Node, hint: RestyleHint| {
            let element = BlitzNode(node);
            if let Some(mut data) = element.mutate_data() {
                data.hint.insert(hint);
            }
            node.set_dirty_descendants();
            node.mark_ancestors_dirty();
        };
        let mut current = Some(parent);
        while let Some(id) = current {
            let node = &self.nodes[id];
            if directions.contains(Flags::RELATIVE_SELECTOR_SEARCH_DIRECTION_SIBLING) {
                // The anchors are among the children of `node`.
                restyle(node, RestyleHint::RESTYLE_DESCENDANTS);
            }
            if !directions.contains(Flags::RELATIVE_SELECTOR_SEARCH_DIRECTION_ANCESTOR) {
                return;
            }
            let flags = node.selector_flags().get();
            if flags.contains(Flags::ANCHORS_RELATIVE_SELECTOR_NON_SUBJECT) {
                // The subject can be in the anchor or in one of its later siblings.
                let scope = node.parent_node().unwrap_or(node);
                restyle(scope, RestyleHint::RESTYLE_DESCENDANTS);
            }
            if flags.intersects(
                Flags::ANCHORS_RELATIVE_SELECTOR | Flags::ANCHORS_RELATIVE_SELECTOR_NON_SUBJECT,
            ) {
                restyle(node, RestyleHint::RESTYLE_SELF);
            }
            directions = flags;
            current = node.parent;
        }
    }

    /// Invalidate `:has()` anchors affected by changing the attribute `name`
    /// of `node_id`. Call before the change, with the value it is changing to
    /// (`None` if removed): the anchors are found from where the element is
    /// now, so this must not be deferred past a later move or removal.
    pub(crate) fn invalidate_relative_selectors_for_attribute(
        &self,
        node_id: NodeId,
        name: &QualName,
        new_value: Option<&str>,
    ) {
        let element = BlitzNode(&self.nodes[node_id]);
        if !element.is_element() || !self.has_relative_selector_dependencies() {
            return;
        }
        let is_class = name.ns == ns!() && name.local == local_name!("class");
        let is_id = name.ns == ns!() && name.local == local_name!("id");
        // Only the classes and id that are added or removed can change what
        // matches.
        let mut changed_classes = SmallVec::<[Atom; 4]>::new();
        if is_class {
            let old_classes = element.element_data().map_or(&[][..], |data| &data.classes);
            let new_classes = new_value.map(parse_classes).unwrap_or_default();
            changed_classes.extend(
                old_classes
                    .iter()
                    .filter(|class| !new_classes.contains(class))
                    .chain(
                        new_classes
                            .iter()
                            .filter(|class| !old_classes.contains(class)),
                    )
                    .cloned(),
            );
        }
        let mut changed_ids = SmallVec::<[Atom; 2]>::new();
        if is_id {
            let old_id = element.id();
            let new_id = new_value.map(Atom::from);
            if old_id != new_id.as_ref() {
                changed_ids.extend(old_id.cloned().into_iter().chain(new_id));
            }
        }
        // These attributes flush state directly rather than via snapshot_node_and.
        let state = match name.local {
            local_name!("disabled") => ElementState::DISABLED | ElementState::ENABLED,
            local_name!("href") => ElementState::VISITED_OR_UNVISITED,
            local_name!("open") => ElementState::OPEN,
            local_name!("required") => ElementState::REQUIRED | ElementState::OPTIONAL_,
            local_name!("type") => {
                ElementState::REQUIRED | ElementState::OPTIONAL_ | ElementState::CHECKED
            }
            _ => ElementState::empty(),
        };
        if !state.is_empty() {
            self.invalidate_relative_selectors_for_state(node_id, state);
        }
        self.relative_invalidator(node_id)
            .invalidate_relative_selectors_for_this(
                &self.stylist,
                |element, scope, data, quirks_mode, collector| {
                    let map = data.relative_selector_invalidation_map();
                    let mut add =
                        |dependency| collector.add_dependency(dependency, *element, scope);
                    for class in &changed_classes {
                        map.class_to_selector
                            .get(class, quirks_mode)
                            .into_iter()
                            .flatten()
                            .for_each(&mut add);
                    }
                    for id in &changed_ids {
                        map.id_to_selector
                            .get(id, quirks_mode)
                            .into_iter()
                            .flatten()
                            .for_each(&mut add);
                    }
                    map.other_attribute_affecting_selectors
                        .get(&name.local)
                        .into_iter()
                        .flatten()
                        .for_each(&mut add);
                },
            );
    }

    /// Inspect the children in an inserted range, or all children before a clear.
    pub(crate) fn invalidate_relative_selectors_for_range(
        &self,
        parent_id: NodeId,
        range: std::ops::Range<usize>,
    ) {
        if range.is_empty() || !self.has_relative_selector_dependencies() {
            return;
        }
        let children = &self.nodes[parent_id].children;
        let as_element = |id: &NodeId| {
            let node = BlitzNode(&self.nodes[*id]);
            node.is_element().then_some(node)
        };
        let mut elements = children[range.clone()]
            .iter()
            .filter_map(as_element)
            .peekable();
        let Some(first) = elements.peek().copied() else {
            return;
        };
        let mut before = children[..range.start].iter().rev().filter_map(as_element);
        let mut after = children[range.end..].iter().filter_map(as_element);
        let prev = before.next();
        let next = after.next();
        let inherited =
            inherit_relative_selector_search_direction(Element::parent_element(&first), prev);
        if inherited.is_empty() {
            return;
        }
        // The elements may have been inserted between two siblings that were
        // connected through a sibling combinator (`.a:has(+ .b)`, `:has(.a + .b)`).
        if let (Some(prev), Some(next)) = (prev, next) {
            let prev_direction = prev.relative_selector_search_direction();
            if !prev_direction.is_empty() {
                if prev_direction
                    .intersects(ElementSelectorFlags::RELATIVE_SELECTOR_SEARCH_DIRECTION_SIBLING)
                {
                    for element in elements.clone() {
                        element.apply_selector_flags(
                            ElementSelectorFlags::RELATIVE_SELECTOR_SEARCH_DIRECTION_SIBLING,
                        );
                    }
                }
                // Pretend the inserted elements aren't there.
                let map = SiblingTraversalMap::new(prev, before.next(), Some(next));
                self.invalidate_relative_selector_side_effect(
                    prev,
                    map,
                    DomMutationOperation::SideEffectPrevSibling,
                );
                let map = SiblingTraversalMap::new(next, Some(prev), after.next());
                self.invalidate_relative_selector_side_effect(
                    next,
                    map,
                    DomMutationOperation::SideEffectNextSibling,
                );
            }
        }
        // Append visits every later sibling. Unlike Insert, it won't dismiss the
        // first new match because another new sibling also matches.
        let operation = if next.is_none() {
            DomMutationOperation::Append
        } else {
            DomMutationOperation::Insert
        };
        let mut previous = prev;
        for element in elements {
            // A later new sibling cannot stand in for the first new match.
            let map = SiblingTraversalMap::new(element, previous, next);
            previous = Some(element);
            self.invalidate_relative_subtree(element, inherited, map, operation);
        }
    }

    /// Invalidate `:has()` anchors affected by removing `node_id` (and its
    /// subtree) from the document. Call while the node is still attached.
    pub(crate) fn invalidate_relative_selectors_for_removal(&self, node_id: NodeId) {
        let element = BlitzNode(&self.nodes[node_id]);
        if !element.is_element() || !self.has_relative_selector_dependencies() {
            return;
        }
        // An in-document element off the relative selector search path can't
        // affect any `:has()` match.
        let search_direction = element.relative_selector_search_direction();
        if search_direction.is_empty() {
            return;
        }
        let (prev, next) = (
            element.prev_sibling_element(),
            element.next_sibling_element(),
        );
        let inherited =
            inherit_relative_selector_search_direction(Element::parent_element(&element), prev);
        if inherited.is_empty() {
            return;
        }
        if let Some(next) = next {
            // The removed element may have been the one that matched, so the
            // search continues on its next sibling.
            next.apply_selector_flags(search_direction);
        }
        if let (Some(prev), Some(next)) = (prev, next) {
            // Pretend the removed element isn't there.
            let map = SiblingTraversalMap::new(prev, prev.prev_sibling_element(), Some(next));
            self.invalidate_relative_selector_side_effect(
                prev,
                map,
                DomMutationOperation::SideEffectPrevSibling,
            );
            let map = SiblingTraversalMap::new(next, Some(prev), next.next_sibling_element());
            self.invalidate_relative_selector_side_effect(
                next,
                map,
                DomMutationOperation::SideEffectNextSibling,
            );
        }
        self.invalidate_relative_subtree(
            element,
            inherited,
            SiblingTraversalMap::default(),
            DomMutationOperation::Remove,
        );
    }

    fn invalidate_relative_subtree<'a>(
        &'a self,
        element: BlitzNode<'a>,
        mut inherited: ElementSelectorFlags,
        map: SiblingTraversalMap<BlitzNode<'a>>,
        operation: DomMutationOperation,
    ) {
        // In :has(~ .a .b), Stylo may collapse .b on the subtree root and
        // .b inside it into one dependency, losing the root's earlier siblings.
        // Collect the children separately when a sibling search can enter them.
        let split = inherited
            .contains(ElementSelectorFlags::RELATIVE_SELECTOR_SEARCH_DIRECTION_SIBLING)
            && element.first_element_child().is_some()
            && self.stylist.iter_origins().any(|(data, _)| {
                data.relative_invalidation_map_attributes()
                    .needs_ancestors_traversal
            });
        if split {
            inherited |= ElementSelectorFlags::RELATIVE_SELECTOR_SEARCH_DIRECTION_ANCESTOR;
        }
        let mut invalidator = self.relative_invalidator(element.id);
        invalidator.sibling_traversal_map = map;
        invalidator.invalidate_relative_selectors_for_dom_mutation(
            !split,
            &self.stylist,
            inherited,
            operation,
        );
        if split {
            for child in element
                .children
                .iter()
                .map(|id| &self.nodes[*id])
                .filter(|node| node.is_element())
            {
                let mut invalidator = self.relative_invalidator(child.id);
                // None of the children can stand in for a changed sibling.
                invalidator.sibling_traversal_map =
                    SiblingTraversalMap::new(BlitzNode(child), None, None);
                invalidator.invalidate_relative_selectors_for_dom_mutation(
                    true,
                    &self.stylist,
                    ElementSelectorFlags::RELATIVE_SELECTOR_SEARCH_DIRECTION_ANCESTOR,
                    operation,
                );
            }
        }
    }

    fn invalidate_relative_selector_side_effect<'a>(
        &'a self,
        element: BlitzNode<'a>,
        sibling_traversal_map: SiblingTraversalMap<BlitzNode<'a>>,
        operation: DomMutationOperation,
    ) {
        let mut invalidator = self.relative_invalidator(element.id);
        invalidator.sibling_traversal_map = sibling_traversal_map;
        invalidator.invalidate_relative_selectors_for_dom_mutation(
            false,
            &self.stylist,
            ElementSelectorFlags::empty(),
            operation,
        );
    }
}

/// The search directions a newly attached element (or the next sibling of a
/// removed one) inherits from its parent and previous sibling.
fn inherit_relative_selector_search_direction(
    parent: Option<BlitzNode>,
    prev_sibling: Option<BlitzNode>,
) -> ElementSelectorFlags {
    let mut inherited = ElementSelectorFlags::empty();
    if let Some(parent) = parent {
        inherited |= parent
            .relative_selector_search_direction()
            .intersection(ElementSelectorFlags::RELATIVE_SELECTOR_SEARCH_DIRECTION_ANCESTOR);
    }
    if let Some(sibling) = prev_sibling {
        // Inherit both, e.g. for a sibling with `:has(~ .sibling .descendant)`.
        inherited |= sibling.relative_selector_search_direction().intersection(
            ElementSelectorFlags::RELATIVE_SELECTOR_SEARCH_DIRECTION_ANCESTOR_SIBLING,
        );
    }
    inherited
}

/// Called by `RelativeSelectorInvalidator` once it has set restyle hints on an
/// anchor (and possibly its descendants or siblings): mark the ancestors dirty
/// so the style traversal reaches the invalidated elements.
fn relative_selector_invalidated(element: BlitzNode, result: &InvalidationResult) {
    if result.has_invalidated_self()
        || result.has_invalidated_descendants()
        || result.has_invalidated_siblings_or_sibling_descendants()
    {
        // Siblings share the anchor's parent, which this marks too.
        element.mark_ancestors_dirty();
    }
    if result.has_invalidated_descendants() {
        element.0.set_dirty_descendants();
    }
}
