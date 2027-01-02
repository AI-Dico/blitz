//! A box with a `z-index` is painted by its stacking context, but still clipped by the boxes on its
//! containing block chain (CSS 2.1 11.1.1).

use anyrender::{Scene, recording::RenderCommand, render_to_buffer};
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::{BaseDocument, DocumentConfig, NodeId};
use blitz_html::HtmlDocument;
use blitz_paint::paint_scene;
use blitz_traits::shell::{ColorScheme, Viewport};
use std::time::{Duration, Instant};

const SIZE: u32 = 300;

const STYLE: &str = "<!DOCTYPE html><style>
    html { background: white }
    body { margin: 0 }
    #r { position: relative; z-index: 0; width: 300px; height: 300px }
    #k { width: 100px; height: 50px; overflow: hidden }
    #c { position: relative; z-index: 1; width: 200px; height: 200px; background: #f00 }
    table { border-spacing: 0 }
    td { padding: 0 }
    fieldset { min-width: 0; margin: 0; border: 0; padding: 0 }
    legend { padding: 0 }
</style>";

const BOXES: &str = "<div id=r><div id=k><div id=c></div></div></div>";

fn load_scaled(content: &str, scale: u32) -> BaseDocument {
    let config = DocumentConfig {
        viewport: Some(Viewport::new(
            SIZE * scale,
            SIZE * scale,
            scale as f32,
            ColorScheme::Light,
        )),
        incremental: Some(true),
        ..Default::default()
    };
    let mut doc = HtmlDocument::from_html(&format!("{STYLE}{content}"), config).into_inner();
    doc.resolve_at_time_origin();
    doc
}

fn load(content: &str) -> BaseDocument {
    load_scaled(content, 1)
}

fn render(doc: &mut BaseDocument, scale: u32) -> Vec<u8> {
    let size = SIZE * scale;
    render_to_buffer::<VelloCpuImageRenderer, _>(
        |scene| paint_scene(scene, doc, 1.0, size, size, 0, 0),
        size,
        size,
    )
}

fn id(doc: &BaseDocument, selector: &str) -> NodeId {
    doc.query_selector(selector).unwrap().unwrap()
}

/// Whether the red box shows at a point, and whether it is hit there
fn at(doc: &BaseDocument, image: &[u8], scale: u32, (x, y): (u32, u32)) -> (bool, bool) {
    let (px, py) = (x * scale + scale / 2, y * scale + scale / 2);
    let color = &image[((py * SIZE * scale + px) * 4) as usize..][..3];
    let hit = doc.hit(x as f32 + 0.5, y as f32 + 0.5);
    (
        color == [255, 0, 0],
        hit.map(|hit| hit.node_id) == Some(id(doc, "#c")),
    )
}

type Points = &'static [(u32, u32)];

/// The results are those of Chrome, which however does not clip cells with collapsed columns.
#[test]
fn paints_and_hits_inside_the_clips_only() {
    // Where the red box is, and where it is not
    #[rustfmt::skip]
    let cases: &[(&str, &str, Points, Points)] = &[
        ("overflow", "<div id=r><div id=k><div id=c></div></div></div>", &[(50, 25), (98, 48)], &[(150, 25), (50, 100)]),
        ("below", "<div id=r><div id=k style='pointer-events:none'><div id=c style='z-index:-1;pointer-events:auto'></div></div></div>", &[(50, 25)], &[(150, 25), (50, 100)]),
        ("one axis", "<div id=r><div id=k style='overflow:clip visible'><div id=c></div></div></div>", &[(50, 25), (50, 150)], &[(150, 25)]),
        ("padding box", "<div id=r><div id=k style='border:10px solid #00f;padding:5px'><div id=c style='margin:-20px'></div></div></div>", &[(12, 12), (118, 68)], &[(5, 30), (125, 30), (60, 75)]),
        ("two clips", "<div id=r><div id=k><div style='position:relative;width:200px;height:20px;left:10px;overflow:hidden'><div id=c></div></div></div></div>", &[(50, 10)], &[(5, 10), (150, 10), (50, 35)]),
        ("containing block outside", "<div id=r><div id=k><div id=c style='position:absolute'></div></div></div>", &[(50, 25), (150, 25), (50, 100)], &[(250, 25)]),
        ("containing block inside", "<div id=r><div id=k><div style='position:relative'><div id=c style='position:absolute'></div></div></div></div>", &[(50, 25)], &[(150, 25), (50, 100)]),
        ("containing block between", "<div id=r><div id=k style='position:relative'><div style='width:30px;height:30px;overflow:hidden'><div id=c style='position:absolute'></div></div></div></div>", &[(50, 25)], &[(150, 25), (50, 100)]),
        ("fixed", "<div id=r><div id=k style='position:relative'><div id=c style='position:fixed;left:0;top:0'></div></div></div>", &[(50, 25), (150, 25), (50, 100)], &[(250, 25)]),
        ("rtl", "<div id=r><div id=k style='direction:rtl;margin-left:150px'><div id=c></div></div></div>", &[(160, 25), (240, 25)], &[(140, 25), (100, 25), (200, 100)]),
        ("clip", "<div id=r><div id=k style='overflow:visible;position:absolute;clip:rect(10px,60px,auto,5px)'><div id=c></div></div></div>", &[(7, 12), (58, 48)], &[(2, 25), (70, 25), (30, 5), (30, 100)]),
        ("clip of a rounded box", "<div id=r><div id=k style='overflow:visible;border-radius:25px;position:absolute;clip:rect(10px,60px,auto,5px)'><div id=c></div></div></div>", &[(7, 12), (7, 47)], &[(2, 25), (70, 25), (30, 5), (30, 100)]),
        ("fixed in a clip", "<div id=r><div id=k style='overflow:visible;position:absolute;height:100px;clip:rect(0,50px,50px,0)'><div id=c style='position:fixed;left:40px;top:10px;width:20px;height:20px'></div></div></div>", &[(45, 20)], &[(55, 20), (35, 20)]),
        ("fixed in a clip, auto", "<div id=r><div id=k style='overflow:visible;position:absolute;height:100px;clip:rect(0,50px,50px,0)'><div id=c style='position:fixed;z-index:auto;left:40px;top:10px;width:20px;height:20px'></div></div></div>", &[(45, 20)], &[(55, 20), (35, 20)]),
        ("fixed in a clip in an overflow", "<div id=r><div style='position:relative;overflow:hidden;width:5px;height:5px'><div id=k style='overflow:visible;position:absolute;height:100px;clip:rect(0,50px,50px,0)'><div id=c style='position:fixed;left:40px;top:10px;width:20px;height:20px'></div></div></div></div>", &[(45, 20)], &[(55, 20), (35, 20)]),
        ("fixed in fixed in a clip", "<div id=r><div id=k style='overflow:visible;position:absolute;height:100px;clip:rect(0,50px,50px,0)'><div style='position:fixed;left:0;top:0'><div id=c style='position:fixed;left:40px;top:10px;width:20px;height:20px'></div></div></div></div>", &[(45, 20)], &[(55, 20), (35, 20)]),
        ("fixed in a transform in a clip", "<div id=r><div id=k style='overflow:visible;position:absolute;height:100px;clip:rect(0,50px,50px,0)'><div style='transform:translate(-60px)'><div><div id=c style='position:fixed;left:80px;top:10px;width:20px;height:20px'></div></div></div></div></div>", &[(30, 20)], &[(45, 20), (90, 20)]),
        ("fixed in a clip in a container", "<div id=r><div id=k style='contain:paint;height:100px'><div style='position:absolute;width:200px;height:50px;clip:rect(0,200px,20px,0)'><div id=c style='position:fixed;left:90px;top:10px;width:20px;height:20px'></div></div></div></div>", &[(95, 15)], &[(105, 15), (95, 25)]),
        ("fixed in a static box", "<div id=r><div id=k style='overflow:visible;clip:rect(0,50px,50px,0)'><div id=c style='position:fixed;left:55px;top:10px;width:20px;height:20px'></div></div></div>", &[(60, 20)], &[(45, 20)]),
        ("flex item", "<div id=r><div id=k style='display:flex'><div id=c style='position:static;flex:none'></div></div></div>", &[(50, 25)], &[(150, 25), (50, 100)]),
        ("grid item", "<div id=r><div id=k style='display:grid'><div id=c style='position:static;opacity:.999'></div></div></div>", &[(50, 25)], &[(150, 25), (50, 100)]),
        ("transform", "<div id=r><div id=k><div id=c style='transform:translate(20px,20px)'></div></div></div>", &[(50, 35)], &[(10, 10), (150, 25), (50, 100)]),
        ("contain", "<div id=r><div id=k style='overflow:visible;contain:paint'><div id=c></div></div></div>", &[(50, 25)], &[(150, 25), (50, 100)]),
        ("legend", "<div id=r><fieldset id=k><legend style='height:10px'><div id=c></div></legend></fieldset></div>", &[(50, 25), (150, 25), (50, 100)], &[(250, 25)]),
        ("below the legend", "<div id=r><fieldset id=k><legend style='height:20px;width:10px'></legend><div id=c style='top:-15px'></div></fieldset></div>", &[(50, 30)], &[(50, 10), (150, 30), (50, 100)]),
        ("below the legend, rounded", "<div id=r><fieldset id=k style='border-radius:25px'><legend style='height:20px;width:10px'></legend><div id=c style='top:-15px'></div></fieldset></div>", &[(50, 30)], &[(50, 10), (150, 30), (50, 100)]),
        ("legend of the root", "<fieldset id=k style='position:relative;z-index:0'><legend style='height:10px'><div id=c></div></legend></fieldset>", &[(50, 25), (150, 25), (50, 100)], &[(250, 25)]),
        ("legend and content", "<div id=r><fieldset id=k><legend style='height:10px'><div id=c></div></legend><div style='position:relative;z-index:1;width:200px;height:200px;background:#00f'></div></fieldset></div>", &[(50, 5), (150, 25), (50, 100)], &[(50, 25)]),
        ("cut cell", "<div id=r><table><col style='width:50px'><col style='width:50px;visibility:collapse'><tr><td colspan=2 style='height:50px'><div style='height:50px'><div id=c style='height:50px;width:100px'></div></div></td></tr><tr><td style='width:50px'></td><td style='width:50px'></td></tr></table></div>", &[(25, 25)], &[(75, 25)]),
        ("rounded", "<div id=r><div id=k style='border-radius:25px'><div id=c></div></div></div>", &[(50, 25)], &[(150, 25), (50, 100)]),
        ("rounded around a clip", "<div id=r><div id=k style='border-radius:25px'><div style='overflow:hidden;width:60px;height:60px'><div id=c></div></div></div></div>", &[(50, 25)], &[(80, 25), (50, 55)]),
        ("neighbours", "<div id=r><div id=k><div style='position:relative;z-index:1;width:200px;height:5px;background:#00f'></div><div id=c></div><div style='position:absolute;z-index:1;left:250px;top:0;width:20px;height:20px;background:#00f'></div></div></div>", &[(50, 25)], &[(150, 25), (50, 2), (260, 10)]),
        ("neighbouring clips", "<div id=r><div id=k><div style='position:relative;z-index:1;width:200px;height:200px'></div></div><div style='overflow:hidden;width:150px;height:50px'><div id=c></div></div></div>", &[(50, 75), (140, 75)], &[(50, 25), (160, 75), (50, 110)]),
        ("zero size", "<div id=r><div id=k style='height:0'><div id=c></div></div></div>", &[], &[(50, 10), (50, 100)]),
        ("no root between", "<div id=k><div id=c></div></div>", &[(50, 25)], &[(150, 25), (50, 100)]),
    ];
    let mut wrong = Vec::new();
    for &(name, html, inside, outside) in cases {
        for scale in [1, 2] {
            let mut doc = load_scaled(html, scale);
            let image = render(&mut doc, scale);
            for (points, expected) in [(inside, true), (outside, false)] {
                for &point in points {
                    let found = at(&doc, &image, scale, point);
                    if found != (expected, expected) {
                        wrong.push((name, scale, point, found));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "(painted, hit): {wrong:#?}");
}

#[test]
fn rounded_corners_clip() {
    for (style, corner) in [("border-radius:25px", false), ("", true)] {
        let mut doc = load(&BOXES.replace("id=k", &format!("id=k style='{style}'")));
        let image = render(&mut doc, 1);
        assert_eq!(at(&doc, &image, 1, (3, 3)).0, corner, "{style}");
        assert!(at(&doc, &image, 1, (50, 3)).0, "{style}");
    }
}

/// The number of clip layers in a recorded scene
fn clip_layers(doc: &mut BaseDocument) -> usize {
    let mut scene = Scene::new();
    paint_scene(&mut scene, doc, 1.0, SIZE, SIZE, 0, 0);
    let is_clip = |command: &&RenderCommand| matches!(command, RenderCommand::PushClipLayer(_));
    scene.commands.iter().filter(is_clip).count()
}

#[test]
fn layers_are_shared_and_only_for_boxes_that_are_cut() {
    let child = |style: &str| {
        format!("<div style='position:relative;z-index:1;height:30px;{style}'></div>")
    };
    let clipped = |style: &str, content: &str| format!("<div id=k style='{style}'>{content}</div>");
    // The clipping box itself has a layer for its other content.
    for (content, expected) in [
        (clipped("", &child("width:200px").repeat(20)), 2),
        (clipped("", &child("width:50px")), 1),
        (clipped("border-radius:20px", &child("width:50px")), 2),
        (
            clipped(
                "border-radius:20px",
                &child("width:50px;left:20px;top:10px;"),
            ),
            1,
        ),
        (clipped("", &child("width:50px;box-shadow:0 0 90px red")), 2),
        (clipped("", &child("width:50px;outline:90px solid red")), 2),
        (
            clipped("width:300px;height:900px", &child("width:900px")),
            1,
        ),
        (clipped("height:0", &child("")), 1),
        (
            clipped(
                "margin:-99px;width:900px;height:900px;border-radius:9px",
                &child("width:900px"),
            ),
            1,
        ),
        (
            clipped(
                "",
                &child("width:9px")
                    .replace("></", "><p style='position:relative;z-index:1'></p></"),
            ),
            1,
        ),
        (
            clipped(
                "",
                "<table><td style='position:relative;z-index:1;width:9px;height:9px'></table>",
            ),
            1,
        ),
        (clipped("", &child("transform:scale(9)")), 2),
        (clipped("", &child("filter:blur(9px)")), 2),
        (
            clipped("", &child("width:9px").replace("></", ">text</")),
            2,
        ),
        (
            clipped(
                "",
                &child("width:9px").replace("></", "><p style='width:900px;height:9px'></p></"),
            ),
            2,
        ),
        (clipped("", &child("width:9px;display:list-item")), 2),
        // An `svg` has a clip of its own.
        (clipped("", &child("width:900px").replace("div", "svg")), 3),
    ] {
        let mut doc = load(&content);
        assert_eq!(clip_layers(&mut doc), expected, "{content}");
    }
    // None for boxes that are out of view. One clipping box starts at the edge of the viewport.
    let mut doc = load(&clipped("", &child("width:200px")).repeat(200));
    assert_eq!(clip_layers(&mut doc), 7 + 6);
    // One layer for any number of rectangles, besides those of the boxes themselves
    let (open, close) = (
        "<div style='overflow:hidden'>".repeat(30),
        "</div>".repeat(30),
    );
    let mut doc = load(&clipped(
        "",
        &format!("{open}{}{close}", child("width:200px")),
    ));
    assert_eq!(clip_layers(&mut doc), 32);
}

#[test]
fn a_clip_in_a_scroller_moves() {
    let mut doc = load(
        "<div id=r><div id=k style='overflow:scroll;scrollbar-width:none'><div style='overflow:hidden;width:50px;height:100px'><div id=c></div></div><div style='height:300px'></div></div></div>",
    );
    let scroller = id(&doc, "#k");
    for (by, bottom) in [(20.0, 50), (65.0, 15)] {
        doc.scroll_node_by(scroller, 0.0, -by);
        doc.resolve_at_time_origin();
        let image = render(&mut doc, 1);
        assert_eq!(at(&doc, &image, 1, (25, bottom - 5)), (true, true));
        assert_eq!(at(&doc, &image, 1, (25, bottom + 5)), (false, false));
    }
}

#[test]
fn culling_and_bounds_follow_the_clips() {
    let rows = "<div style='height:10px;background:#00f'></div>".repeat(100);
    let hoisted = "position:relative;z-index:1";
    let mut doc = load(&format!(
        "<div id=r><div id=k><div style='{hoisted}'>{rows}</div>\
         <div style='{hoisted};top:-500px;height:9px'></div></div></div>"
    ));
    let mut scene = Scene::new();
    paint_scene(&mut scene, &mut doc, 1.0, SIZE, SIZE, 0, 0);
    let is_fill = |command: &&RenderCommand| matches!(command, RenderCommand::Fill(_));
    assert!(scene.commands.iter().filter(is_fill).count() < 10);

    let root = id(&doc, "#r");
    let context = doc.get_node(root).unwrap().stacking_context.as_ref();
    let bounds = context.unwrap().hoisted_content_bbox(doc.tree(), root, 1.0);
    let edges = [bounds.left, bounds.top, bounds.right, bounds.bottom];
    assert_eq!(edges, [0.0, 0.0, 100.0, 50.0]);

    let mut doc = load(&BOXES.replace("id=r", "id=r style='transform:scale(0)'"));
    let image = render(&mut doc, 1);
    assert_eq!(at(&doc, &image, 1, (0, 0)), (false, false));
    // That of the clipping box
    assert_eq!(clip_layers(&mut doc), 1);
}

/// Cells in a positioned row are painted for the row, which has the `z-index` that counts.
#[test]
fn clips_in_positioned_table_rows() {
    let mut wrong = Vec::new();
    for row in [
        "position:sticky;top:0",
        "position:relative;z-index:0",
        "position:relative;z-index:1",
        "position:relative;z-index:-1",
        "position:relative",
    ] {
        for table in ["position:relative", "", "position:relative;z-index:1"] {
            for clip in [
                "overflow:hidden",
                "overflow:hidden;border-radius:1px",
                "position:absolute;clip:rect(0,50px,30px,0)",
            ] {
                let mut doc = load(&format!(
                    "<div id=r><table style='pointer-events:none;{table}'><tr style='{row}'><td style='height:30px;pointer-events:none'><div style='width:50px;height:30px;{clip}'>\
                     <div id=c style='z-index:2;width:150px;height:60px;pointer-events:auto'></div></div></td></tr></table></div>"
                ));
                let image = render(&mut doc, 1);
                for (point, expected) in [((25, 15), true), ((100, 15), false), ((25, 45), false)] {
                    let found = at(&doc, &image, 1, point);
                    if found != (expected, expected) {
                        wrong.push((row, table, clip, point, found));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "(painted, hit): {wrong:#?}");
}

/// The same pixels and hits as a fresh document
fn assert_like_fresh(doc: &mut BaseDocument, markup: &str, context: &str) {
    let mut fresh = load(markup);
    let (image, expected) = (render(doc, 1), render(&mut fresh, 1));
    assert!(image == expected, "pixels: {context}");
    for point in [(3, 3), (50, 25), (150, 25), (50, 100)] {
        assert_eq!(
            at(doc, &image, 1, point),
            at(&fresh, &expected, 1, point),
            "{point:?}: {context}"
        );
    }
}

#[test]
fn changes_give_the_result_of_a_fresh_document() {
    for (target, property, values) in [
        (
            "k",
            "overflow",
            ["hidden", "visible", "clip visible", "scroll"].as_slice(),
        ),
        ("k", "border-radius", &["0", "25px"]),
        ("k", "width", &["100px", "60px"]),
        ("k", "contain", &["paint", "none"]),
        ("k", "position", &["static", "relative"]),
        ("k", "position", &["static", "absolute"]),
        ("k", "clip", &["auto", "rect(5px, 50px, 30px, 5px)"]),
        ("c", "z-index", &["1", "auto", "-1", "0"]),
        (
            "c",
            "position",
            &["relative", "static", "absolute", "fixed"],
        ),
        ("c", "opacity", &["1", "0.5"]),
        (
            "fixed",
            "clip",
            &[
                "auto",
                "rect(5px, 50px, 30px, 5px)",
                "rect(5px, 90px, 80px, 50px)",
            ],
        ),
    ] {
        let (target, child) = match target {
            "fixed" => ("k", "<div id=c style='position:fixed;left:0;top:0'>"),
            _ => (target, "<div id=c>"),
        };
        let base = match property {
            "clip" => "position:absolute;overflow:visible;",
            "contain" => "overflow:visible;",
            _ => "",
        };
        let markup = |value: &str| {
            let style = format!("id={target} style='{base}{property}:{value}'");
            BOXES
                .replace("<div id=c>", child)
                .replace(&format!("id={target}"), &style)
        };
        for &from in values {
            for &to in values.iter().filter(|&&to| to != from) {
                let mut doc = load(&markup(from));
                render(&mut doc, 1);
                let node = id(&doc, &format!("#{target}"));
                doc.mutate().set_style_property(node, property, to);
                doc.resolve_at_time_origin();
                let context = format!("{target} {property}: {from} -> {to}");
                assert_like_fresh(&mut doc, &markup(to), &context);
            }
        }
    }
}

#[test]
fn a_child_can_move_out_of_the_clip_and_back() {
    let outside = "<div id=r><div id=k></div><div id=c></div></div>";
    let mut doc = load(BOXES);
    let (r, k, c) = (id(&doc, "#r"), id(&doc, "#k"), id(&doc, "#c"));
    for (parent, markup) in [(r, outside), (k, BOXES), (r, outside)] {
        doc.mutate().append_children(parent, &[c]);
        doc.resolve_at_time_origin();
        assert_like_fresh(&mut doc, markup, markup);
    }
}

#[test]
fn the_clip_of_a_scroller_stays_in_place() {
    for (name, rtl) in [("ltr", false), ("rtl", true)] {
        let direction = if rtl { "direction:rtl" } else { "" };
        let mut doc = load(&format!(
            "<div id=r><div id=k style='overflow:scroll;scrollbar-width:none;{direction}'>\
             <div style='width:400px;height:400px'><div id=c style='top:60px;inset-inline-start:120px;width:20px;height:20px'></div></div></div></div>"
        ));
        let shown = |doc: &mut BaseDocument, point| {
            let image = render(doc, 1);
            at(doc, &image, 1, point)
        };
        // Below and beside the scroller
        let beside = |x: u32| if rtl { 99 - x } else { x };
        for point in [(beside(50), 25), (beside(50), 70)] {
            assert_eq!(shown(&mut doc, point), (false, false), "{name} {point:?}");
        }
        let scroller = id(&doc, "#k");
        let x = if rtl { 80.0 } else { -80.0 };
        doc.scroll_node_by(scroller, x, -50.0);
        doc.resolve_at_time_origin();
        assert_eq!(shown(&mut doc, (beside(50), 20)), (true, true), "{name}");
        doc.scroll_node_by(scroller, x / -2.0, 0.0);
        doc.resolve_at_time_origin();
        assert_eq!(shown(&mut doc, (beside(50), 20)), (false, false), "{name}");
        assert_eq!(shown(&mut doc, (beside(90), 20)), (true, true), "{name}");
        doc.scroll_node_by(scroller, 0.0, 30.0);
        doc.resolve_at_time_origin();
        assert_eq!(shown(&mut doc, (beside(90), 45)), (true, true), "{name}");
        assert_eq!(shown(&mut doc, (beside(90), 55)), (false, false), "{name}");
    }
}

#[test]
fn a_clip_around_a_fixed_box_scrolls() {
    let mut doc = load(
        "<div style='position:absolute;top:100px;width:100px;height:100px;clip:rect(0,50px,50px,0)'>\
         <div id=c style='position:fixed;z-index:auto;left:10px;top:10px;height:80px'></div></div><p style='height:900px'></p>",
    );
    for (by, top) in [(0.0, None), (50.0, Some(50)), (30.0, Some(20))] {
        doc.scroll_viewport_by(0.0, -by);
        doc.resolve_at_time_origin();
        let image = render(&mut doc, 1);
        for y in (5..100).step_by(10) {
            let shown = top.is_some_and(|top| (top.max(10)..90.min(top + 50)).contains(&y));
            assert_eq!(at(&doc, &image, 1, (30, y)), (shown, shown), "{top:?} {y}");
            assert_eq!(at(&doc, &image, 1, (60, y)), (false, false), "{top:?} {y}");
        }
    }
}

#[test]
fn a_clip_in_a_fixed_box_does_not_scroll() {
    let mut doc = load(
        "<div style='position:fixed;left:0;top:0'><div style='position:absolute;width:100px;height:100px;clip:rect(0,50px,50px,0)'>\
         <div id=c style='position:fixed;left:10px;top:10px;height:80px'></div></div></div><p style='height:900px'></p>",
    );
    for by in [0.0, 30.0] {
        doc.scroll_viewport_by(0.0, -by);
        doc.resolve_at_time_origin();
        let image = render(&mut doc, 1);
        assert_eq!(at(&doc, &image, 1, (30, 45)), (true, true), "{by}");
        assert_eq!(at(&doc, &image, 1, (30, 55)), (false, false), "{by}");
    }
}

#[test]
fn empty_clips_take_no_hits() {
    for (k, c) in [
        ("", ""),
        ("", "z-index:auto;position:static"),
        ("height:0;width:50px", ""),
    ] {
        let doc = load(&format!(
            "<div id=r><div id=k style='width:0;{k}'><div id=c style='{c}'></div></div></div>"
        ));
        let hit = doc.hit(0.0, 0.0).map(|hit| hit.node_id);
        assert_ne!(hit, Some(id(&doc, "#c")), "{k} {c}");
    }
}

/// `clip` also clips the box itself, for the pointer as well.
#[test]
fn the_clip_property_limits_hits() {
    let doc = load(
        "<div id=r><div id=c style='position:absolute;clip:rect(0,50px,50px,auto)'></div></div>",
    );
    let hit = |x, y| doc.hit(x, y).map(|hit| hit.node_id);
    assert_eq!(hit(25.0, 25.0), Some(id(&doc, "#c")));
    assert_eq!(hit(75.0, 25.0), Some(id(&doc, "#r")));
    let doc = load("<div id=r><div id=c style='position:absolute;clip:rect(0,0,0,0)'></div></div>");
    let hit = doc.hit(0.0, 0.0).map(|hit| hit.node_id);
    assert_eq!(hit, Some(id(&doc, "#r")));
}

/// `cargo test --release -p blitz-tests --test all hoisted_clip -- --ignored --nocapture`
#[test]
#[ignore = "prints timings"]
fn timings() {
    let median = |f: &mut dyn FnMut()| {
        let mut times: Vec<Duration> = (0..9)
            .map(|_| {
                let start = Instant::now();
                f();
                start.elapsed()
            })
            .collect();
        times.sort();
        times[4]
    };
    let child = "<div style='position:relative;z-index:1;width:200px;height:2px'></div>";
    let nest = |depth: usize, content: &str| {
        let open = "<div style='overflow:hidden;width:100px'>".repeat(depth);
        format!("{open}{content}{}", "</div>".repeat(depth))
    };
    let pages = [
        ("20,000 children, no clip", child.repeat(20_000)),
        (
            "20,000 children in one clip",
            nest(1, &child.repeat(20_000)),
        ),
        (
            "20,000 children in 25 clips",
            nest(25, &child.repeat(20_000)),
        ),
        (
            "20,000 clips with a child each",
            nest(1, child).repeat(20_000),
        ),
        (
            "the same with rounded corners",
            nest(1, child)
                .replace("width:100px", "width:100px;border-radius:1px")
                .repeat(20_000),
        ),
        ("1,000 nested clips", nest(1_000, child)),
        ("1,000 nested clips with a child each", {
            let open = format!("<div style='overflow:hidden;width:100px'>{child}").repeat(1_000);
            format!("{open}{}", "</div>".repeat(1_000))
        }),
    ];
    let run = move || {
        for (name, html) in pages {
            let mut doc = load(&html);
            let root = doc.root_element().id;
            let mut flip = false;
            let resolve = median(&mut || {
                flip = !flip;
                let value = if flip { "red" } else { "blue" };
                doc.mutate().set_style_property(
                    root,
                    "overflow",
                    ["hidden", "clip"][flip as usize],
                );
                doc.mutate().set_style_property(root, "color", value);
                doc.resolve_at_time_origin();
            });
            let mut commands = 0;
            // With nothing remembered, as after each layout or scroll
            let mut paint = || {
                let mut scene = Scene::new();
                paint_scene(&mut scene, &mut doc, 1.0, SIZE, SIZE, 0, 0);
                commands = scene.commands.len();
            };
            let start = Instant::now();
            paint();
            let first_paint = start.elapsed();
            let paint = median(&mut paint);
            doc.mutate().set_style_property(root, "color", "green");
            doc.resolve_at_time_origin();
            let start = Instant::now();
            doc.hit(50.0, 299.0);
            let first_hit = start.elapsed();
            let hit = median(&mut || {
                doc.hit(50.0, 299.0);
            });
            println!(
                "{name}: resolve {resolve:?}, paint {first_paint:?} then {paint:?} ({commands} commands), hit {first_hit:?} then {hit:?}"
            );
        }
    };
    let thread = std::thread::Builder::new().stack_size(1 << 30).spawn(run);
    thread.unwrap().join().unwrap();
}
