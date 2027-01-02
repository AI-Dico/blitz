//! `scrollIntoView()` and fragments scroll every scroller around the target, from the inside out, and
//! align it by its own writing mode. The expectations are what Chrome 143 does.

use blitz_dom::ScrollLogicalPosition::{self, Center, End, Nearest, Start};
use blitz_dom::{DocumentConfig, NodeId, Point, ScrollBehavior};
use blitz_html::{HtmlDocument, HtmlProvider};
use blitz_test_harness::{Harness, HarnessOptions};
use blitz_traits::shell::{ColorScheme, Viewport};
use std::sync::Arc;

/// `block` and `inline`
const ALIGNMENTS: [(ScrollLogicalPosition, ScrollLogicalPosition); 4] = [
    (Start, Nearest),
    (Start, Start),
    (End, End),
    (Center, Center),
];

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

fn page(html: &str, content: &str) -> String {
    format!("<!DOCTYPE html><html style='{html}'><body style='margin:0'>{content}</body></html>")
}

fn id(doc: &HtmlDocument, selector: &str) -> NodeId {
    doc.query_selector(selector).unwrap().unwrap()
}

/// The offset of the viewport and those of the `.s` scrollers, in tree order
fn offsets(doc: &HtmlDocument) -> Vec<(f64, f64)> {
    let scrollers = doc.query_selector_all(".s").unwrap();
    let nodes = (scrollers.into_iter()).map(|it| *doc.get_node(it).unwrap().scroll_offset());
    (std::iter::once(doc.viewport_scroll()).chain(nodes))
        .map(|Point { x, y }| (x, y))
        .collect()
}

/// The offsets for each of the [`ALIGNMENTS`]
fn check(source: &str, expected: [&[(f64, f64)]; 4]) {
    for ((block, inline), expected) in ALIGNMENTS.into_iter().zip(expected) {
        let mut doc = load(source);
        let t = id(&doc, "#t");
        doc.scroll_into_view(t, ScrollBehavior::Instant, block, inline);
        assert_eq!(offsets(&doc), expected, "{block:?} {inline:?}, {source}");
    }
    let mut doc = load(source);
    assert!(doc.scroll_to_fragment("t"));
    assert_eq!(offsets(&doc), expected[0], "fragment, {source}");
}

const BELOW: &str = "<div style='height:900px'></div>";
const FAR: &str = "<div style='width:900px;height:900px;position:relative'><div id=t style='position:absolute;left:400px;top:400px;width:20px;height:20px'></div></div>";

/// Scrollers `.s`, with `t` in the last one
fn nested(style: &str) -> String {
    format!(
        "<div class=s style='width:100px;height:80px;{style}'><div style='width:600px;height:300px'></div><div id=t style='position:relative;margin-left:300px;width:40px;height:40px'></div><div style='height:300px'></div></div>{BELOW}"
    )
}

#[test]
fn horizontal_writing_modes() {
    check(
        &page("direction:rtl", FAR),
        [
            &[(-300., 400.)],
            &[(-480., 400.)],
            &[(-300., 220.)],
            &[(-390., 310.)],
        ],
    );
    // The direction of the target decides, and not that of the page.
    check(
        &page(
            "direction:rtl",
            &FAR.replace("id=t style='", "id=t style='direction:ltr;"),
        ),
        [
            &[(-300., 400.)],
            &[(-300., 400.)],
            &[(-480., 220.)],
            &[(-390., 310.)],
        ],
    );
    check(
        &page(
            "",
            &FAR.replace("id=t style='", "id=t style='direction:rtl;"),
        ),
        [
            &[(220., 400.)],
            &[(220., 400.)],
            &[(400., 220.)],
            &[(310., 310.)],
        ],
    );
}

#[test]
fn vertical_writing_modes() {
    let doc = load(&page("writing-mode:vertical-rl", FAR));
    if doc.get_client_bounding_rect(id(&doc, "html")).unwrap().x == 0. {
        return; // Without the `writing-mode` feature
    }
    let strip = "<div style='width:400px;height:20px'></div><div id=t style='width:20px;height:20px'></div><div style='width:480px;height:20px'></div>";
    check(
        &page("writing-mode:vertical-rl", strip),
        [
            &[(-400., 0.)],
            &[(-400., 0.)],
            &[(-220., 0.)],
            &[(-310., 0.)],
        ],
    );
    check(
        &page("writing-mode:vertical-rl;direction:rtl", FAR),
        [
            &[(-480., -300.)],
            &[(-480., -480.)],
            &[(-300., -300.)],
            &[(-390., -390.)],
        ],
    );
    check(
        &page("writing-mode:vertical-lr", FAR),
        [
            &[(400., 220.)],
            &[(400., 400.)],
            &[(220., 220.)],
            &[(310., 310.)],
        ],
    );
}

#[test]
fn scrollers_around_the_target() {
    for overflow in ["overflow:auto", "overflow:hidden", "overflow:scroll"] {
        let inner: [&[(f64, f64)]; 4] = [
            &[(0., 0.), (240., 300.)],
            &[(0., 0.), (300., 300.)],
            &[(0., 0.), (240., 260.)],
            &[(0., 0.), (270., 280.)],
        ];
        check(&page("", &nested(overflow)), inner);
    }
    check(
        &page("", &nested("overflow:clip")),
        [
            &[(0., 300.), (0., 0.)],
            &[(0., 300.), (0., 0.)],
            &[(0., 140.), (0., 0.)],
            &[(0., 220.), (0., 0.)],
        ],
    );
    check(
        &page(
            "",
            &format!(
                "<div style='height:500px'></div><div class=s style='overflow:auto;height:150px'><div style='height:400px'></div><div class=s style='overflow:hidden;height:80px'><div style='height:300px'></div><div id=t style='height:20px'></div><div style='height:300px'></div></div><div style='height:400px'></div></div>{BELOW}"
            ),
        ),
        [
            &[(0., 500.), (0., 400.), (0., 300.)],
            &[(0., 500.), (0., 400.), (0., 300.)],
            &[(0., 450.), (0., 330.), (0., 240.)],
            &[(0., 475.), (0., 365.), (0., 270.)],
        ],
    );
    // What the legend takes is no part of the scrollport.
    check(
        &page(
            "",
            &format!(
                "<fieldset class=s style='overflow:auto;height:80px;margin:0;padding:0;border:0'><legend style='height:30px;padding:0'></legend><div style='height:300px'></div><div id=t style='width:20px;height:20px'></div><div style='height:300px'></div></fieldset>{BELOW}"
            ),
        ),
        [
            &[(0., 30.), (0., 300.)],
            &[(0., 30.), (0., 300.)],
            &[(0., 0.), (0., 270.)],
            &[(0., 0.), (0., 285.)],
        ],
    );
}

/// Only what moves the target is scrolled: the boxes around it by containing block.
#[test]
fn out_of_flow_targets() {
    check(
        &page(
            "",
            &format!(
                "<div style='position:relative'><div class=s style='overflow:auto;height:80px'><div style='height:300px'></div><div id=t style='position:absolute;top:350px;width:20px;height:20px'></div><div style='height:300px'></div></div></div>{BELOW}"
            ),
        ),
        [
            &[(0., 350.), (0., 0.)],
            &[(0., 350.), (0., 0.)],
            &[(0., 170.), (0., 0.)],
            &[(0., 260.), (0., 0.)],
        ],
    );
    check(
        &page(
            "",
            &format!(
                "<div class=s style='overflow:auto;height:80px'><div style='height:300px'></div><div id=t style='position:fixed;top:150px;width:20px;height:20px'></div><div style='height:300px'></div></div>{BELOW}"
            ),
        ),
        [&[(0., 0.), (0., 0.)]; 4],
    );
    check(
        &page(
            "",
            &format!(
                "<div class=s style='position:fixed;top:100px;overflow:auto;height:80px;width:90px'><div style='height:300px'></div><div id=t style='width:20px;height:20px'></div><div style='height:300px'></div></div>{BELOW}"
            ),
        ),
        [
            &[(0., 0.), (0., 300.)],
            &[(0., 0.), (0., 300.)],
            &[(0., 0.), (0., 240.)],
            &[(0., 0.), (0., 270.)],
        ],
    );
}

#[test]
fn sticky_targets() {
    check(
        &page(
            "",
            &format!(
                "<div class=s style='transform:scale(2);transform-origin:0 0;overflow:auto;width:80px;height:50px'><div style='height:200px'></div><div id=t style='position:sticky;top:0;width:20px;height:20px'></div><div style='height:300px'></div></div>{BELOW}"
            ),
        ),
        [
            &[(0., 0.), (0., 200.)],
            &[(0., 0.), (0., 200.)],
            &[(0., 0.), (0., 170.)],
            &[(0., 0.), (0., 185.)],
        ],
    );
    check(
        &page(
            "",
            &format!(
                "<div style='height:500px'></div><div class=s style='overflow:auto;height:100px'><div style='height:300px'></div><div id=t style='position:sticky;top:10px;height:20px'></div><div style='height:500px'></div></div>{BELOW}"
            ),
        ),
        [
            &[(0., 500.), (0., 300.)],
            &[(0., 500.), (0., 300.)],
            &[(0., 400.), (0., 220.)],
            &[(0., 450.), (0., 260.)],
        ],
    );
}

#[test]
fn inline_targets() {
    let mut doc = load(&page(
        "",
        &format!(
            "<div class=s style='overflow:auto;height:80px;font:10px/20px monospace'><div style='height:300px'></div><span style='overflow:hidden'><span id=t>xx</span></span><div style='height:300px'></div></div>{BELOW}"
        ),
    ));
    let t = id(&doc, "#t");
    doc.scroll_into_view(t, ScrollBehavior::Instant, Start, Nearest);
    assert!(offsets(&doc)[1].1 >= 300., "{:?}", offsets(&doc));
    assert!(doc.get_client_bounding_rect(t).unwrap().y.abs() < 0.01);
}

#[test]
fn targets_without_a_box_scroll_nothing() {
    for display in ["none", "contents"] {
        let source = page(
            "",
            &format!(
                "<div style='height:300px'></div><div id=t style='display:{display}'><p>x</p></div>{BELOW}"
            ),
        );
        let mut doc = load(&source);
        doc.set_viewport_scroll(Point { x: 0., y: 70. });
        let t = id(&doc, "#t");
        for alignment in [Start, End] {
            doc.scroll_into_view(t, ScrollBehavior::Instant, alignment, alignment);
            assert_eq!(offsets(&doc), [(0., 70.)], "{display} {alignment:?}");
        }
    }
}

/// Only one smooth scroll runs at a time. The outermost scroller that has to move gets it, and those
/// inside of it jump.
#[test]
fn smooth_scrolling_reaches_every_scroller() {
    for (before, end) in [
        ("<div style='height:500px'></div>", (0., 500.)),
        ("", (0., 0.)),
    ] {
        let source = page(
            "",
            &format!(
                "{before}<div class=s style='overflow:auto;height:150px'><div style='height:400px'></div><div id=t style='height:20px'></div><div style='height:400px'></div></div>{BELOW}"
            ),
        );
        let options = HarnessOptions {
            width: 200,
            height: 200,
            ..Default::default()
        };
        let mut h = Harness::from_html_with(&source, options);
        let (root, t) = (h.node("html"), h.node("#t"));
        h.base_mut()
            .scroll_into_view(t, ScrollBehavior::Smooth, Start, Nearest);
        assert!(h.base().is_animating());
        h.tick(0.05);
        h.tick(0.05);
        let moving = offsets(&h.doc);
        let (smooth, last) = if end.1 > 0. { (0, end.1) } else { (1, 400.) };
        assert!(
            moving[smooth].1 > 0. && moving[smooth].1 < last,
            "{moving:?}"
        );
        for _ in 0..8 {
            h.tick(0.05);
        }
        assert_eq!(offsets(&h.doc), [end, (0., 400.)]);

        // Another call ends a smooth scroll that is under way, even if it has nothing to move.
        h.base_mut()
            .scroll_to(root, 0., 900., ScrollBehavior::Smooth);
        h.base_mut()
            .scroll_into_view(root, ScrollBehavior::Instant, Nearest, Nearest);
        for _ in 0..8 {
            h.tick(0.05);
        }
        assert_eq!(offsets(&h.doc), [end, (0., 400.)]);
    }
}
