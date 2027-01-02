//! Boxes that are out of view are not painted, unless something that they paint outside of their
//! border box (text, shadows, outlines, filters, markers) is in view.

use anyrender::{Scene, recording::RenderCommand, render_to_buffer};
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::{BaseDocument, DocumentConfig, NodeId};
use blitz_html::HtmlDocument;
use blitz_paint::paint_scene;
use blitz_traits::shell::{ColorScheme, Viewport};
use std::time::{Duration, Instant};

const SIZE: u32 = 200;

const STYLE: &str = "<!DOCTYPE html><style>
    html { background: white }
    body { margin: 0; color: red; font: 20px/20px monospace }
    div { white-space: nowrap }
    #k { position: relative; z-index: 0; width: 100px; height: 60px; overflow: hidden }
    #c { position: relative; z-index: 1; left: 150px; width: 20px; height: 20px }
</style>";

fn load(content: &str) -> BaseDocument {
    let config = DocumentConfig {
        viewport: Some(Viewport::new(SIZE, SIZE, 1.0, ColorScheme::Light)),
        incremental: Some(true),
        ..Default::default()
    };
    let mut doc = HtmlDocument::from_html(&format!("{STYLE}{content}"), config).into_inner();
    doc.resolve_at_time_origin();
    doc
}

fn id(doc: &BaseDocument, selector: &str) -> NodeId {
    doc.query_selector(selector).unwrap().unwrap()
}

/// Whether something red is painted, or a layer with a filter: the renderer has no drop shadows
fn shows(doc: &mut BaseDocument) -> bool {
    let mut scene = Scene::new();
    paint_scene(&mut scene, doc, 1.0, SIZE, SIZE, 0, 0);
    if (scene.commands.iter())
        .any(|it| matches!(it, RenderCommand::PushLayer(layer) if layer.filter.is_some()))
    {
        return true;
    }
    let image = render_to_buffer::<VelloCpuImageRenderer, _>(
        |scene| paint_scene(scene, doc, 1.0, SIZE, SIZE, 0, 0),
        SIZE,
        SIZE,
    );
    image.chunks(4).any(|it| it[0] > it[1].saturating_add(40))
}

/// What the box with the ID `c` paints outside of its border box, in the forms of a box that a
/// clip hides, and of one beside the viewport.
#[test]
fn what_is_painted_outside_of_a_box_is_not_culled() {
    #[rustfmt::skip]
    let cases = [
        ("shadow", "box-shadow:-70px 0 red", ""),
        ("spread", "box-shadow:0 0 0 55px red", ""),
        ("blur", "box-shadow:0 0 80px 40px red", ""),
        ("outline", "outline:55px solid red", ""),
        ("outline-offset", "outline:3px solid red;outline-offset:55px", ""),
        ("filter", "left:105px;width:90px;height:60px;background:red;filter:blur(9px)", ""),
        ("drop-shadow", "background:red;filter:drop-shadow(-70px 0 red)", ""),
        ("text", "direction:rtl;width:5px", "MMMMMMMM"),
        ("negative indent", "text-indent:-80px", "MMMMMM"),
        ("text-shadow", "color:white;text-shadow:-70px 0 red", "M"),
        ("text of a child", "direction:rtl;width:5px", "<p style='margin:0'>MMMMMMMM"),
        ("shadow of a child", "", "<p style='margin:0;height:9px;box-shadow:-70px 0 red'>"),
        ("inline box", "color:white", "<span style='box-shadow:-70px 0 red'>M</span>"),
        ("outer inline box", "color:white", "<span style='box-shadow:-70px 0 red'><b>M</b></span>"),
        ("inline outline", "color:white", "<span style='outline:55px solid red'>M</span>"),
        ("padded inline box", "text-indent:30px;color:white", "<span style='margin-left:-100px;padding-left:60px;background:red'>M</span>"),
        ("first letter", "", "<style>#c::first-letter { color: white; text-shadow: -70px 0 red }</style>M"),
        ("svg", "", "<svg width=9 height=9 style='display:block;overflow:visible;fill:red'><rect x=-70 width=20 height=9 /></svg>"),
        ("svg with a viewBox", "", "<svg width=3 height=3 viewBox='0 0 3 3' style='width:9px;height:9px;display:block;overflow:visible;fill:red'><rect x=-25 width=7 height=3 /></svg>"),
        ("collapsed border", "left:85px", "<table style='border-collapse:collapse'><tbody style='position:relative'><td style='border:40px solid red'></table>"),
        ("marker", "left:110px;display:list-item;list-style:square", ""),
        ("underline", "left:0;top:-70px;text-decoration:underline;text-underline-offset:60px", "M"),
        ("thick underline", "left:0;top:-70px;text-decoration:underline 60px", "M"),
        ("thick underline of an anonymous block", "left:0;top:-70px;text-decoration:underline 60px", "M<p></p>"),
        ("glyphs", "left:0;top:-3px;height:0;line-height:0", "gggg"),
    ];
    let mut missing = Vec::new();
    for (name, style, content) in cases {
        let (x, y) = if style.contains("top:") {
            (0, 0)
        } else {
            (100, 0)
        };
        for outer in ["", "margin-left:100px"] {
            let markup = format!(
                "<div id=k style='{outer}'><div id=c style='{style}'>{content}</div></div>"
            );
            if !shows(&mut load(&markup)) {
                missing.push((name, "clipped", outer));
            }
        }
        let markup = format!(
            "<div style='position:absolute;left:{x}px;top:{y}px'><div id=c style='{style}'>{content}</div></div>"
        );
        if !shows(&mut load(&markup)) {
            missing.push((name, "viewport", ""));
        }
    }
    assert!(missing.is_empty(), "{missing:#?}");
}

#[test]
fn boxes_without_an_area_have_shadows_and_outlines() {
    for style in ["box-shadow:0 0 0 9px red", "outline:9px solid red"] {
        for size in ["width:0;height:0", "width:50px;height:0"] {
            let markup = format!("<div style='margin:50px;overflow:hidden;{size};{style}'></div>");
            assert!(shows(&mut load(&markup)), "{markup}");
        }
    }
}

#[test]
fn scrolling_to_overflowing_text_does_not_hide_the_page() {
    let fixed = "<div id=f style='position:fixed;right:0;top:60px;z-index:1;width:9px;height:9px;background:red'></div>";
    let white = format!("<div style='color:white'>{}</div>{fixed}", "M".repeat(60));
    for (name, content) in [
        ("text", format!("<div>{}</div>", "M".repeat(60))),
        ("fixed", white.clone()),
        ("fixed, auto", white.replace("z-index:1;", "")),
    ] {
        for (direction, x) in [("rtl", 400.0), ("ltr", -400.0)] {
            let mut doc = load(&format!(
                "<style>html {{ direction: {direction} }}</style>{content}"
            ));
            doc.scroll_viewport_by(x, 0.0);
            doc.resolve_at_time_origin();
            assert_eq!(doc.viewport_scroll().x, -x);
            assert!(shows(&mut doc), "{name} {direction}");
            if name != "text" {
                let hit = doc.hit(195.0, 65.0).map(|hit| hit.node_id);
                assert_eq!(hit, Some(id(&doc, "#f")), "{name} {direction}");
            }
        }
    }
}

#[test]
fn sticky_boxes_take_their_overflow_along() {
    let content =
        "<div style='position:relative;top:20px;height:50px;width:20px;background:red'></div>";
    let sticky = "position:sticky;top:0;width:10px;height:10px";
    for (name, content) in [
        ("block", format!("<div style='{sticky}'>{content}</div>")),
        (
            "inline box",
            "<span style='position:sticky;top:0;color:white;box-shadow:0 20px red'>M</span>"
                .to_string(),
        ),
        (
            "table row",
            format!(
                "<table style='position:relative;height:900px;border-spacing:0'><tr style='position:sticky;top:0;height:10px'>\
                 <td style='padding:0;height:10px'><div style='height:10px'>{content}</div><tr><td></table>"
            ),
        ),
    ] {
        let mut doc = load(&format!(
            "<div style='position:relative;height:900px;width:50px'>{content}</div><div style='height:900px'></div>"
        ));
        doc.scroll_viewport_by(0.0, -905.0);
        doc.resolve_at_time_origin();
        assert!(shows(&mut doc), "{name}");
    }
}

/// The styles that only need a new painting of the box
#[test]
fn a_change_of_style_counts() {
    for (property, from, to, content) in [
        ("outline", "none", "55px solid red", ""),
        ("outline-offset", "0", "55px", ""),
        ("box-shadow", "none", "-70px 0 red", ""),
        ("filter", "opacity(1)", "drop-shadow(-70px 0 red)", ""),
        ("text-shadow", "none", "-70px 0 red", "M"),
    ] {
        for target in ["c", "s"] {
            let mut doc = load(&format!(
                "<style>div, span {{ outline: 0 solid red }} #{target} {{ {property}: {from} }}</style>\
                 <div id=k><div id=c style='color:white;outline-width:{width}'><span id=s>{content}</span></div></div>",
                width = if property == "outline-offset" {
                    "3px"
                } else {
                    "0"
                },
            ));
            assert!(!shows(&mut doc));
            if target == "s" && (content.is_empty() || property == "filter") {
                continue;
            }
            let node = id(&doc, &format!("#{target}"));
            doc.mutate().set_style_property(node, property, to);
            doc.resolve_at_time_origin();
            assert!(shows(&mut doc), "#{target} {property}");
            doc.mutate().remove_style_property(node, property);
            doc.resolve_at_time_origin();
            assert!(!shows(&mut doc), "#{target} {property}");
        }
    }
}

/// `cargo test --release -p blitz-tests --test all paint_culling -- --ignored --nocapture`
#[test]
#[ignore = "prints timings"]
fn timings() {
    let median = |f: &mut dyn FnMut()| {
        let mut times: Vec<Duration> = (0..15)
            .map(|_| {
                let start = Instant::now();
                f();
                start.elapsed()
            })
            .collect();
        times.sort();
        times[7]
    };
    for (name, item) in [
        ("empty", "<div style='height:20px;background:blue'></div>"),
        ("text", "<div>Some text in here</div>"),
        (
            "effects",
            "<div style='height:20px;box-shadow:0 0 9px red;outline:1px solid'><span>Text</span></div>",
        ),
    ] {
        let mut doc = load(&format!("<p id=p>x</p>{}", item.repeat(20_000)));
        let (body, p) = (id(&doc, "body"), id(&doc, "#p"));
        let mut commands = 0;
        let paint = median(&mut || {
            let mut scene = Scene::new();
            paint_scene(&mut scene, &mut doc, 1.0, SIZE, SIZE, 0, 0);
            commands = scene.commands.len();
        });
        let mut flip = false;
        let mut change = |node, property: &str, values: [&str; 2]| {
            median(&mut || {
                flip = !flip;
                doc.mutate()
                    .set_style_property(node, property, values[flip as usize]);
                doc.resolve_at_time_origin();
            })
        };
        let color = change(p, "background-color", ["red", "blue"]);
        let outline = change(p, "outline", ["1px solid", "none"]);
        let height = change(p, "height", ["20px", "30px"]);
        let all = change(body, "width", ["180px", "190px"]);
        println!(
            "{name}: paint {paint:?} ({commands} commands), change of color {color:?}, outline {outline:?}, height {height:?}, all boxes {all:?}"
        );
    }
}
