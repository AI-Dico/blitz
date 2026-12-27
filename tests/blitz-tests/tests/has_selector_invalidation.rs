//! `:has()` re-matches after the DOM changes (Selectors 4 §4.5).
//!
//! Changes inside a `:has()` argument (an element state, an attribute, or an
//! inserted or removed element) invalidate the anchor through Stylo's relative
//! selector invalidation, so the anchor's style follows without restyling the
//! rest of the document.

use blitz_dom::{LocalName, NodeId, QualName, ns};
use blitz_test_harness::Harness;
use style::color::AbsoluteColor;
use style::properties::ComputedValues;
use style::servo_arc::Arc;

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 128, 0];

fn styles_of(harness: &Harness, selector: &str) -> Arc<ComputedValues> {
    let id = harness.node(selector);
    let doc = harness.base();
    let styles = doc.get_node(id).unwrap().primary_styles().unwrap();
    (*styles).clone()
}

fn background_of(harness: &Harness, selector: &str) -> [u8; 3] {
    let c = styles_of(harness, selector)
        .get_background()
        .background_color
        .resolve_to_absolute(&AbsoluteColor::BLACK)
        .components;
    [c.0, c.1, c.2].map(|v| (v * 255.0).round() as u8)
}

fn page(body: &str) -> Harness {
    Harness::from_html(&format!(
        "<html><head><style>\
         div {{ background-color: rgb(255, 0, 0); width: 100px; height: 20px; }} \
         .a:has(input:checked) {{ background-color: rgb(0, 128, 0); }} \
         .b:has(> .x) {{ background-color: rgb(0, 128, 0); }} \
         .c:has(+ .x) {{ background-color: rgb(0, 128, 0); }} \
         .d:has(.x) {{ background-color: rgb(0, 128, 0); }} \
         </style></head><body>{body}</body></html>"
    ))
}

fn qual_name(name: &str) -> QualName {
    QualName::new(None, ns!(html), LocalName::from(name))
}

fn attr_name(name: &str) -> QualName {
    QualName::new(None, ns!(), LocalName::from(name))
}

fn create_x(harness: &mut Harness, tag: &str) -> NodeId {
    let mut doc = harness.base_mut();
    let mut mutator = doc.mutate();
    let id = mutator.create_element(qual_name(tag), Vec::new());
    mutator.set_attribute(id, attr_name("class"), "x");
    id
}

#[test]
fn has_rematches_after_a_state_change() {
    let mut harness = page(
        "<div id=anchor class=a><input id=box type=checkbox></div>\
         <div id=other></div>",
    );
    assert_eq!(background_of(&harness, "#anchor"), RED);
    let other = styles_of(&harness, "#other");

    harness.click("#box");
    assert_eq!(background_of(&harness, "#anchor"), GREEN);

    harness.click("#box");
    assert_eq!(background_of(&harness, "#anchor"), RED);

    // Only the anchor is invalidated: an unrelated element keeps its style.
    assert!(Arc::ptr_eq(&other, &styles_of(&harness, "#other")));
}

#[test]
fn has_rematches_after_an_attribute_change() {
    let mut harness = page("<div id=anchor class=b><span id=child></span></div>");
    assert_eq!(background_of(&harness, "#anchor"), RED);
    let child = harness.node("#child");

    harness
        .base_mut()
        .mutate()
        .set_attribute(child, attr_name("class"), "x");
    harness.pump();
    assert_eq!(background_of(&harness, "#anchor"), GREEN);

    harness
        .base_mut()
        .mutate()
        .clear_attribute(child, attr_name("class"));
    harness.pump();
    assert_eq!(background_of(&harness, "#anchor"), RED);
}

#[test]
fn has_rematches_after_inserting_and_removing_a_child() {
    let mut harness = page("<div id=anchor class=b><span></span></div><div id=other></div>");
    assert_eq!(background_of(&harness, "#anchor"), RED);
    let other = styles_of(&harness, "#other");
    let anchor = harness.node("#anchor");

    let x = create_x(&mut harness, "span");
    harness.base_mut().mutate().append_children(anchor, &[x]);
    harness.pump();
    assert_eq!(background_of(&harness, "#anchor"), GREEN);

    harness.base_mut().mutate().remove_node(x);
    harness.pump();
    assert_eq!(background_of(&harness, "#anchor"), RED);

    assert!(Arc::ptr_eq(&other, &styles_of(&harness, "#other")));
}

#[test]
fn has_rematches_after_inserting_and_removing_a_descendant() {
    let mut harness = page("<div id=anchor class=d><span><span id=parent></span></span></div>");
    assert_eq!(background_of(&harness, "#anchor"), RED);
    let parent = harness.node("#parent");

    let x = create_x(&mut harness, "span");
    harness.base_mut().mutate().append_children(parent, &[x]);
    harness.pump();
    assert_eq!(background_of(&harness, "#anchor"), GREEN);

    harness.base_mut().mutate().remove_node(x);
    harness.pump();
    assert_eq!(background_of(&harness, "#anchor"), RED);
}

#[test]
fn has_rematches_after_inserting_and_removing_a_sibling() {
    let mut harness = page("<div id=anchor class=c></div><p></p>");
    assert_eq!(background_of(&harness, "#anchor"), RED);
    let anchor = harness.node("#anchor");

    let x = create_x(&mut harness, "p");
    harness.base_mut().mutate().insert_nodes_after(anchor, &[x]);
    harness.pump();
    assert_eq!(background_of(&harness, "#anchor"), GREEN);

    harness.base_mut().mutate().remove_node(x);
    harness.pump();
    assert_eq!(background_of(&harness, "#anchor"), RED);
}

#[test]
fn has_rematches_a_nested_negated_has_after_a_state_change() {
    // hx-native issue #44: a box is ticked only when it holds an icon and no
    // unchecked input.
    let mut harness = Harness::from_html(
        "<html><head><style>\
         .box { background-color: rgb(255, 0, 0); width: 100px; height: 20px; } \
         .ck .box:has(svg):not(:has(input:not(:checked))) { background-color: rgb(0, 128, 0); } \
         </style></head><body><div class=ck><div id=anchor class=box>\
         <input id=box type=checkbox><svg width=10 height=10></svg></div></div></body></html>",
    );
    assert_eq!(background_of(&harness, "#anchor"), RED);

    harness.click("#box");
    assert_eq!(background_of(&harness, "#anchor"), GREEN);

    harness.click("#box");
    assert_eq!(background_of(&harness, "#anchor"), RED);
}

#[test]
fn has_rematches_after_an_attribute_change_then_a_removal_or_move() {
    let mut harness = page(
        "<div id=removed class=d><span><span id=x1 class=x></span></span></div>\
         <div id=moved class=d><span><span id=x2 class=x></span></span></div>",
    );
    assert_eq!(background_of(&harness, "#removed"), GREEN);
    assert_eq!(background_of(&harness, "#moved"), GREEN);
    let (x1, x2) = (harness.node("#x1"), harness.node("#x2"));
    let body = harness.node("body");

    // Both in one batch: the anchor must be found before the element leaves it.
    {
        let mut doc = harness.base_mut();
        let mut mutator = doc.mutate();
        mutator.clear_attribute(x1, attr_name("class"));
        mutator.remove_node(x1);
        mutator.clear_attribute(x2, attr_name("class"));
        mutator.append_children(body, &[x2]);
    }
    harness.pump();
    assert_eq!(background_of(&harness, "#removed"), RED);
    assert_eq!(background_of(&harness, "#moved"), RED);
}

#[test]
fn has_rematches_after_an_attribute_change_on_an_inserted_element() {
    let mut harness = page("<div id=anchor class=d><span id=parent></span></div>");
    assert_eq!(background_of(&harness, "#anchor"), RED);
    let parent = harness.node("#parent");

    // The element has never been styled when its class is set.
    {
        let mut doc = harness.base_mut();
        let mut mutator = doc.mutate();
        let span = mutator.create_element(qual_name("span"), Vec::new());
        mutator.append_children(parent, &[span]);
        mutator.set_attribute(span, attr_name("class"), "x");
    }
    harness.pump();
    assert_eq!(background_of(&harness, "#anchor"), GREEN);
}

#[test]
fn has_rematches_after_inserting_several_siblings_between() {
    let mut harness = page("<div id=anchor class=c></div><p class=x></p>");
    assert_eq!(background_of(&harness, "#anchor"), GREEN);
    let anchor = harness.node("#anchor");

    {
        let mut doc = harness.base_mut();
        let mut mutator = doc.mutate();
        let nodes = [
            mutator.create_element(qual_name("p"), Vec::new()),
            mutator.create_element(qual_name("p"), Vec::new()),
        ];
        mutator.insert_nodes_after(anchor, &nodes);
    }
    harness.pump();
    assert_eq!(background_of(&harness, "#anchor"), RED);
}

#[test]
fn has_rematches_when_matching_siblings_are_inserted_together() {
    let mut harness = page("<div class=d id=anchor><section id=list></section></div>");
    let list = harness.node("#list");
    assert_eq!(background_of(&harness, "#anchor"), RED);
    let nodes = [
        create_x(&mut harness, "span"),
        create_x(&mut harness, "span"),
    ];
    harness.base_mut().mutate().append_children(list, &nodes);
    harness.pump();
    assert_eq!(background_of(&harness, "#anchor"), GREEN);
}

#[test]
fn has_rematches_when_matching_siblings_are_cleared_together() {
    for (survivor, expected) in [("", RED), ("<b class=x></b>", GREEN)] {
        let mut harness = page(&format!(
            "<div class=d id=anchor>{survivor}<section id=list>\
             <span class=x></span>text<span class=x></span></section></div>"
        ));
        let list = harness.node("#list");
        assert_eq!(background_of(&harness, "#anchor"), GREEN);
        harness
            .base_mut()
            .mutate()
            .remove_and_drop_all_children(list);
        harness.pump();
        assert_eq!(background_of(&harness, "#anchor"), expected);
    }
}

#[test]
fn has_rematches_adjacent_siblings_within_a_changed_range() {
    let mut harness = Harness::from_html(
        "<style>#anchor {background:red} #anchor:has(.x + .x) {background:green}</style>\
         <div id=anchor><section id=list><i></i></section></div>",
    );
    let list = harness.node("#list");
    assert_eq!(background_of(&harness, "#anchor"), RED);
    let nodes = [
        create_x(&mut harness, "span"),
        create_x(&mut harness, "span"),
    ];
    harness.base_mut().mutate().append_children(list, &nodes);
    harness.pump();
    assert_eq!(background_of(&harness, "#anchor"), GREEN);
    harness
        .base_mut()
        .mutate()
        .remove_and_drop_all_children(list);
    harness.pump();
    assert_eq!(background_of(&harness, "#anchor"), RED);
}

fn compare_change(css: &str, before: &str, after: &str, change: impl FnOnce(&mut Harness)) {
    let parse = |body: &str| {
        Harness::from_html(&format!(
            "<!doctype html><style>#anchor{{background:red}}{css}{{background:green}}</style>{body}"
        ))
    };
    let mut incremental = parse(before);
    let fresh = parse(after);
    let expected = background_of(&fresh, "#anchor");
    assert_ne!(background_of(&incremental, "#anchor"), expected, "{css}");
    change(&mut incremental);
    incremental.pump();
    assert_eq!(background_of(&incremental, "#anchor"), expected, "{css}");
}

fn two_rules(insert: bool) {
    let body = |children: &str| {
        format!("<div id=anchor><p class=a></p><section id=list>{children}</section></div>")
    };
    compare_change(
        "#anchor:has(.a){color:blue} #anchor:has(.b)",
        &body("<i id=i></i>"),
        &body(if insert {
            "<i id=i></i><span class=b></span>"
        } else {
            "<i id=i class=b></i>"
        }),
        |h| {
            let (list, i) = (h.node("#list"), h.node("#i"));
            let mut doc = h.base_mut();
            let mut m = doc.mutate();
            if insert {
                let b = m.create_element(qual_name("span"), vec![]);
                m.set_attribute(b, attr_name("class"), "b");
                m.append_children(list, &[b]);
            } else {
                m.set_attribute(i, attr_name("class"), "b");
            }
        },
    );
}

#[test]
fn filtered_insert() {
    two_rules(true);
}

#[test]
fn filtered_class() {
    two_rules(false);
}

#[test]
fn hidden_checked() {
    let body = |state: &str| {
        format!(
            "<div style='display:none'><input type=checkbox id=t {state}></div><label for=t>x</label><p id=anchor></p>"
        )
    };
    compare_change(
        "body:has(#t:checked) #anchor",
        &body(""),
        &body("checked"),
        |h| {
            let t = h.node("#t");
            h.base_mut().mutate().set_input_checked(t, true);
        },
    );
}

#[test]
fn inserted_checked() {
    compare_change(
        "#anchor:has(:checked)",
        "<div id=anchor><span id=s></span></div>",
        "<div id=anchor><span id=s><input type=checkbox checked></span></div>",
        |h| {
            let s = h.node("#s");
            let mut doc = h.base_mut();
            let mut m = doc.mutate();
            let input = m.create_element(qual_name("input"), vec![]);
            m.set_attribute(input, attr_name("type"), "checkbox");
            m.append_children(s, &[input]);
            m.set_input_checked(input, true);
        },
    );
}

#[test]
fn unchecked_then_removed() {
    compare_change(
        "#anchor:has(:checked)",
        "<div id=anchor><span><input id=t type=checkbox checked></span></div>",
        "<div id=anchor><span></span></div>",
        |h| {
            let t = h.node("#t");
            let mut doc = h.base_mut();
            let mut m = doc.mutate();
            m.set_input_checked(t, false);
            m.remove_node(t);
        },
    );
}

fn list(children: &str) -> String {
    format!("<div id=anchor><section><ul id=list>{children}</ul></section></div>")
}

#[test]
fn empty_append_element() {
    compare_change(
        "#anchor:has(#list:empty)",
        &list(""),
        &list("<li></li>"),
        |h| {
            let list = h.node("#list");
            let mut doc = h.base_mut();
            let mut m = doc.mutate();
            let li = m.create_element(qual_name("li"), vec![]);
            m.append_children(list, &[li]);
        },
    );
}

#[test]
fn empty_append_text() {
    compare_change("#anchor:has(#list:empty)", &list(""), &list("x"), |h| {
        let list = h.node("#list");
        let mut doc = h.base_mut();
        let mut m = doc.mutate();
        let text = m.create_text_node("x");
        m.append_children(list, &[text]);
    });
}

#[test]
fn empty_clear() {
    compare_change(
        "#anchor:has(#list:empty)",
        &list("<li></li>"),
        &list(""),
        |h| {
            let list = h.node("#list");
            h.base_mut().mutate().remove_and_drop_all_children(list);
        },
    );
}

#[test]
fn empty_edit_text() {
    compare_change("#anchor:has(#list:empty)", &list("x"), &list(""), |h| {
        let list = h.node("#list");
        let text = h.base().get_node(list).unwrap().children[0];
        h.base_mut().mutate().set_node_text(text, "");
    });
}

#[test]
fn last_child_append() {
    compare_change(
        "#anchor:has(.sel:last-child)",
        &list("<li class=sel></li>"),
        &list("<li class=sel></li><li></li>"),
        |h| {
            let list = h.node("#list");
            let mut doc = h.base_mut();
            let mut m = doc.mutate();
            let li = m.create_element(qual_name("li"), vec![]);
            m.append_children(list, &[li]);
        },
    );
}

#[test]
fn nth_child_prepend() {
    compare_change(
        "#anchor:has(.sel:nth-child(2n))",
        &list("<li class=sel></li>"),
        &list("<li></li><li class=sel></li>"),
        |h| {
            let list = h.node("#list");
            let mut doc = h.base_mut();
            let mut m = doc.mutate();
            let li = m.create_element(qual_name("li"), vec![]);
            m.prepend_nodes(list, &[li]);
        },
    );
}

#[test]
fn matching_pair_prepend() {
    compare_change(
        "#anchor:has(.x)",
        &list("<i></i>"),
        &list("<span class=x></span><span class=x></span><i></i>"),
        |h| {
            let list = h.node("#list");
            let pair = [create_x(h, "span"), create_x(h, "span")];
            h.base_mut().mutate().prepend_nodes(list, &pair);
        },
    );
}

#[test]
fn hidden_disabled() {
    compare_change(
        "#anchor:has(:disabled)",
        "<div id=anchor><div hidden><input id=t></div></div>",
        "<div id=anchor><div hidden><input id=t disabled></div></div>",
        |h| {
            let t = h.node("#t");
            h.base_mut()
                .mutate()
                .set_attribute(t, attr_name("disabled"), "");
        },
    );
}

#[test]
fn hidden_placeholder() {
    compare_change(
        "#anchor:has(:placeholder-shown)",
        "<div id=anchor><div hidden><input id=t placeholder=x></div></div>",
        "<div id=anchor><div hidden><input id=t placeholder=x value=x></div></div>",
        |h| {
            let t = h.node("#t");
            h.base_mut()
                .mutate()
                .set_attribute(t, attr_name("value"), "x");
        },
    );
}

#[test]
fn empty_append_to_text() {
    compare_change("#anchor:has(#list:empty)", &list(""), &list("x"), |h| {
        let list = h.node("#list");
        let text = h.base_mut().mutate().create_text_node("");
        h.base_mut().mutate().append_children(list, &[text]);
        h.pump();
        h.base_mut()
            .mutate()
            .append_text_to_node(text, "x")
            .unwrap();
    });
}

#[test]
fn sibling_subtree_removed() {
    compare_change(
        "#anchor:has(~ .a .b)",
        "<div id=anchor></div><input class=b><div class='a b' id=s><div class=b></div></div>",
        "<div id=anchor></div><input class=b>",
        |h| {
            let s = h.node("#s");
            h.base_mut().mutate().remove_node(s);
        },
    );
}

#[test]
fn sibling_subtree_inserted() {
    compare_change(
        "#anchor:has(~ .a .b)",
        "<div id=anchor></div><input class=b>",
        "<div id=anchor></div><input class=b><div class='a b' id=s><div class=b></div></div>",
        |h| {
            let body = h.node("body");
            let mut doc = h.base_mut();
            let mut m = doc.mutate();
            let s = m.create_element(qual_name("div"), vec![]);
            let b = m.create_element(qual_name("div"), vec![]);
            m.set_attribute(s, attr_name("class"), "a b");
            m.set_attribute(b, attr_name("class"), "b");
            m.append_children(s, &[b]);
            m.append_children(body, &[s]);
        },
    );
}

/// Long lists take the path that restyles the anchors instead of asking for each sibling.
#[test]
fn index_change_in_a_long_list() {
    // Only the marked item can match, so inserting or removing a plain one reaches the anchor
    // through the changed index alone. White space between the items is no element.
    let page = |items: usize, first_marked: bool| {
        let plain = "<li></li>\n".repeat(items - 1);
        let items = if first_marked {
            format!("<li class=t></li>\n{plain}")
        } else {
            format!("{plain}<li class=t></li>")
        };
        format!(
            "<div class=w><div id=before></div><div id=pre><ul id=list>{items}</ul></div>\
             <div id=anchor><p id=inside></p></div></div>"
        )
    };
    // The anchor holds the list, precedes it, or is not the subject itself.
    for (css, subject) in [
        (".w:has(.t:NTH)", ".w"),
        ("#list:has(> .t:NTH)", "#list"),
        ("#before:has(~ div .t:NTH)", "#before"),
        ("li:has(~ .t:NTH), li:has(~ li ~ .t:NTH)", "li:nth-child(2)"),
        ("#pre:has(.t:NTH) ~ #anchor", "#anchor"),
        (".w:has(.t:NTH) p", "#inside"),
        ("#pre:has(.t:NTH) + div p", "#inside"),
        (".w:not(:has(.t:NTH))", ".w"),
    ] {
        for from_end in [false, true] {
            if from_end && css.starts_with("li") {
                continue; // Nothing precedes the marked item.
            }
            let nth = ["nth-child(40)", "nth-last-child(40)"][usize::from(from_end)];
            let css = css.replace("NTH", nth);
            let html = |items| {
                let page = page(items, from_end);
                format!("<style>{css}{{background:rgb(0,128,0)}}</style>{page}")
            };
            let fresh = |items| background_of(&Harness::from_html(&html(items)), subject);
            let (with, without) = (fresh(40), fresh(39));
            assert_ne!(with, without, "{css}");
            let mut h = Harness::from_html(&html(40));
            assert_eq!(background_of(&h, subject), with, "{css}");
            let list = h.node("#list");
            let plain = h.node(if from_end { "li:last-child" } else { "li" });
            h.base_mut().mutate().remove_node(plain);
            h.pump();
            assert_eq!(background_of(&h, subject), without, "{css}: removed");
            let li = h
                .base_mut()
                .mutate()
                .create_element(qual_name("li"), vec![]);
            if from_end {
                h.base_mut().mutate().append_children(list, &[li]);
            } else {
                h.base_mut().mutate().prepend_nodes(list, &[li]);
            }
            h.pump();
            assert_eq!(background_of(&h, subject), with, "{css}: inserted");
        }
    }
}
