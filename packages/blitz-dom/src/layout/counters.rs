//! CSS counters and quotes in generated content (css-lists-3 §4, css-content-3 §3). The walk over the
//! boxes is the one that numbers the list items, see `layout::list`.

use std::sync::LazyLock;

use blitz_traits::node_id::NodeId;
use markup5ever::local_name;
use selectors::context::SelectorCaches;
use style::Atom;
use style::properties::ComputedValues;
use style::servo_arc::Arc as ServoArc;
use style::values::computed::{Content, ContentItem};
use style::values::specified::Display;
use style::values::specified::list::Quotes;
use stylo_taffy::CopyStyleGetters;

use super::list::{counter_text, is_list, is_numbered};
use crate::{BaseDocument, Node};

type CounterPair = style::values::generics::counters::CounterPair<i32>;

/// The pseudo-elements by their index in the styles, in tree order around the children
pub(super) const BEFORE: usize = 1;
pub(super) const AFTER: usize = 0;

pub(super) static LIST_ITEM: LazyLock<Atom> = LazyLock::new(|| Atom::from("list-item"));

struct Counter {
    name: Atom,
    value: i32,
    /// What a list item adds without a `counter-increment`
    step: i32,
}

/// The counters in scope, inner ones last, and the nesting depth of quotes
#[derive(Default)]
pub(super) struct Counters {
    scopes: Vec<Counter>,
    quote_depth: usize,
    /// For the rules of `::marker`
    pub(super) selector_caches: SelectorCaches,
}

#[derive(Default, PartialEq)]
pub(crate) struct PseudoCounters {
    /// The text, if counters or quotes are in it
    pub(super) text: Option<String>,
    /// The number of a list item
    pub(super) number: Option<i32>,
}

/// What the siblings that are being counted share
pub(super) struct Level {
    /// The counters from here on have been started by one of the siblings
    start: usize,
    /// The `list-item` counter of the list around them
    pub(super) list: Option<usize>,
    /// Without a list around them, the items with the same parent are numbered together.
    pub(super) own: Option<usize>,
}

impl Counters {
    pub(super) fn start_level(&self, list: Option<usize>) -> Level {
        Level {
            start: self.scopes.len(),
            list,
            own: None,
        }
    }

    /// The counters that siblings start are only for them and what is in them.
    pub(super) fn end_level(&mut self, level: Level) {
        self.scopes.truncate(level.start);
    }

    /// Start a counter on one of the siblings. For the later ones it takes the place of one with the
    /// same name that an earlier one has started.
    fn start(&mut self, name: &Atom, value: i32, step: i32, level: &Level) -> usize {
        let siblings = &mut self.scopes[level.start..];
        match siblings.iter().position(|it| it.name == *name) {
            Some(index) => {
                (siblings[index].value, siblings[index].step) = (value, step);
                level.start + index
            }
            None => self.push(name.clone(), value, step),
        }
    }

    fn push(&mut self, name: Atom, value: i32, step: i32) -> usize {
        self.scopes.push(Counter { name, value, step });
        self.scopes.len() - 1
    }

    /// The level of the content of a list, with its counter
    pub(super) fn start_list(&mut self, value: i32, step: i32) -> Level {
        let mut level = self.start_level(None);
        level.list = Some(self.push(LIST_ITEM.clone(), value, step));
        level
    }

    fn named(&mut self, name: &Atom, level: &Level) -> &mut Counter {
        let index = self.scopes.iter().rposition(|it| it.name == *name);
        let index = index.unwrap_or_else(|| self.start(name, 0, 1, level));
        &mut self.scopes[index]
    }

    fn list(&mut self, level: &mut Level) -> &mut Counter {
        let index = level.list.or(level.own).unwrap_or_else(|| {
            let index = self.push(LIST_ITEM.clone(), 0, 1);
            level.own = Some(index);
            index
        });
        &mut self.scopes[index]
    }

    /// The text of the `content` of a pseudo-element, if it has any
    pub(super) fn text_of(&mut self, style: &ComputedValues) -> Option<String> {
        let Content::Items(content) = &style.get_counters().content else {
            return None;
        };
        let mut text = None;
        for item in &content.items[..content.alt_start] {
            let part = match item {
                ContentItem::String(string) => string.to_string(),
                ContentItem::Counter(name, style) => {
                    let counter = self.scopes.iter().rfind(|it| it.name == name.0);
                    counter_text(style, counter.map_or(0, |it| it.value))
                }
                ContentItem::Counters(name, separator, style) => {
                    let counters = self.scopes.iter().filter(|it| it.name == name.0);
                    let values: Vec<_> = counters.map(|it| it.value).collect();
                    let values = if values.is_empty() { vec![0] } else { values };
                    let texts: Vec<_> = values.iter().map(|it| counter_text(style, *it)).collect();
                    texts.join(separator)
                }
                ContentItem::OpenQuote | ContentItem::NoOpenQuote => {
                    let quote = quote(style, self.quote_depth, true);
                    self.quote_depth += 1;
                    quote
                        .filter(|_| *item == ContentItem::OpenQuote)
                        .unwrap_or_default()
                }
                ContentItem::CloseQuote | ContentItem::NoCloseQuote => {
                    let depth = self.quote_depth.checked_sub(1);
                    self.quote_depth = depth.unwrap_or(0);
                    depth
                        .filter(|_| *item == ContentItem::CloseQuote)
                        .and_then(|depth| quote(style, depth, false))
                        .unwrap_or_default()
                }
                // TODO: other types of content
                ContentItem::Image(_) => continue,
            };
            text.get_or_insert_with(String::new).push_str(&part);
        }
        text
    }
}

fn quote(style: &ComputedValues, depth: usize, is_opening: bool) -> Option<String> {
    let Quotes::QuoteList(quotes) = &style.get_list().quotes else {
        // TODO: `auto` depends on the language
        let (opening, closing) = if depth == 0 {
            ("“", "”")
        } else {
            ("‘", "’")
        };
        return Some(if is_opening { opening } else { closing }.to_string());
    };
    let pair = quotes.0.get(depth).or(quotes.0.last())?;
    let quote = if is_opening {
        &pair.opening
    } else {
        &pair.closing
    };
    Some(quote.to_string())
}

fn has_counters_in_content(style: &ComputedValues) -> bool {
    let Content::Items(content) = &style.get_counters().content else {
        return false;
    };
    let is_fixed = |item| matches!(item, &ContentItem::String(_) | &ContentItem::Image(_));
    !content.items[..content.alt_start].iter().all(is_fixed)
}

/// Whether the style needs the counters or quotes before it. Lists and their items also have a counter
/// without that, and the UA style sheet resets it for lists.
pub(super) fn uses_counters(node: &Node) -> bool {
    let changes = |style: &ComputedValues| {
        let style = style.get_counters();
        !(style.counter_increment.is_empty() && style.counter_set.is_empty())
            || style.counter_reset.iter().any(|it| it.name.0 != *LIST_ITEM)
    };
    let Some(data) = node.try_stylo_element_data().and_then(|data| data.get()) else {
        return false;
    };
    let mut pseudos = [BEFORE, AFTER]
        .into_iter()
        .filter_map(|index| data.styles.pseudos.as_array()[index].as_deref());
    data.styles
        .get_primary()
        .is_some_and(|style| changes(style))
        || pseudos.any(|style| {
            changes(style) || has_counters_in_content(style) || style.clone_display().is_list_item()
        })
}

pub(super) fn pseudo_style(node: &Node, index: usize) -> Option<ServoArc<ComputedValues>> {
    // The alternative text of an image is in the place of its `::before`.
    if index == BEFORE && node.alt_fallback().is_some() {
        return None;
    }
    let data = node.try_stylo_element_data()?.get()?;
    let style = data.styles.pseudos.as_array()[index].clone()?;
    (!style.clone_display().is_none()).then_some(style)
}

/// The counters that start on an element or a pseudo-element, without the one of a list for the items in
/// it (see `list_counter`)
fn resets<'a>(
    style: &'a ComputedValues,
    element: Option<&'a Node>,
) -> impl Iterator<Item = &'a CounterPair> {
    let is_list = element.is_some_and(|node| is_list(node, style.clone_display()));
    let resets = style.get_counters().counter_reset.iter();
    resets.filter(move |it| !is_list || it.name.0 != *LIST_ITEM)
}

fn is_item(element: Option<&Node>, display: Display) -> bool {
    element.map_or(display.is_list_item(), |node| is_numbered(node, display))
}

/// The sum of the explicit increments of `name`, or what a list item adds without one
fn increment(style: &ComputedValues, name: &Atom, default: Option<i32>) -> Option<i32> {
    let increments = style.get_counters().counter_increment.iter();
    let increments = increments.filter(|it| it.name.0 == *name);
    increments
        .map(|it| it.value)
        .reduce(i32::saturating_add)
        .or(default)
}

fn set_value(style: &ComputedValues, name: &Atom, element: Option<&Node>) -> Option<i32> {
    let mut values = style.get_counters().counter_set.iter();
    let value = values.rfind(|it| it.name.0 == *name);
    value.map(|it| it.value).or_else(|| {
        let element = element.filter(|_| *name == *LIST_ITEM)?.element_data()?;
        let is_li = element.name.local == local_name!("li");
        is_li.then(|| element.attr_parsed(local_name!("value")))?
    })
}

/// A value out of range leaves the counter as it is.
fn add(counter: &mut Counter, increment: i32) {
    counter.value = counter
        .value
        .checked_add(increment)
        .unwrap_or(counter.value);
}

impl BaseDocument {
    /// Apply the counter properties of an element or a pseudo-element, which has no `id`. `place` is the
    /// parent and the index of the next sibling. Returns the number of a list item.
    pub(super) fn update_counters(
        &self,
        counters: &mut Counters,
        level: &mut Level,
        style: &ComputedValues,
        id: Option<NodeId>,
        place: Option<(NodeId, usize)>,
    ) -> Option<i32> {
        let element = id.map(|id| &self.nodes[id]);
        let display = style.clone_display();
        let is_item = is_item(element, display);
        let properties = style.get_counters();

        for reset in resets(style, element) {
            let name = &reset.name.0;
            let value = if reset.is_reversed && reset.value == i32::MIN {
                let mut sum = ReversedStart::new(self, name);
                sum.add_style(style, element);
                if let Some(id) = id {
                    sum.add_content(id);
                }
                if let Some((parent, next)) = place {
                    sum.add_siblings(&self.nodes[parent].children[next..]);
                    sum.add_pseudo(parent, AFTER);
                }
                sum.value()
            } else {
                reset.value
            };
            let step = if reset.is_reversed { -1 } else { 1 };
            let counter = counters.start(name, value, step, level);
            if *name == *LIST_ITEM {
                (level.list, level.own) = (Some(counter), None);
            }
        }

        for change in properties.counter_increment.iter() {
            if change.name.0 != *LIST_ITEM {
                add(counters.named(&change.name.0, level), change.value);
            }
        }
        if let Some(value) = increment(style, &LIST_ITEM, None) {
            add(counters.list(level), value);
        } else if is_item {
            let counter = counters.list(level);
            add(counter, counter.step);
        }

        for change in properties.counter_set.iter() {
            if change.name.0 != *LIST_ITEM {
                counters.named(&change.name.0, level).value = change.value;
            }
        }
        if let Some(value) = set_value(style, &LIST_ITEM, element.filter(|_| is_item)) {
            counters.list(level).value = value;
        }
        is_item.then(|| counters.list(level).value)
    }

    /// Update the counters for a pseudo-element, and its text if that depends on them. Returns whether the
    /// element has to be constructed again for that.
    pub(super) fn count_pseudo(
        &mut self,
        id: NodeId,
        index: usize,
        counters: &mut Counters,
        level: &mut Level,
    ) -> bool {
        let style = pseudo_style(&self.nodes[id], index);
        let new = style.map_or_else(PseudoCounters::default, |style| {
            let number = self.update_counters(counters, level, &style, None, None);
            let text = counters.text_of(&style);
            PseudoCounters {
                text: text.filter(|_| has_counters_in_content(&style)),
                number,
            }
        });
        let Some(element) = self.nodes[id].element_data_mut() else {
            return false;
        };
        let old = element.pseudo_counters.as_ref();
        if old.map_or(new == PseudoCounters::default(), |old| old[index] == new) {
            return false;
        }
        element.pseudo_counters.get_or_insert_default()[index] = new;
        true
    }
}

/// The value that a reversed counter without one starts with, so that it ends with the last increment
/// (https://drafts.csswg.org/css-lists-3/#instantiating-counters)
pub(super) struct ReversedStart<'doc> {
    doc: &'doc BaseDocument,
    name: &'doc Atom,
    sum: i32,
    last: i32,
    is_set: bool,
}

impl<'doc> ReversedStart<'doc> {
    pub(super) fn new(doc: &'doc BaseDocument, name: &'doc Atom) -> Self {
        Self {
            doc,
            name,
            sum: 0,
            last: 0,
            is_set: false,
        }
    }

    pub(super) fn value(&self) -> i32 {
        self.sum.saturating_add(self.last)
    }

    fn add_style(&mut self, style: &ComputedValues, element: Option<&Node>) {
        if self.is_set {
            return;
        }
        let is_item = is_item(element, style.clone_display());
        let element = element.filter(|_| is_item);
        let default = (is_item && *self.name == *LIST_ITEM).then_some(-1);
        let increment = increment(style, self.name, default).map_or(0, i32::saturating_neg);
        if increment != 0 {
            self.last = increment;
        }
        let set = set_value(style, self.name, element);
        self.is_set = set.is_some();
        self.sum = self.sum.saturating_add(set.unwrap_or(increment));
    }

    /// Add what is in an element, with its pseudo-elements.
    pub(super) fn add_content(&mut self, id: NodeId) {
        self.add_pseudo(id, BEFORE);
        self.add_siblings(&self.doc.nodes[id].children);
        self.add_pseudo(id, AFTER);
    }

    fn add_pseudo(&mut self, id: NodeId, index: usize) {
        if let Some(style) = pseudo_style(&self.doc.nodes[id], index) {
            self.add_style(&style, None);
        }
    }

    fn add_siblings(&mut self, siblings: &[NodeId]) {
        for &id in siblings {
            let node = &self.doc.nodes[id];
            let Some(style) = node.primary_styles().filter(|_| !self.is_set) else {
                continue;
            };
            let display = style.clone_display();
            if display.is_none() {
                continue;
            }
            let is_other_list = *self.name == *LIST_ITEM && is_list(node, display);
            if !display.is_contents()
                && resets(&style, Some(node)).any(|it| it.name.0 == *self.name)
            {
                return;
            }
            if !display.is_contents() {
                self.add_style(&style, Some(node));
            }
            if !is_other_list {
                self.add_content(id);
            }
        }
    }
}
