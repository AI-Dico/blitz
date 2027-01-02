//! The `overflow` of the root element, or of the first `body` if the root element has none, belongs to
//! the viewport, and the element itself is laid out, painted and scrolled as if it were `visible`
//! (css-overflow-3 §3.3). The expectations are what Chrome 143 does.

use anyrender::render_to_buffer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::node::{NodeData, NodeFlags};
use blitz_dom::{DocumentConfig, NodeId, Point, QualName, ScrollBehavior, ns, qual_name};
use blitz_html::{HtmlDocument, HtmlProvider};
use blitz_paint::paint_scene;
use blitz_test_harness::{Harness, HarnessOptions};
use blitz_traits::shell::{ColorScheme, Viewport};
use std::sync::Arc;
use std::time::{Duration, Instant};
use style::values::computed::Overflow;
use taffy::AbsoluteAxis;

const BODY: &str = "margin:0;width:100px;height:60px;";
const CONTENT: &str =
    "<div id=c style='margin-top:20px;width:300px;height:700px;background:#00f'></div>";

fn page(html: &str, body: &str) -> String {
    format!(
        "<!DOCTYPE html><html style='{html}'><body style='{BODY}{body}'>{CONTENT}</body></html>"
    )
}

fn harness(source: &str) -> Harness {
    Harness::from_html_with(
        source,
        HarnessOptions {
            width: 200,
            height: 200,
            ..Default::default()
        },
    )
}

fn unresolved(source: &str) -> HtmlDocument {
    HtmlDocument::from_html(
        source,
        DocumentConfig {
            viewport: Some(Viewport::new(200, 200, 1.0, ColorScheme::Light)),
            html_parser_provider: Some(Arc::new(HtmlProvider) as _),
            ..Default::default()
        },
    )
}

fn load(source: &str) -> HtmlDocument {
    let mut doc = unresolved(source);
    doc.resolve_at_time_origin();
    doc
}

fn id(doc: &HtmlDocument, selector: &str) -> NodeId {
    doc.query_selector(selector).unwrap().unwrap()
}

fn style(doc: &mut HtmlDocument, node: NodeId, value: &str) {
    let name = QualName::new(None, ns!(), "style".into());
    doc.mutate().set_attribute(node, name, value);
}

/// How far the viewport scrolls for a script and for the user
fn viewport_ranges(doc: &mut HtmlDocument) -> [(f64, f64); 2] {
    let root = doc.root_element().id;
    let before = doc.viewport_scroll();
    doc.scroll_to(root, 9e9, 9e9, ScrollBehavior::Instant);
    let script = doc.viewport_scroll();
    doc.set_viewport_scroll(Point::ZERO);
    doc.scroll_viewport_by(-9e9, -9e9);
    let user = doc.viewport_scroll();
    doc.set_viewport_scroll(before);
    [(script.x, script.y), (user.x, user.y)]
}

#[test]
fn overflow_of_the_body_applies_to_the_viewport() {
    let all = (100., 520.);
    for (html, body, user) in [
        ("", "", all),
        ("", "overflow:hidden", (0., 0.)),
        ("", "overflow:clip", (0., 0.)),
        ("", "overflow:auto", all),
        ("", "overflow:scroll", all),
        ("", "overflow-x:hidden", (0., 520.)),
        ("", "overflow-y:clip", (100., 0.)),
        (
            "contain:none",
            "overflow:hidden;position:relative",
            (0., 0.),
        ),
    ] {
        let mut doc = load(&page(html, body));
        let (root, node) = (doc.root_element().id, id(&doc, "body"));
        let name = format!("html {html:?}, body {body:?}");
        let rect = doc.get_client_bounding_rect(node).unwrap();
        assert_eq!(
            (rect.y, rect.height),
            (20., 60.),
            "margins collapse, {name}"
        );
        assert_eq!(
            doc.hit(150., 180.).unwrap().node_id,
            id(&doc, "#c"),
            "{name}"
        );
        assert_eq!(viewport_ranges(&mut doc), [all, user], "{name}");
        doc.scroll_to(node, 10., 10., ScrollBehavior::Instant);
        assert_eq!(*doc.get_node(node).unwrap().scroll_offset(), Point::ZERO);
        doc.scroll_to(root, 30., 40., ScrollBehavior::Instant);
        assert_eq!(doc.viewport_scroll(), Point { x: 30., y: 40. }, "{name}");
    }
}

#[test]
fn right_to_left() {
    for (body, y, hit) in [
        ("overflow-y:hidden", 20., true),
        ("overflow:hidden;contain:paint", 0., false),
    ] {
        let doc = load(&page("direction:rtl", body));
        let [b, c] = ["body", "#c"].map(|it| id(&doc, it));
        let rect = doc.get_client_bounding_rect(b).unwrap();
        assert_eq!((rect.x, rect.y), (100., y), "{body}");
        let rect = doc.get_client_bounding_rect(c).unwrap();
        assert_eq!((rect.x, rect.y), (-100., 20.), "{body}");
        for x in [20., 150.] {
            let over = doc.hit(x, 180.).is_some_and(|it| it.node_id == c);
            assert_eq!(over, hit, "{body}");
        }
    }
}

#[test]
fn overflow_of_the_body_stays_with_the_body() {
    for (html, body) in [
        ("overflow:hidden", "overflow:hidden"),
        ("overflow:auto", "overflow:hidden"),
        ("overflow-x:clip", "overflow:hidden"),
        ("contain:paint", "overflow:hidden"),
        ("contain:style", "overflow:hidden"),
        ("", "overflow:hidden;contain:paint"),
        ("", "overflow:hidden;contain:layout"),
        ("", "overflow:hidden;contain:size"),
        ("", "overflow:hidden;contain:style"),
    ] {
        let mut doc = load(&page(html, body));
        let (root, node) = (doc.root_element().id, id(&doc, "body"));
        let name = format!("html {html:?}, body {body:?}");
        let rect = doc.get_client_bounding_rect(node).unwrap();
        assert_eq!((rect.y, rect.height), (0., 60.), "{name}");
        assert_ne!(
            doc.hit(50., 100.).map(|it| it.node_id),
            Some(id(&doc, "#c"))
        );
        assert_eq!(viewport_ranges(&mut doc)[0], (0., 0.), "{name}");
        doc.scroll_to(node, 10., 10., ScrollBehavior::Instant);
        let offset = *doc.get_node(node).unwrap().scroll_offset();
        assert_eq!(offset, Point { x: 10., y: 10. }, "{name}");
        doc.scroll_to(root, 30., 40., ScrollBehavior::Instant);
        assert_eq!(doc.viewport_scroll(), Point::ZERO, "{name}");
    }
}

/// Containment that does not apply to the box does not matter, and a body without a box gives nothing.
#[test]
fn display_of_the_body() {
    let tall = "<div style='height:900px'></div>";
    for (body, user) in [
        ("display:contents;overflow:hidden", 700.),
        ("display:inline;overflow:hidden", 0.),
        ("display:inline;overflow:hidden;contain:paint", 0.),
        ("display:table;overflow:hidden;contain:size", 0.),
        ("display:table-row;overflow:hidden;contain:paint", 0.),
        ("display:table-row;overflow:hidden;contain:style", 700.),
        ("display:flex;overflow:hidden", 0.),
    ] {
        let source = format!("<!DOCTYPE html><body style='margin:0;{body}'>{tall}</body>");
        let [script, by_user] = viewport_ranges(&mut load(&source));
        assert_eq!((script.1, by_user.1), (700., user), "{body}");
    }
}

#[test]
fn a_root_without_a_box_gives_nothing() {
    let used = |html: &str| {
        let doc = load(&page(html, "overflow:hidden"));
        // Styles are only computed for what is displayed, unless it has been before.
        let node = doc.get_node(id(&doc, "body")).unwrap();
        (
            node.used_overflow().x,
            node.flags.contains(NodeFlags::OVERFLOW_ON_VIEWPORT),
        )
    };
    assert_eq!(used(""), (Overflow::Visible, true));
    assert!(!used("display:none").1);
}

/// `overscroll-behavior` and `touch-action` go by what scrolls.
#[test]
fn the_body_is_not_part_of_the_scroll_chain() {
    let mut h = harness(&page("", "overflow:auto;overscroll-behavior:none"));
    h.wheel_at(50., 50., 0., -30.);
    assert_eq!(h.base().viewport_scroll().y, 30.);
    for name in ["html", "body"] {
        let node = h.node(name);
        let node = h.base().get_node(node).map(|it| {
            [AbsoluteAxis::Horizontal, AbsoluteAxis::Vertical].map(|axis| it.wants_scrollbar(axis))
        });
        assert_eq!(node, Some([false; 2]), "{name}");
    }

    let mut h = harness(&page("touch-action:none", "overflow:auto"));
    h.touch_down(0, 50., 190.);
    for y in [170., 150., 130.] {
        h.touch_move(0, 50., y);
    }
    h.touch_up(0, 50., 130.);
    h.touch_down(0, 90., 50.);
    for x in [70., 50., 30.] {
        h.touch_move(0, x, 50.);
    }
    assert_eq!(h.base().viewport_scroll(), Point::ZERO);
}

/// A body that does not clip leaves its positioned boxes to the root element, which paints them above
/// what follows.
#[test]
fn positioned_boxes_in_the_body_are_above_its_siblings() {
    let mut doc = unresolved(
        "<!DOCTYPE html><body style='margin:0;height:50px;overflow:hidden'><div id=inner style='position:relative;height:50px'></div></body>",
    );
    let root = doc.root_element().id;
    let next = create(
        &mut doc,
        qual_name!("div", html),
        "next",
        "margin-top:-50px",
    );
    doc.mutate().append_children(root, &[next]);
    doc.resolve_at_time_origin();
    let rect = doc.get_client_bounding_rect(next).unwrap();
    assert_eq!((rect.y, rect.height), (20., 60.));
    assert_eq!(doc.hit(20., 30.).unwrap().node_id, id(&doc, "#inner"));

    // The paint lists of the body follow the root element, too.
    for html in ["overflow:clip", ""] {
        style(&mut doc, root, html);
        doc.resolve_at_frame_time();
    }
    assert_eq!(doc.hit(20., 30.).unwrap().node_id, id(&doc, "#inner"));
}

#[test]
fn documents_without_an_html_root() {
    for (source, script, user) in [
        (
            "<r style='overflow:hidden'><body style='overflow:auto'/></r>",
            0.,
            0.,
        ),
        (
            "<svg xmlns='http://www.w3.org/2000/svg' height='500' style='overflow:hidden'/>",
            300.,
            0.,
        ),
        (
            "<svg xmlns='http://www.w3.org/2000/svg' height='500' style='overflow:auto'/>",
            300.,
            300.,
        ),
        (
            "<html xmlns='http://www.w3.org/1999/xhtml'><body style='margin:0;overflow:hidden'><div style='height:500px'/></body></html>",
            300.,
            0.,
        ),
        (
            "<html xmlns='http://www.w3.org/1999/xhtml'><body xmlns='urn:x' style='overflow:hidden;display:block;height:50px'><div xmlns='http://www.w3.org/1999/xhtml' style='height:500px'/></body></html>",
            0.,
            0.,
        ),
        (
            "<r style='display:block'><body xmlns='http://www.w3.org/1999/xhtml' style='margin:0;overflow:hidden;height:50px'><div style='height:500px'/></body></r>",
            0.,
            0.,
        ),
    ] {
        let mut doc = HtmlDocument::from_xml(
            source,
            DocumentConfig {
                viewport: Some(Viewport::new(200, 200, 1.0, ColorScheme::Light)),
                ..Default::default()
            },
        );
        doc.resolve_at_time_origin();
        let ranges = viewport_ranges(&mut doc);
        assert_eq!((ranges[0].1, ranges[1].1), (script, user), "{source}");
    }
}

fn pixel(doc: &mut HtmlDocument, x: usize, y: usize) -> [u8; 3] {
    let buffer = render_to_buffer::<VelloCpuImageRenderer, _>(
        |scene| paint_scene(scene, doc, 1.0, 200, 200, 0, 0),
        200,
        200,
    );
    let at = (y * 200 + x) * 4;
    [buffer[at], buffer[at + 1], buffer[at + 2]]
}

#[test]
fn content_outside_the_body_is_painted() {
    const BLUE: [u8; 3] = [0, 0, 255];
    for body in [
        "overflow:hidden",
        "overflow:clip",
        "overflow-x:hidden;border-radius:9px",
    ] {
        assert_eq!(pixel(&mut load(&page("", body)), 150, 180), BLUE, "{body}");
    }
    let mut clipped = load(&page("overflow:hidden", "overflow:hidden"));
    assert_ne!(pixel(&mut clipped, 150, 180), BLUE);

    // Each nested document has a viewport of its own.
    let inner = page("", "overflow:hidden");
    let source = format!(
        "<!DOCTYPE html><body style='margin:0;overflow:auto'><iframe srcdoc=\"{inner}\" style='display:block;border:0;width:180px;height:190px'></iframe></body>"
    );
    let mut doc = load(&source);
    doc.resolve_at_frame_time();
    assert_eq!(pixel(&mut doc, 150, 180), BLUE);
}

#[test]
fn text_overflow_needs_a_body_that_clips() {
    fn has_marker(doc: &HtmlDocument) -> bool {
        let body = doc.get_node(id(doc, "body")).unwrap();
        let layout = body.element_data().unwrap().inline_layout_data.as_ref();
        layout.unwrap().text_overflow.is_some()
    }
    let mut doc = load(
        "<!DOCTYPE html><body style='margin:0;width:50px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap'>some text that is too long</body>",
    );
    assert!(!has_marker(&doc));
    let root = doc.root_element().id;
    // In the flex container the body has the same size either way, so only its damage tells layout.
    for (html, marker) in [
        ("overflow:hidden", true),
        ("", false),
        ("contain:style", true),
        ("display:flex", false),
        ("display:flex;overflow-x:clip", true),
        ("display:flex", false),
    ] {
        style(&mut doc, root, html);
        doc.resolve_at_frame_time();
        assert_eq!(has_marker(&doc), marker, "{html:?}");
    }
}

#[test]
fn a_hidden_viewport_follows_the_size_of_the_content() {
    let mut doc = load(&page("", "overflow:hidden"));
    let (root, c) = (doc.root_element().id, id(&doc, "#c"));
    doc.scroll_to(root, 0., 300., ScrollBehavior::Instant);
    style(&mut doc, c, "height:250px");
    doc.resolve_at_frame_time();
    assert_eq!(doc.viewport_scroll().y, 50.);
}

#[test]
fn sticky_boxes_in_the_body_stick_to_the_viewport() {
    for body in ["height:100%;overflow-x:hidden", "height:100%;overflow:auto"] {
        let mut doc = load(&format!(
            "<!DOCTYPE html><html style='height:100%'><body style='margin:0;{body}'><div id=t style='position:sticky;top:5px;height:20px'></div><div style='height:150px'></div></body></html>"
        ));
        // The sticky box stays in the body, which is as high as the viewport.
        let filler = id(&doc, "div + div");
        style(&mut doc, filler, "height:900px");
        doc.resolve_at_frame_time();
        let root = doc.root_element().id;
        doc.scroll_to(root, 0., 100., ScrollBehavior::Instant);
        doc.resolve_at_frame_time();
        assert_eq!(doc.viewport_scroll().y, 100., "{body}");
        let rect = doc.get_client_bounding_rect(id(&doc, "#t")).unwrap();
        assert_eq!(rect.y, 5., "{body}");
    }
}

/// A page stops the user from scrolling behind a dialog, and goes on where it was.
#[test]
fn a_hidden_viewport_stops_the_user_only() {
    for (html, body) in [
        ("", "overflow:hidden"),
        ("overflow:hidden", ""),
        ("overflow:clip", ""),
    ] {
        let mut h = harness(&page("", ""));
        let (root, node) = (h.node("html"), h.node("body"));
        h.wheel_at(50., 50., 0., -100.);
        assert_eq!(h.base().viewport_scroll().y, 100.);

        style(&mut h.doc, root, html);
        style(&mut h.doc, node, &format!("{BODY}{body}"));
        h.pump();
        assert_eq!(h.base().viewport_scroll().y, 100., "{html:?} {body:?}");
        h.wheel_at(50., 150., 0., -50.);
        h.wheel_at(50., 150., 0., 50.);
        h.touch_down(0, 50., 190.);
        for y in [170., 150., 130.] {
            h.touch_move(0, 50., y);
        }
        h.touch_up(0, 50., 130.);
        h.tick(0.05);
        assert_eq!(h.base().viewport_scroll().y, 100., "{html:?} {body:?}");

        h.base_mut()
            .scroll_to(root, 0., 300., ScrollBehavior::Instant);
        assert_eq!(h.base().viewport_scroll().y, 300.);
        h.base_mut()
            .scroll_to(root, 0., 200., ScrollBehavior::Smooth);
        for _ in 0..8 {
            h.tick(0.05);
        }
        assert_eq!(h.base().viewport_scroll().y, 200.);

        style(&mut h.doc, root, "");
        style(&mut h.doc, node, BODY);
        h.pump();
        h.wheel_at(50., 250., 0., -50.);
        assert_eq!(h.base().viewport_scroll().y, 250.);
    }
}

#[test]
fn a_fling_stops_when_the_viewport_becomes_hidden() {
    let mut h = harness(&page("", ""));
    let (root, c) = (h.node("html"), h.node("#c"));
    style(&mut h.doc, c, "height:9000px");
    h.pump();
    h.touch_down(0, 50., 190.);
    for y in [170., 150., 130., 110.] {
        h.tick(0.01);
        let scroll = h.base().viewport_scroll().y as f32;
        h.touch_move(0, 50., y + scroll);
    }
    let scroll = h.base().viewport_scroll().y as f32;
    h.touch_up(0, 50., 110. + scroll);
    let released = h.base().viewport_scroll().y;
    h.tick(0.02);
    let moving = h.base().viewport_scroll().y;
    assert!(moving > released, "no fling: {released} {moving}");
    style(&mut h.doc, root, "overflow:hidden");
    h.tick(0.02);
    let stopped = h.base().viewport_scroll().y;
    for _ in 0..5 {
        h.tick(0.02);
    }
    assert_eq!(h.base().viewport_scroll().y, stopped);
}

/// The same goes for an element: the wheel must not take back what a script has scrolled.
#[test]
fn the_user_does_not_move_a_hidden_scroller() {
    let mut h = harness(
        "<body style='margin:0'><div id=s style='overflow:hidden;width:100px;height:100px'><div style='width:900px;height:900px'></div></div><div style='height:900px'></div></body>",
    );
    let s = h.node("#s");
    h.base_mut().scroll_to(s, 70., 50., ScrollBehavior::Instant);
    h.wheel_at(50., 50., 0., -30.);
    let offset = *h.base().get_node(s).unwrap().scroll_offset();
    assert_eq!(offset, Point { x: 70., y: 50. });
    assert_eq!(h.base().viewport_scroll().y, 30.);
}

fn describe(doc: &HtmlDocument, node: NodeId) -> String {
    let element = doc.get_node(node).unwrap().element_data().unwrap();
    format!("{} {:?}", element.name.local, element.id)
}

/// Everything that depends on whose `overflow` it is: boxes, hit testing and scrolling
fn snapshot(doc: &mut HtmlDocument) -> Vec<String> {
    let mut out = vec![format!("{:?}", viewport_ranges(doc))];
    for node in doc.query_selector_all("html, body, body *").unwrap() {
        doc.scroll_to(node, 40., 40., ScrollBehavior::Instant);
        let scrolled = match node == doc.root_element().id {
            true => doc.viewport_scroll(),
            false => *doc.get_node(node).unwrap().scroll_offset(),
        };
        doc.scroll_to(node, 0., 0., ScrollBehavior::Instant);
        let rect = doc.get_client_bounding_rect(node);
        let name = describe(doc, node);
        out.push(format!("{name} {rect:?} {scrolled:?}"));
    }
    for (x, y) in [
        (50., 10.),
        (50., 50.),
        (150., 50.),
        (50., 150.),
        (150., 190.),
    ] {
        let hit = doc.hit(x, y).map(|it| it.node_id);
        let name = hit.map(|it| describe(doc, it));
        out.push(format!("({x}, {y}) {name:?}"));
    }
    out
}

const ROOT_STYLES: [&str; 5] = [
    "",
    "overflow:hidden",
    "overflow-x:clip",
    "contain:paint",
    "display:none",
];
const BODY_STYLES: [&str; 7] = [
    "",
    "overflow:hidden",
    "overflow:auto",
    "overflow-x:hidden",
    "overflow:clip",
    "overflow:hidden;contain:paint",
    "overflow:hidden;display:none",
];

#[test]
fn style_changes_match_a_fresh_document() {
    let states = || {
        ROOT_STYLES
            .iter()
            .flat_map(|h| BODY_STYLES.iter().map(move |b| (*h, *b)))
    };
    let fresh: Vec<_> = states()
        .map(|(h, b)| snapshot(&mut load(&page(h, b))))
        .collect();
    let mut doc = load(&page("", ""));
    let (root, body) = (doc.root_element().id, id(&doc, "body"));
    for (from, old) in states().enumerate() {
        for (to, new) in states().enumerate() {
            style(&mut doc, root, old.0);
            style(&mut doc, body, &format!("{BODY}{}", old.1));
            doc.resolve_at_frame_time();
            // The first of the two changes is laid out on its own, in both orders.
            if (from + to) % 2 == 0 {
                style(&mut doc, root, new.0);
                doc.resolve_at_frame_time();
                style(&mut doc, body, &format!("{BODY}{}", new.1));
            } else {
                style(&mut doc, body, &format!("{BODY}{}", new.1));
                doc.resolve_at_frame_time();
                style(&mut doc, root, new.0);
            }
            doc.resolve_at_frame_time();
            assert_eq!(snapshot(&mut doc), fresh[to], "{old:?} to {new:?}");
        }
    }
}

/// Create a body (or frameset) with a style that is its own, and the usual content
fn create(doc: &mut HtmlDocument, name: QualName, mark: &str, css: &str) -> NodeId {
    let mut m = doc.mutate();
    let node = m.create_element(name, vec![]);
    m.set_attribute(node, QualName::new(None, ns!(), "id".into()), mark);
    let style = QualName::new(None, ns!(), "style".into());
    m.set_attribute(node, style.clone(), &format!("{BODY}{css}"));
    let child = m.create_element(qual_name!("div", html), vec![]);
    m.set_attribute(child, style, "margin-top:20px;width:300px;height:100px");
    m.append_children(node, &[child]);
    node
}

#[test]
fn moved_bodies_match_a_fresh_document() {
    type Change = fn(&mut HtmlDocument, NodeId, NodeId);
    fn hidden(doc: &mut HtmlDocument, mark: &str) -> NodeId {
        create(doc, qual_name!("body", html), mark, "overflow:hidden")
    }
    // Each takes the document, the root element and its first body, and leaves the named body as the one
    // whose `overflow` applies to the viewport.
    let changes: [(&str, &str, Change); 10] = [
        ("remove", "", |doc, _, body| doc.mutate().remove_node(body)),
        ("remove and put back", "old", |doc, root, body| {
            doc.mutate().remove_node(body);
            doc.resolve_at_time_origin();
            doc.mutate().append_children(root, &[body]);
        }),
        ("replace", "new", |doc, _, body| {
            let new = hidden(doc, "new");
            doc.mutate().insert_nodes_before(body, &[new]);
            doc.mutate().remove_node(body);
        }),
        ("prepend", "new", |doc, _, body| {
            let new = hidden(doc, "new");
            doc.mutate().insert_nodes_before(body, &[new]);
        }),
        ("append", "old", |doc, root, _| {
            let new = hidden(doc, "new");
            doc.mutate().append_children(root, &[new]);
        }),
        ("frameset first", "old", |doc, _, body| {
            let new = create(doc, qual_name!("frameset", html), "new", "display:block");
            doc.mutate().insert_nodes_before(body, &[new]);
        }),
        ("foreign body first", "old", |doc, _, body| {
            let new = create(
                doc,
                qual_name!("body", svg),
                "new",
                "display:block;overflow:hidden",
            );
            doc.mutate().insert_nodes_before(body, &[new]);
        }),
        ("into a div", "", |doc, root, body| {
            let new = create(doc, qual_name!("div", html), "new", "");
            doc.mutate().append_children(root, &[new]);
            doc.mutate().append_children(new, &[body]);
        }),
        ("into the next body", "new", |doc, root, body| {
            let new = hidden(doc, "new");
            doc.mutate().append_children(root, &[new]);
            doc.mutate().append_children(new, &[body]);
        }),
        ("behind the next body", "new", |doc, root, body| {
            let new = hidden(doc, "new");
            doc.mutate().append_children(root, &[new]);
            doc.mutate().append_children(root, &[body]);
        }),
    ];
    for html in ["", "overflow:hidden"] {
        for (change_name, owner, change) in changes {
            let mut docs = [false, true].map(|incremental| {
                let mut doc = unresolved(&page(html, "overflow:hidden"));
                if incremental {
                    doc.resolve_at_time_origin();
                }
                let (root, body) = (doc.root_element().id, id(&doc, "body"));
                let mark = QualName::new(None, ns!(), "id".into());
                doc.mutate().set_attribute(body, mark, "old");
                change(&mut doc, root, body);
                doc.resolve_at_time_origin();
                let name = QualName::new(None, ns!(), "id".into());
                let visible = (doc.query_selector_all("body").unwrap().into_iter())
                    .filter(|it| doc.get_node(*it).unwrap().used_overflow().x == Overflow::Visible)
                    .map(|it| {
                        doc.get_node(it)
                            .unwrap()
                            .attr(name.local.clone())
                            .unwrap()
                            .to_string()
                    })
                    .collect::<String>();
                let owner = if html.is_empty() { owner } else { "" };
                assert_eq!(visible, owner, "{change_name}, html {html:?}");
                snapshot(&mut doc)
            });
            let incremental = std::mem::take(&mut docs[1]);
            assert_eq!(incremental, docs[0], "{change_name}, html {html:?}");
        }
    }
}

#[test]
fn a_detached_root_has_its_own_overflow_again() {
    let mut doc = load(&page("", "overflow:hidden"));
    let (root, body) = (doc.root_element().id, id(&doc, "body"));
    let used = |doc: &HtmlDocument| doc.get_node(body).unwrap().used_overflow().x;
    assert_eq!(used(&doc), Overflow::Visible);
    doc.mutate().remove_node(root);
    doc.resolve_at_frame_time();
    assert_eq!(used(&doc), Overflow::Hidden);

    let document = doc.root_node().id;
    doc.mutate().append_children(document, &[root]);
    doc.resolve_at_frame_time();
    assert_eq!(
        snapshot(&mut doc),
        snapshot(&mut load(&page("", "overflow:hidden")))
    );
}

#[test]
fn a_body_that_stops_scrolling_loses_its_offset() {
    let mut doc = load(&page("overflow:hidden", "overflow:auto"));
    let (root, body) = (doc.root_element().id, id(&doc, "body"));
    doc.scroll_to(body, 0., 50., ScrollBehavior::Instant);
    doc.resolve_at_frame_time();
    assert_eq!(doc.get_node(body).unwrap().scroll_offset().y, 50.);
    style(&mut doc, root, "");
    doc.resolve_at_frame_time();
    assert_eq!(*doc.get_node(body).unwrap().scroll_offset(), Point::ZERO);
    assert_eq!(
        snapshot(&mut doc),
        snapshot(&mut load(&page("", "overflow:auto")))
    );
}

/// Bodies and other children of the root element, and nested boxes: locking the page costs one layout.
#[test]
fn many_bodies_and_deep_nesting() {
    let deep = format!("{}x{}", "<div>".repeat(25), "</div>".repeat(25));
    let mut doc = unresolved(&format!(
        "<!DOCTYPE html><html><head></head><body style='overflow:auto'>{deep}</body></html>"
    ));
    let (root, body) = (doc.root_element().id, id(&doc, "body"));
    {
        let mut m = doc.mutate();
        let css = QualName::new(None, ns!(), "style".into());
        let mut nodes = |name: QualName, count: usize| -> Vec<NodeId> {
            (0..count)
                .map(|_| {
                    let node = m.create_element(name.clone(), vec![]);
                    m.set_attribute(node, css.clone(), "height:1px;overflow:hidden");
                    node
                })
                .collect()
        };
        let (before, after) = (
            nodes(qual_name!("div", html), 20_000),
            nodes(qual_name!("body", html), 20_000),
        );
        m.insert_nodes_before(body, &before);
        m.append_children(root, &after);
    }
    let time = |doc: &mut HtmlDocument| {
        let start = Instant::now();
        doc.resolve_at_time_origin();
        start.elapsed()
    };
    let first = time(&mut doc);
    style(&mut doc, body, "overflow:hidden");
    let lock = time(&mut doc);
    style(&mut doc, root, "overflow:hidden");
    let flip = time(&mut doc);
    let idle = time(&mut doc);
    println!("first {first:?}, body hidden {lock:?}, root hidden {flip:?}, nothing {idle:?}");
    assert!(matches!(
        doc.get_node(body).unwrap().data,
        NodeData::Element(_)
    ));
    assert!(lock < Duration::from_secs(20) && flip < Duration::from_secs(20));
}
