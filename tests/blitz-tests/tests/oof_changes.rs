//! Absolutely and fixed positioned boxes after a change: every box must end up where a document
//! parsed from the final markup puts it, and look the same.

use anyrender::render_to_buffer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_test_harness::{Harness, HarnessOptions};
use blitz_traits::node_id::NodeId;
use markup5ever::{QualName, local_name, ns};

const HEAD: &str = "<!DOCTYPE html><style>body { margin: 0; font-size: 10px; line-height: 10px }\
                    br { line-height: 10px }\
                    .p::before { content: 'x'; position: absolute; right: 2px }\
                    .q::after { content: 'yy'; position: absolute; background: red }\
                    #n0, #n6 { background: #c00 } #n1, #n7 { background: #0c0 }\
                    #n2, #n8 { background: #00c } #n3, #n9 { background: #cc0 }\
                    #n4, #n10 { background: #0cc } #n5, #n11 { background: #c0c }</style>";

/// An element (or, with `texts`, a text node) before and after the change. Children follow
/// their parents. `None` as the style: the node is not in the document.
#[derive(Clone, Debug)]
struct Item {
    parents: [Option<usize>; 2],
    tag: &'static str,
    texts: [&'static str; 2],
    class: &'static str,
    styles: [Option<Vec<String>>; 2],
}

impl Item {
    fn is_text(&self) -> bool {
        !self.texts[0].is_empty()
    }
}

#[derive(Clone, Debug)]
struct Change {
    items: Vec<Item>,
    /// The widths of the viewport
    widths: [u32; 2],
    /// Lay out after each single change, not only after all of them
    one_by_one: bool,
}

impl Change {
    fn exists(&self, index: usize, state: usize) -> bool {
        let item = &self.items[index];
        item.styles[state].is_some()
            && item.parents[state].is_none_or(|parent| self.exists(parent, state))
    }

    fn children(&self, parent: Option<usize>, state: usize) -> impl Iterator<Item = usize> + '_ {
        (0..self.items.len())
            .filter(move |&i| self.items[i].parents[state] == parent && self.exists(i, state))
    }

    fn markup(&self, index: usize, state: usize) -> String {
        let item = &self.items[index];
        if item.is_text() {
            return item.texts[state].into();
        }
        let style = item.styles[state].as_ref().unwrap().join("; ");
        let tag = item.tag;
        let children: String = self
            .children(Some(index), state)
            .map(|child| self.markup(child, state))
            .collect();
        let end = if tag == "br" {
            String::new()
        } else {
            format!("</{tag}>")
        };
        let class = item.class;
        format!("<{tag} id=n{index} class='{class}' style='{style}'>{children}{end}")
    }

    fn body(&self, state: usize) -> String {
        self.children(None, state)
            .map(|child| self.markup(child, state))
            .collect()
    }

    fn page(&self, state: usize) -> Harness {
        let options = HarnessOptions {
            width: self.widths[state],
            height: 300,
            ..Default::default()
        };
        Harness::from_html_with(&format!("{HEAD}<body>{}", self.body(state)), options)
    }

    fn apply(&self) -> Harness {
        let mut page = self.page(0);
        let mut nodes: Vec<Option<NodeId>> = vec![None; self.items.len()];
        let body = page.node("body");
        self.find_nodes(&page, None, body, &mut nodes);
        let is_moved = |item: &Item| item.parents[0] != item.parents[1];
        let has_moves = self.items.iter().any(is_moved);
        // A node can move out of one that is removed
        let steps = (0..self.items.len()).map(|index| (index, false));
        let removals = (0..self.items.len()).map(|index| (index, true));
        for (index, only_removals) in steps.chain(removals.filter(|_| has_moves)) {
            let item = &self.items[index];
            let exists = [self.exists(index, 0), self.exists(index, 1)];
            let parent = item.parents[1].map_or(Some(body), |parent| nodes[parent]);
            let mut doc = page.base_mut();
            let mut dom = doc.mutate();
            match exists {
                [true, false] if only_removals == has_moves => {
                    if item.parents[0].is_none_or(|parent| self.exists(parent, 1)) {
                        dom.remove_and_drop_node(nodes[index].unwrap());
                    }
                }
                [_, true] if !only_removals => {
                    let style = item.styles[1].as_ref().unwrap().join("; ");
                    if !exists[0] {
                        let node = if !item.is_text() {
                            let name = QualName::new(None, ns!(html), item.tag.into());
                            let attribute = |name, value| blitz_dom::Attribute {
                                name: QualName::new(None, ns!(), name),
                                value,
                            };
                            let id = attribute(local_name!("id"), format!("n{index}"));
                            let class = attribute(local_name!("class"), item.class.into());
                            dom.create_element(name, vec![id, class])
                        } else {
                            dom.create_text_node(item.texts[1])
                        };
                        nodes[index] = Some(node);
                    }
                    let node = nodes[index].unwrap();
                    if !item.is_text() && (!exists[0] || item.styles[0] != item.styles[1]) {
                        let name = QualName::new(None, ns!(), local_name!("style"));
                        dom.set_attribute(node, name, &style);
                    }
                    if item.is_text() && item.texts[0] != item.texts[1] {
                        dom.set_node_text(node, item.texts[1]);
                    }
                    if !exists[0] || is_moved(item) {
                        // Later siblings that will be removed are still there
                        let next = (index + 1..self.items.len())
                            .filter(|&i| self.items[i].parents[0] == item.parents[1])
                            .find_map(|i| self.exists(i, 0).then(|| nodes[i].unwrap()));
                        match next {
                            Some(next) => dom.insert_nodes_before(next, &[node]),
                            None => dom.append_children(parent.unwrap(), &[node]),
                        }
                    }
                }
                _ => continue,
            }
            drop(dom);
            drop(doc);
            if self.one_by_one {
                page.pump();
            }
        }
        if self.widths[0] != self.widths[1] {
            page.set_viewport_size(self.widths[1], 300);
        }
        page.pump();
        page
    }

    fn find_nodes(
        &self,
        page: &Harness,
        parent: Option<usize>,
        node: NodeId,
        nodes: &mut [Option<NodeId>],
    ) {
        let children = page.base().get_node(node).unwrap().children.clone();
        // Adjacent texts would be one node: `random` separates them
        for (index, child) in self.children(parent, 0).zip(children) {
            nodes[index] = Some(child);
            self.find_nodes(page, Some(index), child, nodes);
        }
    }

    /// What differs between the changed document and a new one
    fn difference(&self) -> Option<String> {
        // Two texts next to each other would be one node
        let is_text = |i: usize| self.items[i].is_text();
        let mut parents = (0..self.items.len()).map(Some).chain([None]);
        if parents.any(|parent| {
            let children: Vec<usize> = self.children(parent, 0).collect();
            children
                .windows(2)
                .any(|pair| is_text(pair[0]) && is_text(pair[1]))
        }) {
            return None;
        }
        let changed = std::panic::catch_unwind(|| self.apply());
        let Ok(mut changed) = changed else {
            return Some("panic".into());
        };
        let mut fresh = self.page(1);
        let (a, b) = (geometry(&changed), geometry(&fresh));
        if let Some((a, b)) = a.iter().zip(&b).find(|(a, b)| a != b) {
            return Some(format!("changed: {a}\n  fresh: {b}"));
        }
        let (a, b) = (pixels(&mut changed), pixels(&mut fresh));
        let index = (0..a.len()).find(|&i| a[i] != b[i])? / 4;
        let (x, y) = (index % 400, index / 400);
        Some(format!("another colour at {x}, {y}"))
    }

    fn check(self, name: &str) {
        if let Some(failure) = self.failure(name) {
            panic!("{failure}");
        }
    }

    fn failure(mut self, name: &str) -> Option<String> {
        let mut difference = self.difference()?;
        // Leave out all that does not matter
        let mut progress = true;
        while progress {
            progress = false;
            let mut smaller = Vec::new();
            for i in 0..self.items.len() {
                let mut next = self.clone();
                next.items[i].styles = [None, None];
                smaller.push(next);
                let mut next = self.clone();
                next.items[i].class = "";
                smaller.push(next);
                for state in 0..2 {
                    for k in 0..self.items[i].styles[state].as_ref().map_or(0, Vec::len) {
                        let mut next = self.clone();
                        let removed = next.items[i].styles[state].as_mut().unwrap().remove(k);
                        if let Some(other) = &mut next.items[i].styles[1 - state] {
                            other.retain(|declaration| *declaration != removed);
                        }
                        smaller.push(next);
                        let mut next = self.clone();
                        next.items[i].styles[state].as_mut().unwrap().remove(k);
                        smaller.push(next);
                    }
                }
                let mut next = self.clone();
                next.items[i].styles[0] = next.items[i].styles[1].clone();
                smaller.push(next);
                for state in 0..2 {
                    let mut next = self.clone();
                    next.items[i].parents = [next.items[i].parents[state]; 2];
                    smaller.push(next);
                }
            }
            let mut next = self.clone();
            next.widths[0] = next.widths[1];
            smaller.push(next);
            let moves = |change: &Self| {
                let items = change.items.iter();
                items
                    .filter(|item| item.parents[0] != item.parents[1])
                    .count()
            };
            let size = |change: &Self| (moves(change), format!("{:?}", change.items).len());
            for next in smaller {
                if (size(&next), next.widths[0]) != (size(&self), self.widths[0])
                    && size(&next) <= size(&self)
                    && let Some(found) = next.difference()
                {
                    (self, difference, progress) = (next, found, true);
                    break;
                }
            }
        }
        Some(format!(
            "{name}\n before: {}\n  after: {}\n widths: {:?}, one by one: {}\n{difference}",
            self.body(0),
            self.body(1),
            self.widths,
            self.one_by_one
        ))
    }
}

/// Where the boxes of all elements are, and which one is hit at some points
fn geometry(page: &Harness) -> Vec<String> {
    let name = |node: NodeId| {
        let doc = page.base();
        let node = doc.get_node(node).unwrap();
        let id = node.attr(local_name!("id"));
        id.map_or_else(|| format!("{:?}", node.data.kind()), Into::into)
    };
    let mut result = Vec::new();
    for node in page.query_all("body *") {
        let doc = page.base();
        let rects = doc.node_client_rects(node);
        let layout = doc.get_node(node).unwrap().final_layout();
        let overflow = layout.scrollable_overflow_rect;
        let boxes = page.layout_rect_of(node);
        let element = doc.get_node(node).unwrap().element_data().unwrap();
        let marker = element.list_item_data.as_ref().map(|item| &item.marker);
        result.push(format!(
            "{} {boxes:?} {overflow:?} {rects:?} {marker:?}",
            name(node)
        ));
    }
    for y in 0..15 {
        for x in 0..20 {
            let (x, y) = (x as f32 * 20.0 + 3.5, y as f32 * 20.0 + 3.5);
            let hit = page.hit(x, y).map(|hit| name(hit.node_id));
            result.push(format!("hit at {x} {y}: {hit:?}"));
        }
    }
    result
}

fn pixels(page: &mut Harness) -> Vec<u8> {
    let mut doc = page.base_mut();
    render_to_buffer::<VelloCpuImageRenderer, _>(
        |scene| blitz_paint::paint_scene(scene, &mut doc, 1.0, 400, 300, 0, 0),
        400,
        300,
    )
}

struct Rng(u64);

impl Rng {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit as u64) as usize
    }

    fn pick(&mut self, list: &[&'static str]) -> &'static str {
        list[self.below(list.len())]
    }

    fn style(&mut self) -> Vec<String> {
        const LAYOUT: &[&[&str]] = &[
            &[
                "display: inline",
                "display: block",
                "display: inline-block",
                "display: flex",
                "display: grid",
                "display: flow-root",
                "display: contents",
                "display: none",
                "display: list-item",
                "columns: 2",
            ],
            &[
                "width: 60px",
                "width: 50%",
                "width: 30px",
                "width: fit-content",
            ],
            &["height: 20px", "height: 50%", "height: 35px"],
            &[
                "margin: 5px",
                "margin-top: 12px",
                "margin-bottom: 9px",
                "margin: auto",
                "margin-left: -7px",
            ],
            &[
                "padding: 4px",
                "padding-top: 6px",
                "border: 3px solid",
                "border-top: 5px solid",
            ],
            &["float: left", "float: right", "clear: both", "clear: left"],
            &["text-align: center", "text-align: right", "direction: rtl"],
            &[
                "transform: translate(3px, 4px)",
                "transform: translate(-50%, -50%)",
                "will-change: transform",
                "contain: layout",
                "contain: paint",
                "filter: blur(0px)",
                "opacity: 0.5",
                "position: relative",
            ],
            &["overflow: hidden", "overflow: auto", "overflow: clip"],
            &[
                "align-content: center",
                "align-items: center",
                "justify-content: end",
                "justify-items: center",
                "flex-direction: column",
            ],
            &[
                "align-self: center",
                "justify-self: end",
                "justify-self: center",
            ],
            &["z-index: 1", "z-index: -1", "z-index: 0"],
            &[
                "display: list-item; list-style-position: inside",
                "display: list-item; margin-left: 20px",
                "list-style-type: none",
                "list-style-type: decimal",
            ],
        ];
        const POSITION: &[&str] = &[
            "position: absolute",
            "position: absolute",
            "position: absolute",
            "position: fixed",
            "position: relative",
            "position: static",
            "position: static",
        ];
        const INSET: &[&str] = &[
            "left: 5px",
            "right: 7px",
            "top: 3px",
            "bottom: 6px",
            "top: 50%",
            "inset: 0",
        ];
        let mut style = Vec::new();
        for _ in 0..self.below(5) {
            let list = LAYOUT[self.below(LAYOUT.len())];
            style.push(self.pick(list).into());
        }
        if self.below(2) == 0 {
            style.push(self.pick(POSITION).into());
            for _ in 0..self.below(3) {
                style.push(self.pick(INSET).into());
            }
        }
        style
    }

    fn change(&mut self) -> Change {
        let mut items: Vec<Item> = Vec::new();
        for index in 0..3 + self.below(9) {
            let parent = (index > 0 && self.below(6) > 0)
                .then(|| self.below(index))
                .filter(|&parent| !items[parent].is_text() && items[parent].tag != "br");
            let previous = (items.iter().rev()).find(|item| item.parents[0] == parent);
            let can_be_text = previous.is_none_or(|item| !item.is_text());
            let (tag, text) = match self.below(8) {
                0 | 1 if can_be_text => ("", self.pick(&["aa ", "bb cc", " d", " "])),
                2 | 3 => ("span", ""),
                4 if self.below(3) == 0 => ("br", ""),
                _ => ("div", ""),
            };
            let style = if tag == "div" || tag == "span" {
                self.style()
            } else {
                Vec::new()
            };
            let class = if text.is_empty() && tag != "br" {
                self.pick(&["", "", "", "", "p", "q"])
            } else {
                ""
            };
            items.push(Item {
                parents: [parent; 2],
                tag,
                texts: [text; 2],
                class,
                styles: [Some(style.clone()), Some(style)],
            });
        }
        for _ in 0..1 + self.below(3) {
            let index = self.below(items.len());
            let is_plain = items[index].tag != "div" && items[index].tag != "span";
            match self.below(6) {
                // Only elements: texts could come to be next to each other
                0 if !items[index].is_text() => items[index].styles[self.below(2)] = None,
                _ if items[index].is_text() => {
                    items[index].texts[1] = self.pick(&["aa bb cc dd ", "e", " ", " f"]);
                }
                _ if is_plain => {}
                1 => items[index].styles[1] = Some(self.style()),
                2 | 3 => {
                    let mut style = items[index].styles[0].clone().unwrap_or_default();
                    if !style.is_empty() {
                        style.remove(self.below(style.len()));
                    }
                    items[index].styles[1] = Some(style);
                }
                _ => {
                    let mut style = items[index].styles[0].clone().unwrap_or_default();
                    style.extend(self.style().into_iter().take(1));
                    items[index].styles[1] = Some(style);
                }
            }
        }
        // Without its separator, two texts would be one node
        let widths = [400, if self.below(8) == 0 { 250 } else { 400 }];
        let one_by_one = self.below(2) == 0;
        for _ in 0..self.below(3) {
            let index = self.below(items.len());
            let parent = (index > 0).then(|| self.below(index));
            let parent = parent.filter(|_| self.below(5) > 0);
            let is_container = |parent: usize| ["div", "span"].contains(&items[parent].tag);
            // Only elements, as above
            if !items[index].is_text() && parent.is_none_or(is_container) {
                items[index].parents[1] = parent;
            }
        }
        Change {
            items,
            widths,
            one_by_one,
        }
    }
}

/// `OOF_SEEDS` and `OOF_FROM` in the environment search for more
#[test]
fn random_changes() {
    let seed = |name, default| std::env::var(name).map_or(default, |n| n.parse().unwrap());
    let mut failures = Vec::new();
    for seed in seed("OOF_FROM", 1)..=seed("OOF_SEEDS", 60) {
        let mut rng = Rng(u64::wrapping_mul(seed, 0x9E37_79B9_7F4A_7C15));
        failures.extend(rng.change().failure(&format!("seed {seed}")));
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

/// `items`: the index of the parent, and the style before and after. "-" is not in the document.
fn assert_change(name: &str, items: &[(Option<usize>, &str, &str)]) {
    let style = |style: &str| (style != "-").then(|| vec![style.to_string()]);
    let item = |&(parent, before, after): &(Option<usize>, &str, &str)| Item {
        parents: [parent; 2],
        tag: "div",
        texts: [""; 2],
        class: "",
        styles: [style(before), style(after)],
    };
    Change {
        items: items.iter().map(item).collect(),
        widths: [400; 2],
        one_by_one: false,
    }
    .check(name);
}

fn same(parent: Option<usize>, style: &str) -> (Option<usize>, &str, &str) {
    (parent, style, style)
}

/// Rust ports of WPT tests (their names) that set properties from a script
#[test]
fn wpt_changes() {
    let items = [
        same(
            None,
            "position: relative; border: 10px solid; width: 80px; height: 80px",
        ),
        same(Some(0), "height: 40px"),
        same(Some(1), "float: left; width: 40px; height: 80px"),
        (
            Some(0),
            "position: absolute; display: inline; width: 40px; height: 40px; top: -10px; left: -10px",
            "position: absolute; display: inline; width: 40px; height: 40px",
        ),
    ];
    assert_change(
        "position-absolute-dynamic-static-position-floats-003",
        &items,
    );
    let items = [
        same(None, "display: list-item; position: relative"),
        same(Some(0), "height: 50px"),
        (Some(0), "position: absolute", "position: absolute; top: 0"),
    ];
    assert_change("position-absolute-dynamic-list-marker", &items);
    for position in ["fixed", "absolute", "relative"] {
        let style = |left| format!("position: {position}; left: {left}px; width: 50px");
        let items = [
            (None, &*style(0), &*style(100)),
            same(Some(0), "position: fixed; width: 100px; height: 100px"),
        ];
        assert_change("hypothetical-dynamic-change", &items);
    }
    let grid = "display: grid; grid-template: 10px / 10px; width: 50px; height: 50px";
    let positioned = &*format!("{grid}; position: relative");
    for (before, after) in [(positioned, grid), (grid, positioned)] {
        let items = [
            same(None, "width: 100px; height: 100px; position: relative"),
            (Some(0), before, after),
            same(Some(1), "position: absolute; width: 75%; height: 75%"),
        ];
        assert_change("absolute-positioning-changing-containing-block-001", &items);
    }
    let items = [
        same(
            None,
            "width: 100px; height: 100px; will-change: transform; position: absolute",
        ),
        (Some(0), "opacity: 0", "opacity: 1"),
        same(
            Some(1),
            "width: 50px; height: 50px; top: 75px; position: relative",
        ),
    ];
    assert_change("opacity-change-parent-stacking-context", &items);
}

/// The size of a box can change with that of its containing block, without a change of its own.
/// What depends on it has to be computed again: `translate(-50%)`, and what holds the box.
#[test]
fn a_new_containing_block_changes_the_size_of_the_box() {
    let modal = "position: absolute; top: 50%; left: 50%; width: 50%; height: 50%; \
                 transform: translate(-50%, -50%)";
    let items = [
        (
            None,
            "height: 100px; position: relative",
            "height: 200px; position: relative",
        ),
        same(Some(0), ""),
        same(Some(1), modal),
    ];
    assert_change("transform", &items);
    let items = [
        (None, "position: absolute", ""),
        same(Some(0), "position: absolute; inset: 0"),
    ];
    assert_change("overflow", &items);
    // The float moves the third box. Without a change of its own, the second one starts to be
    // on the screen because of it.
    let float = |width| format!("float: left; height: 20px; width: {width}px");
    let items = [
        (None, &*float(20), &*float(40)),
        same(
            None,
            "width: 50px; height: 20px; transform: translate(-75px, 20px)",
        ),
        same(Some(1), "display: flow-root; width: 10px"),
        same(Some(2), "width: 50px; height: 20px"),
    ];
    assert_change("overflow of a box that stays the same", &items);
}

/// The text of `::before` is built again with the inline content around its box
#[test]
fn generated_text_stays_when_the_content_around_it_changes() {
    for display in [
        "inline-block; width: 60px; position: relative",
        "flex; width: 60px; position: relative",
        "block; width: 60px; position: absolute",
    ] {
        let mut change = Change {
            items: Vec::new(),
            widths: [400; 2],
            one_by_one: false,
        };
        for (class, before, after) in [
            (
                "p",
                &*format!("display: {display}"),
                &*format!("display: {display}"),
            ),
            ("", "display: inline-block", "display: none"),
        ] {
            change.items.push(Item {
                parents: [None; 2],
                tag: "span",
                texts: [""; 2],
                class,
                styles: [Some(vec![before.into()]), Some(vec![after.into()])],
            });
        }
        change.check(display);
    }
}

/// A box that is no longer out of flow must not keep a containing block that is gone
#[test]
fn an_anonymous_containing_block_goes_away() {
    let mut change = Change {
        items: Vec::new(),
        widths: [400; 2],
        one_by_one: true,
    };
    let mut push = |parent, tag, before: &str, after: &str| {
        change.items.push(Item {
            parents: [parent; 2],
            tag,
            texts: [""; 2],
            class: "",
            styles: [Some(vec![before.into()]), Some(vec![after.into()])],
        });
    };
    push(None, "span", "", "");
    push(Some(0), "span", "", "position: relative");
    push(Some(1), "div", "position: absolute", "");
    push(Some(0), "div", "", "");
    change.check("anonymous");
}
