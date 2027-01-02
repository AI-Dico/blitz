//! Where the viewport can be scrolled to. Its initial position is the start of the page in the principal
//! writing mode, which is that of `body` unless containment or a missing box keeps it there, so the page
//! of a right-to-left document goes on to the left. The expectations are what Chrome 143 does.

use anyrender::render_to_buffer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::{
    DocumentConfig, NodeId, Point, QualName, ScrollBehavior, ScrollLogicalPosition, ns,
};
use blitz_html::{HtmlDocument, HtmlProvider};
use blitz_paint::paint_scene;
use blitz_test_harness::{Harness, HarnessOptions};
use blitz_traits::shell::{ColorScheme, Viewport};
use std::sync::Arc;

const RTL: &str = "direction:rtl";

fn page(html: &str, body: &str) -> String {
    format!(
        "<!DOCTYPE html><html style='{html}'><body style='margin:0;{body}'><div id=c style='width:900px;height:900px;background:#00f'></div></body></html>"
    )
}

fn load(source: &str) -> HtmlDocument {
    let mut doc = HtmlDocument::from_html(
        source,
        DocumentConfig {
            viewport: Some(Viewport::new(200, 200, 1.0, ColorScheme::Light)),
            html_parser_provider: Some(Arc::new(HtmlProvider) as _),
            ..Default::default()
        },
    );
    doc.resolve_at_time_origin();
    doc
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

fn id(doc: &HtmlDocument, selector: &str) -> NodeId {
    doc.query_selector(selector).unwrap().unwrap()
}

fn style(doc: &mut HtmlDocument, node: NodeId, value: &str) {
    let name = QualName::new(None, ns!(), "style".into());
    doc.mutate().set_attribute(node, name, value);
}

fn x_of(doc: &HtmlDocument, selector: &str) -> f64 {
    doc.get_client_bounding_rect(id(doc, selector)).unwrap().x
}

/// The smallest and the largest scroll offset
fn range(doc: &mut HtmlDocument) -> [(f64, f64); 2] {
    let root = doc.root_element().id;
    let before = doc.viewport_scroll();
    let ends = [-9e5, 9e5].map(|end| {
        doc.scroll_to(root, end, end, ScrollBehavior::Instant);
        let Point { x, y } = doc.viewport_scroll();
        (x, y)
    });
    doc.set_viewport_scroll(before);
    ends
}

fn check(cases: &[(&str, &str, (f64, f64), [(f64, f64); 2])]) {
    for &(html, body, at, ends) in cases {
        let name = format!("html {html:?}, body {body:?}");
        let mut doc = load(&page(html, body));
        assert_eq!(doc.viewport_scroll(), Point::ZERO, "{name}");
        let rect = doc.get_client_bounding_rect(id(&doc, "#c")).unwrap();
        assert_eq!((rect.x, rect.y), at, "{name}");
        assert_eq!(range(&mut doc), ends, "{name}");
        // All of the page is part of the scrolling area
        let size = [ends[1].0 - ends[0].0, ends[1].1 - ends[0].1].map(|it| it as f32 + 200.);
        let root = doc.root_element();
        assert_eq!([root.scroll_width(), root.scroll_height()], size, "{name}");
    }
}

#[test]
fn horizontal_pages() {
    let ltr = ((0., 0.), [(0., 0.), (700., 700.)]);
    let rtl = ((-700., 0.), [(-700., 0.), (0., 700.)]);
    let none = [(0., 0.), (0., 700.)];
    check(&[
        ("", "", ltr.0, ltr.1),
        ("", "overflow:auto", ltr.0, ltr.1),
        (RTL, "", rtl.0, rtl.1),
        (RTL, "overflow:auto", rtl.0, rtl.1),
        (RTL, "overflow-x:hidden", rtl.0, rtl.1),
        ("direction:rtl;overflow:hidden", "", rtl.0, rtl.1),
        ("", RTL, rtl.0, rtl.1),
        ("", "direction:rtl;overflow:auto", rtl.0, rtl.1),
        (RTL, "direction:ltr", ltr.0, ltr.1),
        // The content is on the side that the page does not go on to.
        ("", "direction:rtl;contain:style", rtl.0, none),
        ("", "margin-left:-700px", rtl.0, [(0., 0.), (0., 700.)]),
        ("", "direction:rtl;display:contents", ltr.0, ltr.1),
        // The direction of a flex container is not the one of the page.
        ("display:flex;flex-direction:row-reverse", "", rtl.0, none),
    ]);
}

#[test]
fn vertical_pages() {
    let doc = load(&page("writing-mode:vertical-rl", ""));
    let root = doc.root_element().primary_styles().unwrap().clone();
    if !root.writing_mode.is_vertical() || x_of(&doc, "html") == 0. {
        return; // Without the `writing-mode` feature
    }
    for (html, start) in [
        ("height:100px", -700.),
        ("height:300px", -700.),
        ("border:5px solid;margin:7px 0", -712.),
    ] {
        let source = page(&format!("writing-mode:vertical-lr;{RTL};{html}"), "");
        let ends = range(&mut load(&source));
        assert_eq!((ends[0].1, ends[1].1), (start, 0.), "{html:?}");
    }
    let left = ((-700., 0.), [(-700., 0.), (0., 700.)]);
    let right = ((0., 0.), [(0., 0.), (700., 700.)]);
    let up = ((0., -700.), [(0., -700.), (700., 0.)]);
    let left_up = ((-700., -700.), [(-700., -700.), (0., 0.)]);
    check(&[
        ("writing-mode:vertical-rl", "", left.0, left.1),
        ("", "writing-mode:vertical-rl", left.0, left.1),
        (
            "writing-mode:vertical-rl",
            "writing-mode:horizontal-tb",
            right.0,
            right.1,
        ),
        ("writing-mode:vertical-lr", "", right.0, right.1),
        (
            "writing-mode:vertical-rl;direction:rtl",
            "",
            left_up.0,
            left_up.1,
        ),
        ("writing-mode:vertical-lr;direction:rtl", "", up.0, up.1),
        ("writing-mode:sideways-lr", "", up.0, up.1),
        (
            "writing-mode:sideways-lr;direction:rtl",
            "",
            right.0,
            right.1,
        ),
        ("writing-mode:sideways-rl", "", left.0, left.1),
        (RTL, "writing-mode:vertical-rl", left_up.0, left_up.1),
    ]);
}

#[test]
fn the_box_of_the_root_element_counts() {
    for (html, body, start) in [
        ("width:100px", "", -700.),
        ("width:300px", "", -700.),
        ("border:5px solid;margin:0 7px", "", -712.),
        ("", "width:100px", -700.),
    ] {
        let mut doc = load(&page(&format!("{RTL};{html}"), body));
        let ends = range(&mut doc);
        assert_eq!((ends[0].0, ends[1].0), (start, 0.), "{html:?} {body:?}");
        let root = doc.root_element().id;
        doc.scroll_to(root, start, 0., ScrollBehavior::Instant);
        assert_eq!(x_of(&doc, "#c"), 0., "{html:?} {body:?}");
    }
}

#[test]
fn a_changed_direction_matches_a_fresh_document() {
    let states = [
        ("", ""),
        (RTL, ""),
        ("", RTL),
        (RTL, "direction:ltr"),
        ("", "direction:rtl;contain:style"),
        ("", "direction:rtl;display:contents"),
        ("writing-mode:vertical-rl", ""),
        ("writing-mode:vertical-rl;direction:rtl", ""),
    ];
    let snapshot = |doc: &mut HtmlDocument| {
        let rects = ["html", "#c"].map(|it| {
            let rect = doc.get_client_bounding_rect(id(doc, it)).unwrap();
            (rect.x, rect.y, rect.width, rect.height)
        });
        (range(doc), rects)
    };
    let mut fresh = states.map(|(html, body)| load(&page(html, body)));
    let mut doc = load(&page("", ""));
    let (root, body) = (doc.root_element().id, id(&doc, "body"));
    let mut change = |doc: &mut HtmlDocument, (html, css): (&str, &str)| {
        style(doc, root, html);
        style(doc, body, &format!("margin:0;{css}"));
        doc.resolve_at_frame_time();
    };
    for old in states {
        for (new, fresh) in states.into_iter().zip(&mut fresh) {
            for end in 0..2 {
                change(&mut doc, old);
                let (x, y) = range(&mut doc)[end];
                doc.scroll_to(root, x, y, ScrollBehavior::Instant);
                doc.resolve_at_frame_time();
                change(&mut doc, new);

                let [min, max] = range(fresh);
                let clamped = Point {
                    x: x.clamp(min.0, max.0),
                    y: y.clamp(min.1, max.1),
                };
                assert_eq!(doc.viewport_scroll(), clamped, "{old:?} to {new:?}");
                let fresh_root = fresh.root_element().id;
                fresh.scroll_to(fresh_root, clamped.x, clamped.y, ScrollBehavior::Instant);
                assert_eq!(snapshot(&mut doc), snapshot(fresh), "{old:?} to {new:?}");
            }
        }
    }
}

#[test]
fn the_user_scrolls_to_the_left() {
    let mut h = harness(&page(RTL, "overflow:auto"));
    h.wheel_at(50., 50., 40., 0.);
    assert_eq!(h.base().viewport_scroll().x, -40.);
    h.wheel_at(50., 50., -90., 0.);
    assert_eq!(h.base().viewport_scroll().x, 0.);

    h.touch_down(0, 20., 50.);
    for x in [40., 60., 80.] {
        h.tick(0.01);
        let scroll = h.base().viewport_scroll().x as f32;
        h.touch_move(0, x + scroll, 50.);
    }
    let panned = h.base().viewport_scroll().x;
    assert!(panned < 0., "{panned}");
    h.touch_up(0, 80. + panned as f32, 50.);
    h.tick(0.02);
    assert!(h.base().viewport_scroll().x < panned);
    for _ in 0..200 {
        h.tick(0.05);
    }

    let root = h.node("html");
    for end in [-500., 9e5, -9e5] {
        h.base_mut()
            .scroll_to(root, end, 0., ScrollBehavior::Smooth);
        for _ in 0..8 {
            h.tick(0.05);
        }
        assert_eq!(h.base().viewport_scroll().x, end.clamp(-700., 0.));
    }

    // Each nested document has a page of its own.
    let inner = page(RTL, "");
    let mut h = harness(&format!(
        "<!DOCTYPE html><body style='margin:0'><iframe srcdoc=\"{inner}\" style='display:block;border:0;width:150px;height:150px'></iframe></body>"
    ));
    h.pump();
    h.wheel_at(50., 50., 40., 0.);
    let iframe = h.node("iframe");
    let doc = h.base();
    let inner = doc.get_node(iframe).unwrap().subdoc().unwrap().inner();
    assert_eq!(inner.viewport_scroll().x, -40.);
}

#[test]
fn boxes_on_a_scrolled_page() {
    let mut doc = load(
        "<!DOCTYPE html><html dir=rtl><body style='margin:0;width:200px'><div style='width:900px'><div id=s style='position:sticky;right:5px;width:20px;height:20px'></div></div><div id=f style='position:fixed;right:3px;top:30px;width:10px;height:10px'></div><div id=g style='position:fixed;top:50px;width:10px;height:10px'></div><div id=t style='margin-right:600px;width:50px;height:20px'></div></body></html>",
    );
    let root = doc.root_element().id;
    let all = |doc: &HtmlDocument| ["#s", "#f", "#g", "#t"].map(|it| x_of(doc, it));
    assert_eq!(all(&doc), [175., 187., 190., -450.]);
    doc.scroll_to(root, -300., 0., ScrollBehavior::Instant);
    assert_eq!(all(&doc), [175., 187., 190., -150.]);
    for (x, y, name) in [(180., 10., "#s"), (190., 35., "#f"), (195., 55., "#g")] {
        assert_eq!(doc.hit(x, y).unwrap().node_id, id(&doc, name));
    }
    doc.scroll_to(root, 0., 0., ScrollBehavior::Instant);
    let t = id(&doc, "#t");
    let (start, nearest) = (ScrollLogicalPosition::Start, ScrollLogicalPosition::Nearest);
    doc.scroll_into_view(t, ScrollBehavior::Instant, start, nearest);
    assert_eq!(doc.viewport_scroll().x, -450.);
    doc.scroll_to(root, 0., 0., ScrollBehavior::Instant);
    assert!(doc.scroll_to_fragment("t"));
    assert_eq!((doc.viewport_scroll().x, x_of(&doc, "#t")), (-450., 0.));
}

/// A sticky box that is a child of the root element stays in the box of that, which is not as wide as
/// the page.
#[test]
fn sticky_boxes_on_the_root_element() {
    let mut doc = load(
        "<!DOCTYPE html><html dir=rtl><body style='margin:0;position:sticky;right:5px;width:50px'><div style='width:900px;height:20px'></div></body></html>",
    );
    let root = doc.root_element().id;
    for (scroll, x) in [(0., 145.), (-300., 300.), (-700., 700.)] {
        doc.scroll_to(root, scroll, 0., ScrollBehavior::Instant);
        assert_eq!(doc.viewport_scroll().x, scroll);
        assert_eq!(x_of(&doc, "body"), x);
    }
}

#[test]
fn what_is_on_the_left_is_painted_and_hit() {
    let mut doc = load(&page(RTL, "overflow:auto"));
    let (root, c) = (doc.root_element().id, id(&doc, "#c"));
    style(
        &mut doc,
        c,
        "width:900px;height:100px;border-left:20px solid #f00",
    );
    doc.resolve_at_frame_time();
    doc.scroll_to(root, -720., 0., ScrollBehavior::Instant);
    assert_eq!(x_of(&doc, "#c"), 0.);
    assert_eq!(doc.hit(5., 50.).unwrap().node_id, c);
    let buffer = render_to_buffer::<VelloCpuImageRenderer, _>(
        |scene| paint_scene(scene, &mut doc, 1.0, 200, 200, 0, 0),
        200,
        200,
    );
    let at = (50 * 200 + 5) * 4;
    assert_eq!(buffer[at..at + 3], [255, 0, 0]);
}
