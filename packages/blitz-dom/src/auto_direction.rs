//! The direction of the elements that decide it from their content or their value: those with
//! `dir=auto`, and `<bdi>` without a valid `dir`.
//! <https://html.spec.whatwg.org/multipage/dom.html#the-directionality>
//!
//! Each of them remembers the text node that decides, so that a change elsewhere costs a walk up the
//! ancestors at most. What a text node belongs to is the nearest ancestor that has a direction of its
//! own, so a change concerns one element, however deep they are nested. The result is a
//! presentational hint for `direction`.
//!
//! `:dir()` walks up to the element that determines the directionality. Only if a stylesheet uses
//! it, the elements also have it in their state, which is what Stylo's invalidation compares.

use std::borrow::Cow;
use std::collections::HashSet;

use blitz_traits::node_id::NodeId;
use markup5ever::{local_name, ns};
use parley_web::first_strong_is_rtl;
use smallvec::SmallVec;
use std::sync::atomic::Ordering;
use style::invalidation::element::restyle_hints::RestyleHint;
use style_dom::ElementState;

use crate::node::{Node, NodeData, NodeFlags};
use crate::{BaseDocument, ElementData, matches_tag};

/// What is known about the content of an element with an automatic direction.
pub(crate) struct AutoDirection {
    /// The first text that counts and has a strong character, if any. If the element is stale, the
    /// search for it goes on at this node: there is none before. That is the element itself as
    /// long as nothing has been searched.
    decider: Option<NodeId>,
}

/// The states for `:dir()`
const DIRECTIONS: ElementState = ElementState::LTR.union(ElementState::RTL);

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
        node.flags
            .remove(NodeFlags::AUTO_DIRECTION_IS_RTL | NodeFlags::AUTO_DIRECTION_IS_STALE);
        if is_auto {
            let unsearched = AutoDirection { decider: Some(id) };
            self.auto_directions.insert(id, unsearched);
            self.invalidate_auto_direction(id);
        } else {
            self.auto_directions.remove(&id);
        }
    }

    /// Decide the direction of the element again before the next style traversal, if it has an
    /// automatic one. This is all that a control needs when its value changes.
    pub(crate) fn invalidate_auto_direction(&mut self, id: NodeId) {
        if !self.auto_directions.contains_key(&id) {
            return;
        }
        let flags = &mut self.nodes[id].flags;
        if !flags.contains(NodeFlags::AUTO_DIRECTION_IS_STALE) {
            flags.insert(NodeFlags::AUTO_DIRECTION_IS_STALE);
            self.stale_auto_directions.push(id);
        }
    }

    /// Decide the stale directions, and restyle the elements whose direction changed.
    pub(crate) fn flush_auto_directions(&mut self) {
        for id in std::mem::take(&mut self.stale_auto_directions) {
            let is_stale = |node: &Node| node.flags.contains(NodeFlags::AUTO_DIRECTION_IS_STALE);
            if !self.nodes.get(id).is_some_and(is_stale) {
                continue;
            }
            let Some(state) = self.auto_directions.get(&id) else {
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
            self.auto_directions.insert(id, AutoDirection { decider });

            // Without a strong character it is ltr, not the direction of the parent
            let is_rtl = is_rtl.unwrap_or(false);
            let node = &mut self.nodes[id];
            node.flags.remove(NodeFlags::AUTO_DIRECTION_IS_STALE);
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
            self.directionality_changed(id);
        }
    }

    /// The directionality of an element, and so that of the elements in it, may have changed.
    pub(crate) fn directionality_changed(&mut self, id: NodeId) {
        if self.tracks_directionality && self.nodes[id].is_element() {
            self.stale_directionalities.push(id);
        }
    }

    /// Update the state that `:dir()` depends on, before a style traversal.
    pub(crate) fn flush_directionalities(&mut self) {
        let mut updated = HashSet::new();
        for id in std::mem::take(&mut self.stale_directionalities) {
            self.update_directionality(id, true, &mut updated);
        }
    }

    /// After a style traversal, start to keep the directionality in the state of the elements if it
    /// was the first one with a `:dir()` in the stylesheets.
    pub(crate) fn track_directionality_if_used(&mut self) {
        if !self.tracks_directionality && self.style_depends_on_state(DIRECTIONS) {
            self.tracks_directionality = true;
            self.update_directionality(self.root_node_id, false, &mut HashSet::new());
        }
    }

    /// Update the state of `id` and the elements in it. `updated` has those done before, with all that
    /// is in them, as the same element or one around it may have changed too.
    fn update_directionality(
        &mut self,
        id: NodeId,
        invalidate: bool,
        updated: &mut HashSet<NodeId>,
    ) {
        let Some(node) = self.nodes.get(id) else {
            return;
        };
        if !node.flags.is_in_document() {
            return;
        }
        let mut stack = vec![(id, node.directionality_is_rtl())];
        while let Some((id, is_rtl)) = stack.pop() {
            if !updated.insert(id) {
                continue;
            }
            let node = &self.nodes[id];
            for &child in &node.children {
                let node = &self.nodes[child];
                if node.is_element() {
                    stack.push((child, node.own_directionality().unwrap_or(is_rtl)));
                }
            }
            let state = if is_rtl {
                ElementState::RTL
            } else {
                ElementState::LTR
            };
            let Some(element) = node.element_data() else {
                continue;
            };
            if element.element_state & DIRECTIONS == state {
                continue;
            }
            let set = |node: &mut Node| {
                if let Some(element) = node.element_data_mut() {
                    element.element_state.remove(DIRECTIONS);
                    element.element_state.insert(state);
                }
            };
            if invalidate {
                self.snapshot_node_and(id, DIRECTIONS, set);
            } else {
                set(&mut self.nodes[id]);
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
        self.directionality_changed(id);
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
            if node.element_data().is_some_and(hides_text) || node.is_generated_label() {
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
            match self.nodes[child].own_strength() {
                Strength::Strong(is_rtl) => return Some((child, is_rtl)),
                Strength::OfChildren => path.push((child, 0)),
                Strength::None => {}
            }
        }
        None
    }

    /// As [`first_strong_text`](Self::first_strong_text), for a node with all that is in it.
    fn strong_text_in(&self, id: NodeId) -> Option<(NodeId, bool)> {
        match self.nodes[id].own_strength() {
            Strength::Strong(is_rtl) => Some((id, is_rtl)),
            Strength::OfChildren => self.first_strong_text(id, id),
            Strength::None => None,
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

impl Node {
    /// Whether the directionality of the node is rtl, which is what `:dir()` matches. Unlike the
    /// computed `direction` it does not depend on the style of the page. This looks up the ancestors
    /// to the next one with a direction of its own.
    pub fn directionality_is_rtl(&self) -> bool {
        let mut next = Some(self);
        while let Some(node) = next {
            if let Some(is_rtl) = node.own_directionality() {
                return is_rtl;
            }
            next = node.parent_node();
        }
        false
    }

    /// The same if it does not depend on that of the parent
    fn own_directionality(&self) -> Option<bool> {
        let element = self.element_data()?;
        if self.flags.contains(NodeFlags::AUTO_DIRECTION_IS_STALE) {
            // Scripts can ask for it between two style traversals
            return Some(match control_value(self) {
                Some(value) => first_strong_is_rtl(&value).unwrap_or(false),
                None => self.is_first_strong_rtl().unwrap_or(false),
            });
        }
        if self.flags.contains(NodeFlags::HAS_AUTO_DIRECTION) {
            return Some(self.flags.contains(NodeFlags::AUTO_DIRECTION_IS_RTL));
        }
        if element.name.ns != ns!(html) {
            return None;
        }
        if has_valid_dir(element) {
            let dir = element.attr(local_name!("dir"))?;
            return Some(dir.eq_ignore_ascii_case("rtl"));
        }
        let is_tel =
            element.name.local == local_name!("input") && element.input_type() == Some("tel");
        is_tel.then_some(false)
    }

    /// Whether the first strong character in the content of the node is right-to-left
    fn is_first_strong_rtl(&self) -> Option<bool> {
        let mut stack = vec![self.children.iter()];
        while let Some(children) = stack.last_mut() {
            let Some(&child) = children.next() else {
                stack.pop();
                continue;
            };
            let child = self.with(child);
            match child.own_strength() {
                Strength::Strong(is_rtl) => return Some(is_rtl),
                Strength::OfChildren => stack.push(child.children.iter()),
                Strength::None => {}
            }
        }
        None
    }

    /// Whether the node is the label of a button or a part of a file input, which are not in the DOM
    /// as far as the page knows
    fn is_generated_label(&self) -> bool {
        self.parent_node()
            .and_then(Node::element_data)
            .is_some_and(|parent| parent.input_children.contains(&self.id))
    }

    fn own_strength(&self) -> Strength {
        if self.is_generated_label() {
            return Strength::None;
        }
        match &self.data {
            NodeData::Text(text) => {
                first_strong_is_rtl(&text.content).map_or(Strength::None, Strength::Strong)
            }
            NodeData::Element(element) if !hides_text(element) => Strength::OfChildren,
            _ => Strength::None,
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

#[cfg(test)]
mod test {
    use crate::{BaseDocument, DocumentConfig, node::NodeFlags, qual_name};
    use std::time::{Duration, Instant};
    use style_dom::ElementState;

    /// However often and wherever in a subtree the direction changes, one look at each element is
    /// enough. Styling the elements would take longer than that.
    #[test]
    fn many_dir_changes_update_each_element_once() {
        let mut document = BaseDocument::new(DocumentConfig::default());
        document.tracks_directionality = true;
        let root = document.root_node().id;
        let mut mutator = document.mutate();
        let nested: Vec<_> = (0..1_000)
            .map(|_| mutator.create_element(qual_name!("div", html), Vec::new()))
            .collect();
        mutator.append_children(root, &nested[..1]);
        for pair in nested.windows(2) {
            mutator.append_children(pair[0], &pair[1..]);
        }
        let leaves: Vec<_> = (0..20_000)
            .map(|_| mutator.create_element(qual_name!("i", html), Vec::new()))
            .collect();
        mutator.append_children(nested[999], &leaves);
        drop(mutator);
        document.flush_directionalities();

        let same = vec![nested[0]; 20_001];
        let inner_first = nested.iter().rev().copied().collect();
        for (name, changed, expected) in [
            ("the same element", same, ElementState::RTL),
            ("nested elements", inner_first, ElementState::LTR),
        ] {
            let mut mutator = document.mutate();
            for (i, &id) in changed.iter().enumerate() {
                let is_rtl = expected == ElementState::RTL && i % 2 == 0;
                mutator.set_attribute(id, qual_name!("dir"), if is_rtl { "rtl" } else { "ltr" });
            }
            drop(mutator);
            let started = Instant::now();
            document.flush_directionalities();
            let time = started.elapsed();
            println!("{name}: {time:?}");
            for &id in nested.iter().chain(&leaves) {
                let state = document.nodes[id].element_data().unwrap().element_state;
                assert!(state.contains(expected), "{name}");
            }
            assert!(time < Duration::from_secs(1), "{name}: {time:?}");
        }
    }

    /// The button and the label of a file input are not content, however deep their text is.
    // Here because the integration tests run without this feature
    #[cfg(feature = "file-input")]
    #[test]
    fn file_input_labels_do_not_decide() {
        let mut document = BaseDocument::new(DocumentConfig::default());
        let root = document.root_node().id;
        let mut mutator = document.mutate();
        let html = mutator.create_element(qual_name!("html", html), Vec::new());
        let div = mutator.create_element(qual_name!("div", html), Vec::new());
        mutator.set_attribute(div, qual_name!("dir"), "auto");
        let input = mutator.create_element(qual_name!("input", html), Vec::new());
        let text = mutator.create_text_node("\u{5D0}");
        mutator.append_children(div, &[input, text]);
        mutator.append_children(html, &[div]);
        mutator.append_children(root, &[html]);
        drop(mutator);
        let check = |document: &mut BaseDocument, expected, step| {
            document.flush_auto_directions();
            let flags = document.nodes[div].flags;
            let is_rtl = flags.contains(NodeFlags::AUTO_DIRECTION_IS_RTL);
            assert_eq!(is_rtl, expected, "{step}");
        };
        check(&mut document, true, "text");

        let mut mutator = document.mutate();
        mutator.set_attribute(input, qual_name!("type"), "file");
        drop(mutator);
        check(&mut document, true, "file");

        // The name of a chosen file is in the label
        let label = document.nodes[input].children[1];
        let name = document.nodes[label].children[0];
        document.mutate().set_node_text(name, "a.txt");
        check(&mut document, true, "file name");

        let mut mutator = document.mutate();
        let other = mutator.create_element(qual_name!("input", html), Vec::new());
        mutator.set_attribute(other, qual_name!("type"), "file");
        mutator.prepend_nodes(div, &[other]);
        drop(mutator);
        check(&mut document, true, "inserted");

        document.mutate().remove_node(text);
        check(&mut document, false, "no text");
    }
}
