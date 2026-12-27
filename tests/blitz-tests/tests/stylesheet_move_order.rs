//! Moving a connected `<style>`/`<link>`, or an ancestor of it, changes its place in tree
//! order and therefore in the cascade (CSS Cascade 4 § 6.4). The sheet itself stays the
//! same object, so its CSSOM state (disabled flag, inserted rules) is kept.

use blitz_dom::{BaseDocument, CopyStyleGetters, DocumentConfig, NodeId, QualName, local_name, ns};
use blitz_html::{HtmlDocument, HtmlProvider};
use std::sync::Arc;

fn load(html: &str) -> BaseDocument {
    let config = DocumentConfig {
        html_parser_provider: Some(Arc::new(HtmlProvider) as _),
        ..Default::default()
    };
    let mut doc = HtmlDocument::from_html(html, config).into_inner();
    doc.resolve_at_time_origin();
    doc
}

fn query(doc: &BaseDocument, selector: &str) -> NodeId {
    doc.query_selector(selector).unwrap().unwrap()
}

/// The (r, g, b) components of the computed `color` of the element matching `selector`, in 0..=255.
fn color(doc: &BaseDocument, selector: &str) -> [u8; 3] {
    let id = query(doc, selector);
    let color = doc
        .get_node(id)
        .unwrap()
        .primary_styles()
        .unwrap()
        .clone_color();
    let c = color.raw_components();
    [c[0], c[1], c[2]].map(|v| (v * 255.0).round() as u8)
}

/// Create a detached `<style>` element which already owns a sheet with `css`
fn create_style(doc: &mut BaseDocument, css: &str) -> NodeId {
    let mut mutator = doc.mutate();
    let style =
        mutator.create_element(QualName::new(None, ns!(html), local_name!("style")), vec![]);
    let text = mutator.create_text_node(css);
    mutator.append_children(style, &[text]);
    style
}

#[test]
fn moving_first_sheet_to_the_end_wins() {
    let mut doc = load(
        "<html><head><style id=a>#t{color:rgb(1,1,1)}</style>\
         <style id=b>#t{color:rgb(2,2,2)}</style></head><body><p id=t>t</p></body></html>",
    );
    assert_eq!(color(&doc, "#t"), [2, 2, 2]);

    // Within `<head>`
    let (head, a, b) = (query(&doc, "head"), query(&doc, "#a"), query(&doc, "#b"));
    doc.mutate().append_children(head, &[a]);
    doc.resolve_at_time_origin();
    assert_eq!(color(&doc, "#t"), [1, 1, 1]);

    // From `<head>` to `<body>`
    let body = query(&doc, "body");
    doc.mutate().append_children(body, &[b]);
    doc.resolve_at_time_origin();
    assert_eq!(color(&doc, "#t"), [2, 2, 2]);
}

#[test]
fn moving_later_sheet_to_the_front_loses() {
    let mut doc = load(
        "<html><head><style id=a>#t{color:rgb(1,1,1)}</style></head>\
         <body><p id=t>t</p><style id=b>#t{color:rgb(2,2,2)}</style></body></html>",
    );
    assert_eq!(color(&doc, "#t"), [2, 2, 2]);

    // From `<body>` to `<head>`
    let (a, b) = (query(&doc, "#a"), query(&doc, "#b"));
    doc.mutate().insert_nodes_before(a, &[b]);
    doc.resolve_at_time_origin();
    assert_eq!(color(&doc, "#t"), [1, 1, 1]);
}

/// Three sheets, two of them in a container. Each element shows the order of one pair:
/// `#ab` that of `a` and `b`, and so on.
fn load_container() -> BaseDocument {
    load(
        "<html><body><p id=ab>t</p><p id=ac>t</p><p id=bc>t</p>\
         <div id=box><div><style id=a>#ab,#ac{color:rgb(1,1,1)}</style></div>\
         <style id=b>#ab,#bc{color:rgb(2,2,2)}</style></div>\
         <style id=c>#ac,#bc{color:rgb(3,3,3)}</style></body></html>",
    )
}

fn pairs(doc: &BaseDocument) -> [u8; 3] {
    ["#ab", "#ac", "#bc"].map(|selector| color(doc, selector)[0])
}

#[test]
fn moving_container_keeps_the_mutual_order_of_its_sheets() {
    let mut doc = load_container();
    assert_eq!(pairs(&doc), [2, 3, 3]);

    // Forwards across `c`
    let (body, container, c) = (query(&doc, "body"), query(&doc, "#box"), query(&doc, "#c"));
    doc.mutate().append_children(body, &[container]);
    doc.resolve_at_time_origin();
    assert_eq!(pairs(&doc), [2, 1, 2]);

    // Backwards across `c`
    doc.mutate().insert_nodes_before(c, &[container]);
    doc.resolve_at_time_origin();
    assert_eq!(pairs(&doc), [2, 3, 3]);
}

#[test]
fn moving_several_sheets_in_one_call() {
    let mut doc = load_container();
    let (body, a, b) = (query(&doc, "body"), query(&doc, "#a"), query(&doc, "#b"));
    doc.mutate().append_children(body, &[b, a]);
    doc.resolve_at_time_origin();
    assert_eq!(pairs(&doc), [1, 1, 2]);
}

#[test]
fn moving_one_sheet_leaves_the_order_of_the_others() {
    let mut doc = load_container();
    let (body, b) = (query(&doc, "body"), query(&doc, "#b"));
    doc.mutate().prepend_nodes(body, &[b]);
    doc.resolve_at_time_origin();
    assert_eq!(pairs(&doc), [1, 3, 3]);

    doc.mutate().append_children(body, &[b]);
    doc.resolve_at_time_origin();
    assert_eq!(pairs(&doc), [2, 3, 2]);
}

/// The other mutation methods that can move a connected node
#[test]
fn other_ways_to_move_a_sheet() {
    type Move = fn(&mut BaseDocument, NodeId, NodeId);
    let moves: [(&str, Move); 6] = [
        ("insert_nodes_after", |doc, a, c| {
            doc.mutate().insert_nodes_after(c, &[a])
        }),
        ("after_node", |doc, a, c| doc.mutate().after_node(c, &[a])),
        ("replace_node_with", |doc, a, _| {
            let last = query(doc, "#last");
            doc.mutate().replace_node_with(last, &[a])
        }),
        ("replace_with_nodes", |doc, a, _| {
            let last = query(doc, "#last");
            doc.mutate().replace_with_nodes(last, &[a])
        }),
        ("replace_children", |doc, a, _| {
            let last = query(doc, "#last");
            doc.mutate().replace_children(last, &[a])
        }),
        ("reparent_children", |doc, a, _| {
            let first = doc.get_node(a).unwrap().parent.unwrap();
            let last = query(doc, "#last");
            doc.mutate().reparent_children(first, last)
        }),
    ];
    for (name, move_sheet) in moves {
        let mut doc = load(
            "<html><body><p id=t>t</p><div><style id=a>#t{color:rgb(1,1,1)}</style></div>\
             <style id=c>#t{color:rgb(3,3,3)}</style><div id=last></div></body></html>",
        );
        assert_eq!(color(&doc, "#t"), [3, 3, 3]);
        let (a, c) = (query(&doc, "#a"), query(&doc, "#c"));
        move_sheet(&mut doc, a, c);
        doc.resolve_at_time_origin();
        assert_eq!(color(&doc, "#t"), [1, 1, 1], "{name}");
    }
}

#[test]
fn moved_sheet_keeps_its_cssom_state() {
    let mut doc = load(
        "<html><head><style id=a>#t{color:rgb(1,1,1)}</style>\
         <style id=b>#t{color:rgb(2,2,2)}</style></head>\
         <body><p id=t>t</p><p id=u>u</p></body></html>",
    );
    let (body, a) = (query(&doc, "body"), query(&doc, "#a"));
    doc.stylesheet_insert_rule(a, &[], "#u{color:rgb(5,5,5)}", 1)
        .unwrap();
    doc.set_stylesheet_disabled(a, true);
    let generation = doc.stylesheet_generation();

    doc.mutate().append_children(body, &[a]);
    doc.resolve_at_time_origin();
    assert!(doc.stylesheet_disabled(a));
    assert_eq!(color(&doc, "#t"), [2, 2, 2]);
    // The rules cached by CSSOM wrappers are not stale
    assert_eq!(doc.stylesheet_generation(), generation);

    doc.set_stylesheet_disabled(a, false);
    doc.resolve_at_time_origin();
    assert_eq!(doc.stylesheet_rule_count(a, &[]), Some(2));
    assert_eq!(color(&doc, "#t"), [1, 1, 1]);
    assert_eq!(color(&doc, "#u"), [5, 5, 5]);
}

/// The moved sheet matches nothing itself, but it orders the layers of the other sheet
#[test]
fn moving_a_layer_statement_reorders_layers() {
    let mut doc = load(
        "<html><head><style id=a>@layer y, x;</style>\
         <style id=b>@layer x{#t{color:rgb(1,1,1)}} @layer y{#t{color:rgb(2,2,2)}}</style></head>\
         <body><p id=t>t</p></body></html>",
    );
    assert_eq!(color(&doc, "#t"), [1, 1, 1]);

    let (body, a) = (query(&doc, "body"), query(&doc, "#a"));
    doc.mutate().append_children(body, &[a]);
    doc.resolve_at_time_origin();
    assert_eq!(color(&doc, "#t"), [2, 2, 2]);
}

#[test]
fn moving_a_subtree_without_sheets_keeps_the_order() {
    let mut doc = load_container();
    let (body, ab) = (query(&doc, "body"), query(&doc, "#ab"));
    doc.mutate().append_children(body, &[ab]);
    assert!(!doc.stylist().stylesheets_have_changed());
    doc.resolve_at_time_origin();
    assert_eq!(pairs(&doc), [2, 3, 3]);
}

/// A clone gets a sheet of its own, so dropping it leaves the original's sheet in place
#[test]
fn moving_a_sheet_after_dropping_its_clone() {
    let mut doc = load(
        "<html><head><style id=a>#t{color:rgb(1,1,1)}</style></head>\
         <body><p id=t>t</p></body></html>",
    );
    let (body, a) = (query(&doc, "body"), query(&doc, "#a"));
    let clone = doc.deep_clone_node(a);
    doc.mutate().remove_and_drop_node(clone);

    doc.mutate().append_children(body, &[a]);
    doc.resolve_at_time_origin();
    assert_eq!(color(&doc, "#t"), [1, 1, 1]);
}

/// The place of `a` in the cascade counts as soon as it is inserted, not only once the
/// mutator is flushed
#[test]
fn moving_a_sheet_next_to_one_inserted_by_the_same_mutator() {
    let mut doc = load(
        "<html><body><p id=t>t</p>\
         <div id=d><style id=b>#t{color:rgb(2,2,2)}</style><style>#x{color:red}</style></div>\
         <style>#t{color:rgb(3,3,3)}</style></body></html>",
    );
    let a = create_style(&mut doc, "#a{color:red}");
    let (d, b) = (query(&doc, "#d"), query(&doc, "#b"));

    let mut mutator = doc.mutate();
    mutator.append_children(d, &[a]);
    mutator.insert_nodes_before(a, &[b]);
    drop(mutator);
    doc.resolve_at_time_origin();
    assert_eq!(color(&doc, "#t"), [3, 3, 3]);
}

/// The sheets are updated in an unspecified order, so use enough of them to make a lucky
/// order improbable
#[test]
fn inserting_several_nodes_that_already_own_sheets() {
    let mut doc = load(
        "<html><head></head><body><p id=t>t</p>\
         <style>#t{color:rgb(1,1,1)}</style></body></html>",
    );
    let head = query(&doc, "head");
    let styles: Vec<NodeId> = (0..8)
        .map(|_| create_style(&mut doc, "#t{color:rgb(9,9,9)}"))
        .collect();
    doc.mutate().append_children(head, &styles);
    doc.resolve_at_time_origin();
    assert_eq!(color(&doc, "#t"), [1, 1, 1]);
}

/// Inserting a node into its own subtree is invalid, and must not make a cycle
#[test]
fn inserting_a_node_into_its_own_subtree_does_nothing() {
    let mut doc = load_container();
    let (body, container, a) = (query(&doc, "body"), query(&doc, "#box"), query(&doc, "#a"));
    doc.mutate().append_children(a, &[container]);
    doc.mutate().append_children(container, &[container]);
    // These detach the nodes before they insert them, and must not lose them either
    let children = doc.get_node(body).unwrap().children.clone();
    doc.mutate().reparent_children(body, a);
    doc.mutate().replace_children(a, &[container]);
    doc.mutate().prepend_nodes(a, &[container]);
    let text = doc.get_node(a).unwrap().children[0];
    doc.mutate().before_node(text, &[container]);
    doc.mutate().after_node(text, &[container]);
    doc.mutate().replace_with_nodes(text, &[container]);
    doc.resolve_at_time_origin();
    assert_eq!(doc.get_node(body).unwrap().children, children);
    assert_eq!(doc.get_node(a).unwrap().children, [text]);
    assert_eq!(doc.get_node(container).unwrap().parent, Some(body));
    assert_eq!(pairs(&doc), [2, 3, 3]);
}
