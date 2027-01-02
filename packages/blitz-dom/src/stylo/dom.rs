//! Stylo's DOM traits, implemented for Blitz's nodes.

use std::ptr::NonNull;
use std::sync::atomic::Ordering;

use crate::layout::damage::compute_layout_damage;
use crate::node::Node;
use crate::node::NodeData;
use markup5ever::{LocalName, LocalNameStaticSet, Namespace, NamespaceStaticSet, local_name};
use selectors::bloom::BLOOM_HASH_MASK;
use selectors::{
    OpaqueElement,
    attr::{AttrSelectorOperation, NamespaceConstraint},
    matching::{ElementSelectorFlags, MatchingContext},
    sink::Push,
};
use style::CaseSensitivityExt;
use style::animation::AnimationSetKey;
use style::applicable_declarations::ApplicableDeclarationBlock;
use style::bloom::each_relevant_element_hash;
use style::data::{ElementDataMut, ElementDataRef};
use style::properties::{ComputedValues, Importance};
use style::selector_parser::PseudoElement;
use style::selector_parser::RestyleDamage;
use style::stylesheets::scope_rule::ImplicitScopeRoot;
use style::values::AtomString;
use style::{
    context::{QuirksMode, SharedStyleContext},
    dom::{LayoutIterator, NodeInfo, OpaqueNode, TDocument, TElement, TNode, TShadowRoot},
    properties::PropertyDeclarationBlock,
    selector_parser::{NonTSPseudoClass, SelectorImpl},
    servo_arc::{Arc, ArcBorrow},
    shared_lock::{Locked, SharedRwLock},
    values::{AtomIdent, GenericAtomIdent},
};
use style_dom::ElementState;

/// A handle to a node that Servo's style traits are implemented against
///
/// Since BlitzNodes are not persistent (IE we don't keep the pointers around between frames), we choose to just implement
/// the tree structure in the nodes themselves, and temporarily give out pointers during the layout phase.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct BlitzNode<'a>(pub(crate) &'a Node);

impl BlitzNode<'_> {
    fn with_web_values(
        &self,
        context: &SharedStyleContext,
        css: Option<Arc<Locked<PropertyDeclarationBlock>>>,
        transition: bool,
    ) -> Option<Arc<Locked<PropertyDeclarationBlock>>> {
        let web = self
            .element_data()
            .and_then(|data| data.web_animation_values.as_ref());
        let Some(web) = web else {
            return css;
        };
        let mut block = if transition {
            PropertyDeclarationBlock::default()
        } else {
            PropertyDeclarationBlock::from_animation_value_map(web)
        };
        if let Some(css) = css {
            let css = css.read_with(context.guards.author);
            for decl in css.normal_declaration_iter() {
                if !web.contains_key(&decl.id().to_owned()) {
                    block.push(decl.clone(), Importance::Normal);
                }
            }
        }
        (!block.is_empty()).then(|| Arc::new(self.guard().wrap(block)))
    }
}

impl std::ops::Deref for BlitzNode<'_> {
    type Target = Node;
    fn deref(&self) -> &Node {
        self.0
    }
}

impl std::fmt::Debug for BlitzNode<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl<'a> TDocument for BlitzNode<'a> {
    type ConcreteNode = BlitzNode<'a>;

    fn as_node(&self) -> Self::ConcreteNode {
        *self
    }

    fn is_html_document(&self) -> bool {
        true
    }

    fn quirks_mode(&self) -> QuirksMode {
        match &self.0.data {
            NodeData::Document(data) => data.quirks_mode,
            // Detached subtrees have no document ancestor. The document is
            // the first slot allocated and stays live for the tree’s lifetime.
            _ => self
                .tree()
                .iter()
                .next()
                .and_then(|(_, node)| match &node.data {
                    NodeData::Document(data) => Some(data.quirks_mode),
                    _ => None,
                })
                .unwrap_or(QuirksMode::NoQuirks),
        }
    }

    fn shared_lock(&self) -> &SharedRwLock {
        self.guard()
    }
}

impl NodeInfo for BlitzNode<'_> {
    fn is_element(&self) -> bool {
        Node::is_element(self)
    }

    fn is_text_node(&self) -> bool {
        Node::is_text_node(self)
    }
}

impl<'a> TShadowRoot for BlitzNode<'a> {
    type ConcreteNode = BlitzNode<'a>;

    fn as_node(&self) -> Self::ConcreteNode {
        *self
    }

    fn host(&self) -> <Self::ConcreteNode as TNode>::ConcreteElement {
        todo!("Shadow roots not implemented")
    }

    fn style_data<'b>(&self) -> Option<&'b style::stylist::CascadeData>
    where
        Self: 'b,
    {
        todo!("Shadow roots not implemented")
    }
}

// components/styleaapper.rs:
impl<'a> TNode for BlitzNode<'a> {
    type ConcreteElement = BlitzNode<'a>;
    type ConcreteDocument = BlitzNode<'a>;
    type ConcreteShadowRoot = BlitzNode<'a>;

    fn parent_node(&self) -> Option<Self> {
        self.0.parent_node().map(BlitzNode)
    }

    fn first_child(&self) -> Option<Self> {
        self.children.first().map(|id| BlitzNode(self.0.with(*id)))
    }

    fn last_child(&self) -> Option<Self> {
        self.children.last().map(|id| BlitzNode(self.0.with(*id)))
    }

    fn prev_sibling(&self) -> Option<Self> {
        self.0.backward(1).map(BlitzNode)
    }

    fn next_sibling(&self) -> Option<Self> {
        self.0.forward(1).map(BlitzNode)
    }

    fn owner_doc(&self) -> Self::ConcreteDocument {
        BlitzNode(self.0.owner_doc())
    }

    fn is_in_document(&self) -> bool {
        true
    }

    // I think this is the same as parent_node only in the cases when the direct parent is not a real element, forcing us
    // to travel upwards
    //
    // For the sake of this demo, we're just going to return the parent node ann
    fn traversal_parent(&self) -> Option<Self::ConcreteElement> {
        self.parent_node().and_then(|node| node.as_element())
    }

    fn opaque(&self) -> OpaqueNode {
        Node::opaque(self)
    }

    fn debug_id(self) -> usize {
        self.id.as_u64() as usize
    }

    fn as_element(&self) -> Option<Self::ConcreteElement> {
        match self.data {
            NodeData::Element { .. } => Some(*self),
            _ => None,
        }
    }

    fn as_document(&self) -> Option<Self::ConcreteDocument> {
        match self.data {
            NodeData::Document(_) => Some(*self),
            _ => None,
        }
    }

    fn as_shadow_root(&self) -> Option<Self::ConcreteShadowRoot> {
        // TODO: implement shadow DOM
        None
    }
}

impl selectors::Element for BlitzNode<'_> {
    type Impl = SelectorImpl;

    fn opaque(&self) -> selectors::OpaqueElement {
        // This correctly uses a unique id for the OpaqueElement (unlike using a pointer to the "slot")
        // However, it makes it impossible for us to "rehydrate" the OpaqueElement back into an actual Element
        // which is required to implement the `implicit_scope_for_sheet_in_shadow_root` method below
        //
        // We should see if selectors will accept a PR that allows us to use 128bits for the OpaqueElement. Or
        // find some other solution that will enable "rehydration". This is required to enable and use the
        // Shadow DOM functionality in Stylo.
        let non_null =
            NonNull::new((self.id.as_u64() as usize).wrapping_add(1) as *mut ()).unwrap();
        OpaqueElement::from_ptr(non_null)
    }

    fn parent_element(&self) -> Option<Self> {
        TElement::traversal_parent(self)
    }

    fn parent_node_is_shadow_root(&self) -> bool {
        false
    }

    fn containing_shadow_host(&self) -> Option<Self> {
        None
    }

    fn is_pseudo_element(&self) -> bool {
        matches!(self.data, NodeData::AnonymousBlock(_))
    }

    fn prev_sibling_element(&self) -> Option<Self> {
        let index = self.child_index()?;
        self.0.parent_node()?.children[..index]
            .iter()
            .rev()
            .map(|id| self.0.with(*id))
            .find(|node| node.is_element())
            .map(BlitzNode)
    }

    fn next_sibling_element(&self) -> Option<Self> {
        #[cfg(test)]
        tests::VISITS.set(tests::VISITS.get() + 1);
        let index = self.child_index()?;
        self.0.parent_node()?.children[index + 1..]
            .iter()
            .map(|id| self.0.with(*id))
            .find(|node| node.is_element())
            .map(BlitzNode)
    }

    fn first_element_child(&self) -> Option<Self> {
        self.0.first_element_child().map(BlitzNode)
    }

    fn is_html_element_in_html_document(&self) -> bool {
        true // self.has_namespace(ns!(html))
    }

    fn has_local_name(&self, local_name: &LocalName) -> bool {
        self.data.is_element_with_tag_name(local_name)
    }

    fn has_namespace(&self, ns: &Namespace) -> bool {
        self.element_data().expect("Not an element").name.ns == *ns
    }

    fn is_same_type(&self, other: &Self) -> bool {
        self.local_name() == other.local_name() && self.namespace() == other.namespace()
    }

    fn attr_matches(
        &self,
        ns: &NamespaceConstraint<&GenericAtomIdent<NamespaceStaticSet>>,
        local_name: &GenericAtomIdent<LocalNameStaticSet>,
        operation: &AttrSelectorOperation<&AtomString>,
    ) -> bool {
        let Some(attrs) = self.data.attrs() else {
            return false;
        };
        attrs.iter().any(|attr| {
            attr.name.local == local_name.0
                && match ns {
                    NamespaceConstraint::Any => true,
                    NamespaceConstraint::Specific(ns) => attr.name.ns == ns.0,
                }
                && operation.eval_str(&attr.value)
        })
    }

    fn match_non_ts_pseudo_class(
        &self,
        pseudo_class: &<Self::Impl as selectors::SelectorImpl>::NonTSPseudoClass,
        _context: &mut MatchingContext<Self::Impl>,
    ) -> bool {
        match *pseudo_class {
            NonTSPseudoClass::Active => self.element_state().contains(ElementState::ACTIVE),
            NonTSPseudoClass::AnyLink => self
                .element_state()
                .intersects(ElementState::VISITED_OR_UNVISITED),
            NonTSPseudoClass::Checked => self.element_state().contains(ElementState::CHECKED),
            NonTSPseudoClass::Valid => false,
            NonTSPseudoClass::Invalid => false,
            NonTSPseudoClass::Defined => false,
            NonTSPseudoClass::Dir(ref dir) => {
                // The state has it only if a stylesheet needs it
                let state = if self.directionality_is_rtl() {
                    ElementState::RTL
                } else {
                    ElementState::LTR
                };
                dir.element_state() == state
            }
            NonTSPseudoClass::Disabled => self.element_state().contains(ElementState::DISABLED),
            NonTSPseudoClass::Enabled => self.element_state().contains(ElementState::ENABLED),
            NonTSPseudoClass::Focus => self.element_state().contains(ElementState::FOCUS),
            NonTSPseudoClass::FocusWithin => {
                self.element_state().contains(ElementState::FOCUS_WITHIN)
            }
            NonTSPseudoClass::FocusVisible => false,
            NonTSPseudoClass::Fullscreen => false,
            NonTSPseudoClass::Hover => self.element_state().contains(ElementState::HOVER),
            NonTSPseudoClass::Indeterminate => false,
            NonTSPseudoClass::Lang(_) => false,
            // Private predicates of the quirks UA sheet. They must not depend on
            // `needs_selector_flags`: Stylo matches a style sharing candidate without it.
            // The sheet puts `:first-child`/`:last-child` before them, which sets the edge
            // flag that invalidation relies on.
            NonTSPseudoClass::CustomState(ref state) => {
                if _context.quirks_mode() != QuirksMode::Quirks {
                    return false;
                }
                let substantial =
                    |id: &crate::NodeId| crate::quirks::substantial(&self.tree()[*id]);
                match super::user_agent::quirks_state(&state.0.0) {
                    Some("blank") => {
                        if _context.needs_selector_flags() {
                            self.apply_selector_flags(ElementSelectorFlags::HAS_EMPTY_SELECTOR);
                        }
                        !self.children.iter().any(substantial)
                    }
                    Some("first") => self.parent_node().is_some_and(|p| {
                        p.children.iter().copied().find(substantial) == Some(self.id)
                    }),
                    Some("last") => self.parent_node().is_some_and(|p| {
                        p.children.iter().rev().copied().find(substantial) == Some(self.id)
                    }),
                    _ => false,
                }
            }
            NonTSPseudoClass::Link => self.element_state().contains(ElementState::UNVISITED),
            NonTSPseudoClass::PlaceholderShown => self
                .element_state()
                .contains(ElementState::PLACEHOLDER_SHOWN),
            NonTSPseudoClass::ReadWrite => false,
            NonTSPseudoClass::ReadOnly => false,
            NonTSPseudoClass::MozTableBorderNonzero => false,
            NonTSPseudoClass::Target => false,
            NonTSPseudoClass::Visited => false,
            NonTSPseudoClass::Autofill => false,
            NonTSPseudoClass::Default => false,

            NonTSPseudoClass::InRange => false,
            NonTSPseudoClass::Modal => false,
            NonTSPseudoClass::MozTopmostModal => false,
            NonTSPseudoClass::MozInert => self.element_state().contains(ElementState::INERT),
            NonTSPseudoClass::Open => self.element_state().contains(ElementState::OPEN),
            NonTSPseudoClass::Optional => self.element_state().contains(ElementState::OPTIONAL_),
            NonTSPseudoClass::OutOfRange => false,
            NonTSPseudoClass::PopoverOpen => false,
            NonTSPseudoClass::Required => self.element_state().contains(ElementState::REQUIRED),
            NonTSPseudoClass::UserInvalid => false,
            NonTSPseudoClass::UserValid => false,
            NonTSPseudoClass::MozMeterOptimum => false,
            NonTSPseudoClass::MozMeterSubOptimum => false,
            NonTSPseudoClass::MozMeterSubSubOptimum => false,
        }
    }

    fn match_pseudo_element(
        &self,
        pe: &PseudoElement,
        _context: &mut MatchingContext<Self::Impl>,
    ) -> bool {
        let pseudo = match self.try_stylo_element_data().and_then(|s| s.get()) {
            Some(el) => el
                .styles
                .get_primary()
                .and_then(|s| s.pseudo())
                .or(match &self.data {
                    NodeData::AnonymousBlock(_) => Some(PseudoElement::ServoAnonymousBox),
                    _ => None,
                }),
            None => None,
        };

        pseudo.is_some_and(|psuedo| psuedo == *pe)
    }

    fn apply_selector_flags(&self, flags: ElementSelectorFlags) {
        // Handle flags that apply to the element.
        let self_flags = flags.for_self();
        if !self_flags.is_empty() {
            self.selector_flags().insert(self_flags);
        }

        // Handle flags that apply to the parent.
        let parent_flags = flags.for_parent();
        if !parent_flags.is_empty() {
            if let Some(parent) = self.parent_node() {
                parent.selector_flags().insert(parent_flags);
            }
        }
    }

    fn is_link(&self) -> bool {
        self.element_state()
            .intersects(ElementState::VISITED_OR_UNVISITED)
    }

    fn is_html_slot_element(&self) -> bool {
        false
    }

    fn has_id(
        &self,
        id: &<Self::Impl as selectors::SelectorImpl>::Identifier,
        case_sensitivity: selectors::attr::CaseSensitivity,
    ) -> bool {
        self.element_data()
            .and_then(|data| data.id.as_ref())
            .map(|id_attr| case_sensitivity.eq_atom(id_attr, id))
            .unwrap_or(false)
    }

    fn has_class(
        &self,
        search_name: &<Self::Impl as selectors::SelectorImpl>::Identifier,
        case_sensitivity: selectors::attr::CaseSensitivity,
    ) -> bool {
        self.element_data().is_some_and(|data| {
            data.classes
                .iter()
                .any(|class| case_sensitivity.eq_atom(class, search_name))
        })
    }

    fn imported_part(
        &self,
        _name: &<Self::Impl as selectors::SelectorImpl>::Identifier,
    ) -> Option<<Self::Impl as selectors::SelectorImpl>::Identifier> {
        None
    }

    fn is_part(&self, _name: &<Self::Impl as selectors::SelectorImpl>::Identifier) -> bool {
        false
    }

    fn is_empty(&self) -> bool {
        !self.dom_children().any(|child| match &child.data {
            NodeData::Element(_) => true,
            NodeData::Text(text) => !text.content.is_empty(),
            _ => false,
        })
    }

    fn is_root(&self) -> bool {
        self.parent_node()
            .and_then(|parent| parent.parent_node())
            .is_none()
    }

    fn has_custom_state(
        &self,
        _name: &<Self::Impl as selectors::SelectorImpl>::Identifier,
    ) -> bool {
        false
    }

    fn add_element_unique_hashes(&self, filter: &mut selectors::bloom::BloomFilter) -> bool {
        // A fast rejection skips the walk that marks the invalidation path.
        // Stylo shares this filter between descendant and sibling searches.
        self.apply_selector_flags(
            ElementSelectorFlags::RELATIVE_SELECTOR_SEARCH_DIRECTION_ANCESTOR_SIBLING,
        );
        each_relevant_element_hash(*self, |hash| filter.insert_hash(hash & BLOOM_HASH_MASK));
        true
    }
}

impl<'a> TElement for BlitzNode<'a> {
    type ConcreteNode = BlitzNode<'a>;

    type TraversalChildrenIterator = Traverser<'a>;

    fn as_node(&self) -> Self::ConcreteNode {
        *self
    }

    fn implicit_scope_for_sheet_in_shadow_root(
        _opaque_host: OpaqueElement,
        _sheet_index: usize,
    ) -> Option<ImplicitScopeRoot> {
        // We cannot currently implement this as we are using the NodeId as the OpaqueElement,
        // and need a reference to the Slab to convert it back into an Element
        //
        // Luckily it is only needed for shadow dom.
        todo!();
    }

    fn traversal_children(&self) -> style::dom::LayoutIterator<Self::TraversalChildrenIterator> {
        LayoutIterator(Traverser {
            // dom: self.tree(),
            parent: *self,
            child_index: 0,
        })
    }

    fn is_html_element(&self) -> bool {
        self.is_element()
    }

    // not implemented.....
    fn is_mathml_element(&self) -> bool {
        false
    }

    // need to check the namespace
    fn is_svg_element(&self) -> bool {
        false
    }

    fn style_attribute(&self) -> Option<ArcBorrow<'_, Locked<PropertyDeclarationBlock>>> {
        self.element_data()
            .expect("Not an element")
            .style_attribute
            .as_ref()
            .map(|f| f.borrow_arc())
    }

    fn state(&self) -> ElementState {
        *self.element_state()
    }

    fn has_part_attr(&self) -> bool {
        false
    }

    fn exports_any_part(&self) -> bool {
        false
    }

    fn id(&self) -> Option<&style::Atom> {
        self.element_data().and_then(|data| data.id.as_ref())
    }

    fn each_class<F>(&self, mut callback: F)
    where
        F: FnMut(&style::values::AtomIdent),
    {
        if let Some(data) = self.element_data() {
            for class in &data.classes {
                callback(AtomIdent::cast(class));
            }
        }
    }

    fn each_attr_name<F>(&self, mut callback: F)
    where
        F: FnMut(&style::LocalName),
    {
        if let Some(attrs) = self.data.attrs() {
            for attr in attrs.iter() {
                callback(GenericAtomIdent::cast(&attr.name.local));
            }
        }
    }

    fn has_dirty_descendants(&self) -> bool {
        Node::has_dirty_descendants(self)
    }

    fn has_snapshot(&self) -> bool {
        Node::has_snapshot(self)
    }

    fn handled_snapshot(&self) -> bool {
        self.snapshot_handled().load(Ordering::SeqCst)
    }

    unsafe fn set_handled_snapshot(&self) {
        self.snapshot_handled().store(true, Ordering::SeqCst);
    }

    // Stylo calls this on elements it is already traversing (or has already
    // reached via invalidation), so the ancestor chain must not be re-marked:
    // ancestors visited earlier in the preorder traversal have had their bits
    // cleared, and re-flagging them leaves stale `dirty_descendants` bits that
    // break the early-out invariant of `Node::mark_ancestors_dirty` (a set bit
    // implies all ancestors are set).
    unsafe fn set_dirty_descendants(&self) {
        Node::set_dirty_descendants(self);
    }

    unsafe fn unset_dirty_descendants(&self) {
        Node::unset_dirty_descendants(self);
    }

    fn store_children_to_process(&self, _n: isize) {
        unimplemented!()
    }

    fn did_process_child(&self) -> isize {
        unimplemented!()
    }

    unsafe fn ensure_data(&self) -> ElementDataMut<'_> {
        // SAFETY: stylo traversal has exclusive access to nodes
        unsafe { self.stylo_element_data().ensure_init() }
    }

    unsafe fn clear_data(&self) {
        // SAFETY: stylo traversal has exclusive access to nodes
        unsafe { self.stylo_element_data().clear() }
    }

    fn has_data(&self) -> bool {
        self.try_stylo_element_data().is_some_and(|s| s.has_data())
    }

    fn borrow_data(&self) -> Option<ElementDataRef<'_>> {
        self.try_stylo_element_data().and_then(|s| s.get())
    }

    fn mutate_data(&self) -> Option<ElementDataMut<'_>> {
        unsafe { self.stylo_element_data().unsafe_stylo_only_mut() }
    }

    fn skip_item_display_fixup(&self) -> bool {
        false
    }

    fn may_have_animations(&self) -> bool {
        self.element_data().is_some_and(|data| {
            data.may_have_animations.load(Ordering::Relaxed) || data.web_animation_values.is_some()
        })
    }

    fn set_may_have_animations(&self) {
        if let Some(data) = self.element_data() {
            data.may_have_animations.store(true, Ordering::Relaxed);
        }
    }

    fn has_animations(&self, context: &SharedStyleContext) -> bool {
        if self
            .element_data()
            .is_some_and(|e| e.web_animation_values.is_some())
        {
            return true;
        }
        if !self.may_have_animations() {
            return false;
        }
        let key = AnimationSetKey::new_for_non_pseudo(TNode::opaque(&TElement::as_node(self)));
        context
            .animations
            .has_active_animations_or_transitions(&key)
    }

    fn has_css_animations(
        &self,
        context: &SharedStyleContext,
        pseudo_element: Option<PseudoElement>,
    ) -> bool {
        if !self.may_have_animations() {
            return false;
        }
        let key = AnimationSetKey::new(TNode::opaque(&TElement::as_node(self)), pseudo_element);
        context.animations.has_active_animations(&key)
    }

    fn has_css_transitions(
        &self,
        context: &SharedStyleContext,
        pseudo_element: Option<PseudoElement>,
    ) -> bool {
        if !self.may_have_animations() {
            return false;
        }
        let key = AnimationSetKey::new(TNode::opaque(&TElement::as_node(self)), pseudo_element);
        context.animations.has_active_transitions(&key)
    }

    fn animation_rule(
        &self,
        context: &SharedStyleContext,
    ) -> Option<Arc<Locked<PropertyDeclarationBlock>>> {
        let opaque = TNode::opaque(&TElement::as_node(self));
        let css = context.animations.get_animation_declarations(
            &AnimationSetKey::new_for_non_pseudo(opaque),
            context.current_time_for_animations,
            self.guard(),
        );
        self.with_web_values(context, css, false)
    }

    fn transition_rule(
        &self,
        context: &SharedStyleContext,
    ) -> Option<Arc<Locked<PropertyDeclarationBlock>>> {
        let opaque = TNode::opaque(&TElement::as_node(self));
        let css = context.animations.get_transition_declarations(
            &AnimationSetKey::new_for_non_pseudo(opaque),
            context.current_time_for_animations,
            self.guard(),
        );
        self.with_web_values(context, css, true)
    }

    fn shadow_root(&self) -> Option<<Self::ConcreteNode as TNode>::ConcreteShadowRoot> {
        None
    }

    fn containing_shadow(&self) -> Option<<Self::ConcreteNode as TNode>::ConcreteShadowRoot> {
        None
    }

    fn get_attr(&self, attr: &style::LocalName, ns: &style::Namespace) -> Option<String> {
        // TODO: case-insensitive matching for HTML-ns attrs
        self.attrs()?
            .iter()
            .find(|a| a.name.local == attr.0 && a.name.ns == ns.0)
            .map(|a| a.value.clone())
    }

    fn lang_attr(&self) -> Option<style::selector_parser::AttrValue> {
        None
    }

    fn match_element_lang(
        &self,
        _override_lang: Option<Option<style::selector_parser::AttrValue>>,
        _value: &style::selector_parser::Lang,
    ) -> bool {
        false
    }

    fn is_html_document_body_element(&self) -> bool {
        matches!(
            self.element_data().map(|el| &el.name.local),
            Some(&local_name!("body") | &local_name!("frameset"))
        ) && self
            .0
            .owner_doc()
            .first_element_child()
            .and_then(crate::quirks::body_of)
            .is_some_and(|body| body.id == self.id)
    }

    fn synthesize_presentational_hints_for_legacy_attributes<'h, V>(&self, hints: &mut V)
    where
        V: Push<ApplicableDeclarationBlock<'h>>,
        Self: 'h,
    {
        super::presentational_hints::synthesize(self.0, hints);
    }

    fn local_name(&self) -> &LocalName {
        &self.element_data().expect("Not an element").name.local
    }

    fn namespace(&self) -> &Namespace {
        &self.element_data().expect("Not an element").name.ns
    }

    fn query_container_size(
        &self,
        _display: &style::values::specified::Display,
    ) -> euclid::default::Size2D<Option<app_units::Au>> {
        // FIXME: Implement container queries. For now this effectively disables them without panicking.
        Default::default()
    }

    fn each_custom_state<F>(&self, _callback: F)
    where
        F: FnMut(&AtomIdent),
    {
        // Custom states (`:state()`) need custom elements, which aren't supported.
    }

    fn has_selector_flags(&self, flags: ElementSelectorFlags) -> bool {
        self.selector_flags().get().contains(flags)
    }

    fn relative_selector_search_direction(&self) -> ElementSelectorFlags {
        let flags = self.selector_flags().get();
        if flags.contains(ElementSelectorFlags::RELATIVE_SELECTOR_SEARCH_DIRECTION_ANCESTOR_SIBLING)
        {
            ElementSelectorFlags::RELATIVE_SELECTOR_SEARCH_DIRECTION_ANCESTOR_SIBLING
        } else if flags.contains(ElementSelectorFlags::RELATIVE_SELECTOR_SEARCH_DIRECTION_ANCESTOR)
        {
            ElementSelectorFlags::RELATIVE_SELECTOR_SEARCH_DIRECTION_ANCESTOR
        } else if flags.contains(ElementSelectorFlags::RELATIVE_SELECTOR_SEARCH_DIRECTION_SIBLING) {
            ElementSelectorFlags::RELATIVE_SELECTOR_SEARCH_DIRECTION_SIBLING
        } else {
            ElementSelectorFlags::empty()
        }
    }

    fn compute_layout_damage(old: &ComputedValues, new: &ComputedValues) -> RestyleDamage {
        compute_layout_damage(old, new)
        // ALL_DAMAGE
    }

    // fn update_animations(
    //     &self,
    //     before_change_style: Option<Arc<ComputedValues>>,
    //     tasks: style::context::UpdateAnimationsTasks,
    // ) {
    //     todo!()
    // }

    // fn process_post_animation(&self, tasks: style::context::PostAnimationTasks) {
    //     todo!()
    // }

    // fn needs_transitions_update(
    //     &self,
    //     before_change_style: &ComputedValues,
    //     after_change_style: &ComputedValues,
    // ) -> bool {
    //     todo!()
    // }
}

pub(crate) struct Traverser<'a> {
    // dom: &'a Slab<Node>,
    parent: BlitzNode<'a>,
    child_index: usize,
}

impl<'a> Iterator for Traverser<'a> {
    type Item = BlitzNode<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        let node_id = self.parent.children.get(self.child_index)?;
        let node = self.parent.0.with(*node_id);

        self.child_index += 1;

        Some(BlitzNode(node))
    }
}

impl std::hash::Hash for BlitzNode<'_> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        state.write_u64(self.id.as_u64())
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        BaseDocument, DocumentConfig, UserAgentStylesheet, node::INDEX_COMPARISONS, qual_name,
    };
    use std::cell::Cell;

    thread_local! {
        pub(super) static VISITS: Cell<usize> = const { Cell::new(0) };
    }

    fn list(css: &str, count: usize) -> BaseDocument {
        let mut doc = BaseDocument::new(DocumentConfig {
            ua_stylesheets: vec![UserAgentStylesheet::parse(css)],
            ..Default::default()
        });
        let root = doc.root_node().id;
        let mut m = doc.mutate();
        let html = m.create_element(qual_name!("html"), vec![]);
        m.append_children(root, &[html]);
        let children: Vec<_> = (0..count)
            .map(|_| m.create_element(qual_name!("li"), vec![]))
            .collect();
        m.append_children(html, &children);
        drop(m);
        doc
    }

    #[test]
    fn has_sibling_positions_follow_dom_not_layout() {
        use super::BlitzNode;
        use selectors::Element;

        let mut doc = list("html, li {display:block}", 3);
        let html = doc.root_element().id;
        let [a, b, c] = doc.root_element().children[..] else {
            unreachable!()
        };
        let mut m = doc.mutate();
        let text = m.create_text_node("gap");
        m.insert_nodes_before(b, &[text]);
        drop(m);
        doc.resolve_at_frame_time();
        let anon = &doc.nodes[doc.nodes[html].anonymous_blocks[0]];
        assert_eq!(anon.child_index(), None);
        assert!(anon.forward(1).is_none());
        assert_eq!(doc.nodes[b].child_index(), Some(2));
        assert_eq!(doc.nodes[b].backward(1).unwrap().id, text);
        assert_eq!(
            BlitzNode(&doc.nodes[b]).prev_sibling_element().unwrap().id,
            a
        );
        assert_eq!(
            BlitzNode(&doc.nodes[a]).next_sibling_element().unwrap().id,
            b
        );
        doc.mutate().remove_node(text);
        assert_eq!(doc.nodes[b].child_index(), Some(1));
        doc.mutate().prepend_nodes(html, &[c]);
        assert_eq!(doc.nodes[a].backward(1).unwrap().id, c);
        doc.mutate().append_children(b, &[a]);
        assert_eq!(doc.nodes[c].forward(1).unwrap().id, b);
        assert_eq!(doc.nodes[a].child_index(), Some(0));
    }

    #[test]
    fn has_walk_cost() {
        // Each unsuccessful search and each filter build steps past every child.
        const N: usize = 10_000;
        for rules in [1, 12] {
            let mut css = String::from("html { display:none }");
            for i in 0..rules {
                css.push_str(&format!("html:has(.missing{i}) {{ color:red }}"));
            }
            let mut doc = list(&css, N);
            for count in [N, N + 1] {
                if count != N {
                    let html = doc.root_element().id;
                    let mut m = doc.mutate();
                    let li = m.create_element(qual_name!("li"), vec![]);
                    m.append_children(html, &[li]);
                }
                VISITS.set(0);
                INDEX_COMPARISONS.set(0);
                doc.resolve_stylist(0.0);
                let (visits, comparisons) = (VISITS.get(), INDEX_COMPARISONS.get());
                eprintln!(
                    "{rules} rules, {count} children: {visits} visits, {comparisons} comparisons"
                );
                assert!((count..=2 * count).contains(&visits));
                assert!(comparisons <= 2 * count);
            }
        }
    }

    #[test]
    fn has_index_change_cost() {
        use crate::stylo::relative_selector::TREE_STATE_CHECKS;
        const N: usize = 1_000;
        let mut doc = list("html:has(li:nth-child(6)) { color:red }", N);
        doc.resolve_stylist(0.0);
        let html = doc.root_element().id;
        TREE_STATE_CHECKS.set(0);
        for _ in 0..N {
            let first = doc.nodes[html].children[0];
            doc.mutate().remove_node(first);
        }
        let checks = TREE_STATE_CHECKS.get();
        assert!(checks <= 2 * N, "{checks} checks");
    }

    #[test]
    fn has_earlier_sibling_cost() {
        const N: usize = 200;
        let mut doc = list("li:has(~ li) { color:red }", 1);
        doc.resolve_stylist(0.0);
        let html = doc.root_element().id;
        let mut m = doc.mutate();
        INDEX_COMPARISONS.set(0);
        for _ in 1..N {
            let li = m.create_element(qual_name!("li"), vec![]);
            m.append_children(html, &[li]);
        }
        let append = INDEX_COMPARISONS.replace(0);
        m.remove_and_drop_all_children(html);
        let clear = INDEX_COMPARISONS.get();
        eprintln!("{N} siblings: append {append}, clear {clear} comparisons");
        assert!(append <= N * N && clear <= N * N);
    }
}
