//! The direction of the elements that decide it from their content or their value: those with
//! `dir=auto`, and `<bdi>` without a valid `dir`.
//! <https://html.spec.whatwg.org/multipage/dom.html#the-directionality>
//!
//! Each of them remembers the text node that decides, so that a change elsewhere costs a walk up the
//! ancestors at most. What a text node belongs to is the nearest ancestor that has a direction of its
//! own, so a change concerns one element, however deep they are nested. The result is a
//! presentational hint for `direction`.

use std::borrow::Cow;

use blitz_traits::node_id::NodeId;
use markup5ever::{local_name, ns};
use parley_web::first_strong_is_rtl;
use smallvec::SmallVec;
use std::sync::atomic::Ordering;
use style::invalidation::element::restyle_hints::RestyleHint;

use crate::node::{Node, NodeData, NodeFlags};
use crate::{BaseDocument, ElementData, matches_tag};

/// What is known about the content of an element with an automatic direction.
pub(crate) struct AutoDirection {
    /// The first text that counts and has a strong character, if any. If the element is stale, the
    /// search for it goes on at this node: there is none before. That is the element itself as
    /// long as nothing has been searched.
    decider: Option<NodeId>,
    /// Whether the element is in `BaseDocument::stale_auto_directions`.
    is_stale: bool,
}

fn has_valid_dir(element: &ElementData) -> bool {
    element.attr(local_name!("dir")).is_some_and(|dir| {
        ["ltr", "rtl", "auto"]
            .iter()
            .any(|keyword| dir.eq_ignore_ascii_case(keyword))
    })
}

fn has_auto_direction(element: &ElementData) -> bool {
    element.name.ns == ns!(html)
        && match element.attr(local_name!("dir")) {
            Some(dir) if dir.eq_ignore_ascii_case("auto") => true,
            _ => element.name.local == local_name!("bdi") && !has_valid_dir(element),
        }
}

/// Whether the text in the element does not count for the elements around it.
pub(crate) fn hides_text(element: &ElementData) -> bool {
    element.name.ns == ns!(html)
        && (matches_tag!(&element.name.local, "bdi" | "script" | "style" | "textarea")
            || has_valid_dir(element))
}

/// The value of an "auto-directionality form-associated element", which decides instead of the
/// content.
fn control_value(node: &Node) -> Option<Cow<'_, str>> {
    let element = node.element_data()?;
    let is_textarea = element.name.local == local_name!("textarea");
    let is_input = element.name.local == local_name!("input")
        && matches!(
            element.input_type().unwrap_or("text"),
            "hidden"
                | "text"
                | "search"
                | "tel"
                | "url"
                | "email"
                | "password"
                | "submit"
                | "reset"
                | "button"
        );
    if !is_textarea && !is_input {
        return None;
    }
    Some(if let Some(input) = element.text_input_data() {
        input.editor.raw_text().into()
    } else if is_textarea {
        node.text_content().into()
    } else {
        element.attr(local_name!("value")).unwrap_or("").into()
    })
}

impl Node {
    /// Whether the directionality of the node is rtl, which is what `:dir()` matches. Unlike the
    /// computed `direction` it does not depend on the style of the page.
    ///
    /// An automatic direction is that of the last `BaseDocument::flush_auto_directions`, which each
    /// style traversal starts with. This looks up the ancestors to the next one with a direction of
    /// its own.
    pub fn directionality_is_rtl(&self) -> bool {
        let mut next = Some(self);
        while let Some(node) = next {
            if node.flags.contains(NodeFlags::HAS_AUTO_DIRECTION) {
                return node.flags.contains(NodeFlags::AUTO_DIRECTION_IS_RTL);
            }
            if let Some(element) = node.element_data()
                && element.name.ns == ns!(html)
            {
                match element.attr(local_name!("dir")) {
                    Some(dir) if dir.eq_ignore_ascii_case("rtl") => return true,
                    Some(dir) if dir.eq_ignore_ascii_case("ltr") => return false,
                    _ if element.input_type() == Some("tel") => return false,
                    _ => {}
                }
            }
            next = node.parent_node();
        }
        false
    }
}

impl BaseDocument {
    /// Follow the tag name and the `dir` attribute of a node.
    pub(crate) fn update_has_auto_direction(&mut self, id: NodeId) {
        let node = &mut self.nodes[id];
        let is_auto =
            matches!(&node.data, NodeData::Element(element) if has_auto_direction(element));
        if is_auto == node.flags.contains(NodeFlags::HAS_AUTO_DIRECTION) {
            return;
        }
        node.flags.set(NodeFlags::HAS_AUTO_DIRECTION, is_auto);
        node.flags.remove(NodeFlags::AUTO_DIRECTION_IS_RTL);
        if is_auto {
            let unsearched = AutoDirection {
                decider: Some(id),
                is_stale: false,
            };
            self.auto_directions.insert(id, unsearched);
            self.invalidate_auto_direction(id);
        } else {
            self.auto_directions.remove(&id);
        }
    }

    /// Decide the direction of the element again before the next style traversal, if it has an
    /// automatic one. This is all that a control needs when its value changes.
    pub(crate) fn invalidate_auto_direction(&mut self, id: NodeId) {
        if let Some(state) = self.auto_directions.get_mut(&id)
            && !state.is_stale
        {
            state.is_stale = true;
            self.stale_auto_directions.push(id);
        }
    }

    /// Decide the stale directions, and restyle the elements whose direction changed.
    pub(crate) fn flush_auto_directions(&mut self) {
        for id in std::mem::take(&mut self.stale_auto_directions) {
            let Some(state) = self.auto_directions.get(&id).filter(|state| state.is_stale) else {
                continue;
            };
            let mut decider = state.decider;
            let is_rtl = if let Some(value) = control_value(&self.nodes[id]) {
                first_strong_is_rtl(&value)
            } else {
                let found = decider.and_then(|from| self.first_strong_text(id, from));
                decider = found.map(|(text, _)| text);
                found.map(|(_, is_rtl)| is_rtl)
            };
            let state = AutoDirection {
                decider,
                is_stale: false,
            };
            self.auto_directions.insert(id, state);

            // Without a strong character it is ltr, not the direction of the parent
            let is_rtl = is_rtl.unwrap_or(false);
            let node = &mut self.nodes[id];
            if is_rtl == node.flags.contains(NodeFlags::AUTO_DIRECTION_IS_RTL) {
                continue;
            }
            node.flags.set(NodeFlags::AUTO_DIRECTION_IS_RTL, is_rtl);
            if let Some(element) = node.element_data_mut() {
                element.presentational_hints.take();
            }
            if node.flags.is_in_document() {
                node.set_restyle_hint(RestyleHint::RESTYLE_SELF);
            }
        }
    }

    /// `children` were inserted into `parent`.
    pub(crate) fn auto_direction_content_added(&mut self, parent: NodeId, children: &[NodeId]) {
        let Some((element, decider)) = self.searched_auto_direction(parent) else {
            return;
        };
        if let Some((text, _)) = children.iter().find_map(|&id| self.strong_text_in(id)) {
            self.offer_decider(element, decider, text);
        }
    }

    /// `id` is about to leave its parent.
    pub(crate) fn auto_direction_content_removed(&mut self, id: NodeId) {
        let Some(parent) = self.nodes[id].parent else {
            return;
        };
        if let Some((element, Some(decider))) = self.searched_auto_direction(parent)
            && self.is_in_or_same(decider, id, element)
        {
            self.set_decider(element, self.next_after_subtree(id, element));
        }
    }

    /// `id` is about to lose all of its children.
    pub(crate) fn auto_direction_content_cleared(&mut self, id: NodeId) {
        if let Some((element, Some(decider))) = self.searched_auto_direction(id)
            && self.is_in_or_same(decider, id, element)
        {
            self.set_decider(element, (id != element).then_some(id));
        }
    }

    /// The text of `id` changed, or got `appended` at its end.
    pub(crate) fn auto_direction_text_changed(&mut self, id: NodeId, appended: Option<&str>) {
        let Some(parent) = self.nodes[id].parent else {
            return;
        };
        let Some((element, decider)) = self.searched_auto_direction(parent) else {
            return;
        };
        if decider == Some(id) {
            // The first strong character stays the first one if there is more after it
            if appended.is_none() {
                self.invalidate_auto_direction(element);
            }
        } else if match appended {
            Some(text) => first_strong_is_rtl(text).is_some(),
            None => self.strong_text_in(id).is_some(),
        } {
            self.offer_decider(element, decider, id);
        }
    }

    /// The `dir` attribute of an element changed, which hid its text from the elements around it
    /// or not.
    pub(crate) fn auto_direction_dir_changed(&mut self, id: NodeId, hid_text: bool) {
        self.update_has_auto_direction(id);
        let hides_text = self.nodes[id].element_data().is_some_and(hides_text);
        let Some(parent) = self.nodes[id].parent.filter(|_| hides_text != hid_text) else {
            return;
        };
        let Some((element, decider)) = self.searched_auto_direction(parent) else {
            return;
        };
        if !hides_text {
            if let Some((text, _)) = self.strong_text_in(id) {
                self.offer_decider(element, decider, text);
            }
        } else if decider.is_some_and(|decider| self.is_in_or_same(decider, id, element)) {
            self.set_decider(element, Some(id));
        }
    }

    /// The element with an automatic direction that the text in `id` counts for, and its decider.
    /// `None` also if the element has not been searched, as no change matters before that.
    fn searched_auto_direction(&self, id: NodeId) -> Option<(NodeId, Option<NodeId>)> {
        if self.auto_directions.is_empty() {
            return None;
        }
        let mut next = Some(id);
        while let Some(node) = next.map(|id| &self.nodes[id]) {
            if node.flags.contains(NodeFlags::HAS_AUTO_DIRECTION) {
                let decider = self.auto_directions.get(&node.id)?.decider;
                return (decider != Some(node.id)).then_some((node.id, decider));
            }
            if node.element_data().is_some_and(hides_text) {
                return None;
            }
            next = node.parent;
        }
        None
    }

    fn set_decider(&mut self, element: NodeId, decider: Option<NodeId>) {
        if let Some(state) = self.auto_directions.get_mut(&element) {
            state.decider = decider;
        }
        self.invalidate_auto_direction(element);
    }

    /// `text` has a strong character now: it decides if it is before the current decider.
    fn offer_decider(&mut self, element: NodeId, decider: Option<NodeId>, text: NodeId) {
        if decider.is_none_or(|decider| self.is_before(text, decider, element)) {
            self.set_decider(element, Some(text));
        }
    }

    /// The first text with a strong character that counts for `element`, from `from` on, which is
    /// in the element or the element itself. Also whether the character is right-to-left.
    fn first_strong_text(&self, element: NodeId, from: NodeId) -> Option<(NodeId, bool)> {
        // The way down to the next node: each parent with the index of the child to look at
        let mut path: SmallVec<[(NodeId, usize); 16]> = SmallVec::new();
        let mut id = from;
        while id != element {
            let Some((parent, index)) = self.position(id) else {
                path.clear();
                break;
            };
            path.push((parent, index + usize::from(id != from)));
            id = parent;
        }
        path.reverse();
        if path.is_empty() {
            path.push((element, 0));
        }
        while let Some((parent, index)) = path.last_mut() {
            let Some(&child) = self.nodes[*parent].children.get(*index) else {
                path.pop();
                continue;
            };
            *index += 1;
            match self.own_strength(child) {
                Strength::Strong(is_rtl) => return Some((child, is_rtl)),
                Strength::OfChildren => path.push((child, 0)),
                Strength::None => {}
            }
        }
        None
    }

    /// As [`first_strong_text`](Self::first_strong_text), for a node with all that is in it.
    fn strong_text_in(&self, id: NodeId) -> Option<(NodeId, bool)> {
        match self.own_strength(id) {
            Strength::Strong(is_rtl) => Some((id, is_rtl)),
            Strength::OfChildren => self.first_strong_text(id, id),
            Strength::None => None,
        }
    }

    fn own_strength(&self, id: NodeId) -> Strength {
        let node = &self.nodes[id];
        // The label of a button is not in the DOM as far as the page knows
        if node
            .parent
            .and_then(|parent| self.nodes[parent].element_data())
            .is_some_and(|parent| parent.input_children.contains(&id))
        {
            return Strength::None;
        }
        match &node.data {
            NodeData::Text(text) => {
                first_strong_is_rtl(&text.content).map_or(Strength::None, Strength::Strong)
            }
            NodeData::Element(element) if !hides_text(element) => Strength::OfChildren,
            _ => Strength::None,
        }
    }

    /// The parent of a node and the index of the node in it.
    fn position(&self, id: NodeId) -> Option<(NodeId, usize)> {
        let node = self.nodes.get(id)?;
        let children = &self.nodes.get(node.parent?)?.children;
        // `Node::child_index` corrects the hints of all siblings if one is wrong, which is too slow
        // when each of many changes moves them by one. Look around the hint and at the start.
        let hint = node.child_index_hint.load(Ordering::Relaxed);
        let index = (0..children.len())
            .flat_map(|distance| {
                [
                    hint.checked_add(distance),
                    hint.checked_sub(distance),
                    Some(distance),
                ]
            })
            .flatten()
            .find(|&index| children.get(index) == Some(&id))?;
        node.child_index_hint.store(index, Ordering::Relaxed);
        Some((node.parent?, index))
    }

    /// The node after `id` and all that is in it, or `None` at the end of `element`.
    fn next_after_subtree(&self, mut id: NodeId, element: NodeId) -> Option<NodeId> {
        loop {
            // The children may have been taken from the parent already. Then search everything.
            let Some((parent, index)) = self.position(id) else {
                return Some(element);
            };
            if let Some(&next) = self.nodes[parent].children.get(index + 1) {
                return Some(next);
            }
            if parent == element {
                return None;
            }
            id = parent;
        }
    }

    /// Whether `id` is `ancestor` or in it. Both are in `element`.
    fn is_in_or_same(&self, mut id: NodeId, ancestor: NodeId, element: NodeId) -> bool {
        while id != ancestor {
            match self.nodes.get(id).and_then(|node| node.parent) {
                Some(parent) if id != element => id = parent,
                _ => return false,
            }
        }
        true
    }

    /// Whether `a` is before `b` in tree order. Both are in `element`.
    fn is_before(&self, a: NodeId, b: NodeId, element: NodeId) -> bool {
        let path = |mut id| {
            let mut path: SmallVec<[NodeId; 16]> = SmallVec::new();
            while id != element {
                path.push(id);
                let Some(parent) = self.nodes.get(id).and_then(|node| node.parent) else {
                    break;
                };
                id = parent;
            }
            path
        };
        let (mut path_a, mut path_b) = (path(a), path(b));
        loop {
            match (path_a.pop(), path_b.pop()) {
                (Some(a), Some(b)) if a == b => {}
                (Some(a), Some(b)) => return self.position(a) < self.position(b),
                (a, b) => return a.is_none() && b.is_some(),
            }
        }
    }
}

/// What a node has for the direction of an element around it.
enum Strength {
    None,
    /// A text whose first strong character is right-to-left or not
    Strong(bool),
    /// An element whose content counts
    OfChildren,
}
