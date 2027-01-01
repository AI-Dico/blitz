//! The size of an `<svg>` without a size of its own, as the root element and in HTML. The
//! expectations are what Chrome 159 does.

use anyrender::{Scene, recording::RenderCommand};
use blitz_dom::{DocumentConfig, qual_name};
use blitz_html::{HtmlDocument, HtmlProvider};
use blitz_paint::paint_scene;
use blitz_traits::shell::{ColorScheme, Viewport};
use std::sync::Arc;

type Parse = fn(&str, DocumentConfig) -> HtmlDocument;

fn load(source: &str, parse: Parse) -> HtmlDocument {
    load_in(source, parse, (800, 600))
}

fn load_in(source: &str, parse: Parse, (width, height): (u32, u32)) -> HtmlDocument {
    let mut doc = parse(
        source,
        DocumentConfig {
            viewport: Some(Viewport::new(width, height, 1.0, ColorScheme::Light)),
            html_parser_provider: Some(Arc::new(HtmlProvider) as _),
            ..Default::default()
        },
    );
    doc.resolve_at_time_origin();
    doc
}

const CONTENT: &str = "<rect x='40' y='20' width='60' height='80' fill='#f00'/>\
    <rect width='50%' height='50%' fill='#00f'/>";

fn svg_document(attrs: &str) -> HtmlDocument {
    let source = format!("<svg xmlns='http://www.w3.org/2000/svg' {attrs}>{CONTENT}</svg>");
    load(&source, HtmlDocument::from_xml)
}

fn in_html(attrs: &str) -> HtmlDocument {
    let source = format!(
        "<!DOCTYPE html><body style='margin:0'><div style='width:500px;height:300px'><svg {attrs}>{CONTENT}</svg></div>"
    );
    load(&source, HtmlDocument::from_html)
}

fn paint(doc: &mut HtmlDocument) -> Scene {
    let mut scene = Scene::new();
    paint_scene(&mut scene, doc.as_mut(), 1.0, 1600, 1200, 0, 0);
    scene
}

fn paints_red(scene: &Scene) -> bool {
    scene.commands.iter().any(|command| {
        matches!(command, RenderCommand::Fill(fill) if matches!(&fill.brush,
            anyrender::Paint::Solid(c) if c.to_rgba8().to_u8_array() == [255, 0, 0, 255]))
    })
}

/// The size of the `<svg>`, and where its two shapes are painted
fn measure(doc: &mut HtmlDocument) -> [[f64; 4]; 3] {
    let svg = doc.query_selector("svg").unwrap().unwrap();
    let size = doc.get_node(svg).unwrap().final_layout().size;
    let scene = paint(doc);
    let mut shapes = [[255, 0, 0, 255], [0, 0, 255, 255]].map(|color| {
        let mut found = scene.commands.iter().filter_map(|command| match command {
            RenderCommand::Fill(fill) => match &fill.brush {
                anyrender::Paint::Solid(c) if c.to_rgba8().to_u8_array() == color => {
                    Some(fill.transform.transform_rect_bbox(fill.shape.control_box()))
                }
                _ => None,
            },
            _ => None,
        });
        let rect = found.next().expect("a shape of this color");
        [rect.x0, rect.y0, rect.width(), rect.height()]
    });
    for value in shapes.iter_mut().flatten() {
        *value = (*value * 10.0).round() / 10.0;
    }
    [
        [0.0, 0.0, size.width.into(), size.height.into()],
        shapes[0],
        shapes[1],
    ]
}

fn check(load: fn(&str) -> HtmlDocument, cases: &[(&str, [[f64; 4]; 3])]) {
    let wrong: Vec<_> = cases
        .iter()
        .map(|(attrs, expected)| (attrs, measure(&mut load(attrs)), expected))
        .filter(|(_, actual, expected)| actual != *expected)
        .collect();
    assert!(wrong.is_empty(), "(case, actual, expected): {wrong:#?}");
}

const RED: [f64; 4] = [40.0, 20.0, 60.0, 80.0];

#[test]
fn root_element_fills_the_viewport() {
    let full = [0.0, 0.0, 800.0, 600.0];
    let half = [0.0, 0.0, 400.0, 300.0];
    check(
        svg_document,
        &[
            ("", [full, RED, half]),
            ("width='100%' height='100%'", [full, RED, half]),
            ("viewBox='0 0 800 600'", [full, RED, half]),
            (
                "viewBox='200 0 400 600'",
                [full, RED, [0.0, 0.0, 200.0, 300.0]],
            ),
            // The box doesn't have the ratio of the `viewBox`
            (
                "viewBox='0 0 100 100'",
                [
                    full,
                    [340.0, 120.0, 360.0, 480.0],
                    [100.0, 0.0, 300.0, 300.0],
                ],
            ),
            (
                "width='200' viewBox='0 0 100 50'",
                [
                    [0.0, 0.0, 200.0, 600.0],
                    [80.0, 290.0, 120.0, 160.0],
                    [0.0, 250.0, 100.0, 50.0],
                ],
            ),
            (
                "width='200'",
                [[0.0, 0.0, 200.0, 600.0], RED, [0.0, 0.0, 100.0, 300.0]],
            ),
            (
                "height='50%'",
                [[0.0, 0.0, 800.0, 300.0], RED, [0.0, 0.0, 400.0, 150.0]],
            ),
            (
                "width='50' height='40' style='width:200px'",
                [[0.0, 0.0, 200.0, 40.0], RED, [0.0, 0.0, 100.0, 20.0]],
            ),
        ],
    );
}

#[test]
fn in_html_content_without_a_view_box_is_not_scaled() {
    check(
        in_html,
        &[
            ("", [[0.0, 0.0, 300.0, 150.0], RED, [0.0, 0.0, 150.0, 75.0]]),
            (
                "width='200'",
                [[0.0, 0.0, 200.0, 150.0], RED, [0.0, 0.0, 100.0, 75.0]],
            ),
            (
                "height='90'",
                [[0.0, 0.0, 300.0, 90.0], RED, [0.0, 0.0, 150.0, 45.0]],
            ),
            (
                "width='200' height='100' style='width:400px'",
                [[0.0, 0.0, 400.0, 100.0], RED, [0.0, 0.0, 200.0, 50.0]],
            ),
            (
                "viewBox='0 0 100 50'",
                [
                    [0.0, 0.0, 500.0, 250.0],
                    [200.0, 100.0, 300.0, 400.0],
                    [0.0, 0.0, 250.0, 125.0],
                ],
            ),
        ],
    );
}

#[test]
fn percentages_in_the_content_are_of_the_used_size() {
    let half = |width: f64, height: f64| {
        [
            [0.0, 0.0, width, height],
            RED,
            [0.0, 0.0, width / 2.0, height / 2.0],
        ]
    };
    check(
        in_html,
        &[
            ("width='100%' height='100%'", half(500.0, 300.0)),
            ("width='50%' height='80'", half(250.0, 80.0)),
            ("style='max-width:150px'", half(150.0, 150.0)),
            (
                "style='width:100%;max-height:100px' width='400' height='400'",
                half(500.0, 100.0),
            ),
            // Nothing is transferred through the ratio when both sizes are given
            (
                "style='width:300px;height:400px;max-height:100px' viewBox='0 0 300 100'",
                half(300.0, 100.0),
            ),
            // The attributes still give a ratio
            (
                "style='height:auto;width:400px' width='200' height='50'",
                half(400.0, 100.0),
            ),
            (
                "style='padding:10px;box-sizing:border-box' width='200' height='100'",
                [
                    [0.0, 0.0, 200.0, 100.0],
                    [50.0, 30.0, 60.0, 80.0],
                    [10.0, 10.0, 90.0, 40.0],
                ],
            ),
        ],
    );
}

#[test]
fn zoom_scales_the_content() {
    let zoomed_red = [80.0, 40.0, 120.0, 160.0];
    check(
        in_html,
        &[
            (
                "style='zoom:2'",
                [
                    [0.0, 0.0, 600.0, 300.0],
                    zoomed_red,
                    [0.0, 0.0, 300.0, 150.0],
                ],
            ),
            (
                "style='zoom:2' width='100' height='50'",
                [
                    [0.0, 0.0, 200.0, 100.0],
                    zoomed_red,
                    [0.0, 0.0, 100.0, 50.0],
                ],
            ),
        ],
    );
}

#[test]
fn content_follows_the_box_when_only_that_changes() {
    let mut doc = in_html("width='100%' height='100%'");
    let parent = doc.query_selector("div").unwrap().unwrap();
    doc.mutate()
        .set_attribute(parent, qual_name!("style"), "width:200px;height:100px");
    doc.resolve_at_time_origin();
    assert_eq!(
        measure(&mut doc),
        [[0.0, 0.0, 200.0, 100.0], RED, [0.0, 0.0, 100.0, 50.0]]
    );
}

#[test]
fn root_element_follows_the_viewport() {
    let source = format!("<svg xmlns='http://www.w3.org/2000/svg'>{CONTENT}</svg>");
    // The first layout may be before the window has a size
    let mut doc = load_in(&source, HtmlDocument::from_xml, (0, 0));
    for (width, height) in [(800, 600), (400, 200), (400, 300), (0, 0), (600, 600)] {
        doc.set_viewport(Viewport::new(width, height, 1.0, ColorScheme::Light));
        doc.resolve_at_time_origin();
        if width == 0 {
            continue;
        }
        let (width, height) = (width.into(), height.into());
        assert_eq!(
            measure(&mut doc),
            [
                [0.0, 0.0, width, height],
                RED,
                [0.0, 0.0, width / 2.0, height / 2.0]
            ]
        );
    }
}

/// Icons in buttons are often like this
#[test]
fn a_percentage_width_adds_nothing_to_the_min_content_size() {
    let svg = "<svg style='width:100%;height:100%'></svg>";
    for (style, expected) in [
        (
            "display:inline-flex;aspect-ratio:1/1;height:20px",
            (20.0, 20.0),
        ),
        ("display:flex;width:min-content", (0.0, 150.0)),
        ("display:flex;width:max-content", (300.0, 150.0)),
    ] {
        let source = format!(
            "<!DOCTYPE html><div style='display:inline-flex'><span id='box' style='{style}'>{svg}</span></div>"
        );
        let doc = load(&source, HtmlDocument::from_html);
        for selector in ["#box", "svg"] {
            let node = doc.query_selector(selector).unwrap().unwrap();
            let size = doc.get_node(node).unwrap().final_layout().size;
            assert_eq!((size.width, size.height), expected, "{selector} in {style}");
        }
    }
}

#[test]
fn content_is_scaled_to_device_pixels() {
    let mut doc = in_html("width='200' height='100'");
    doc.set_viewport(Viewport::new(1600, 1200, 2.0, ColorScheme::Light));
    doc.resolve_at_time_origin();
    assert_eq!(
        measure(&mut doc),
        [
            [0.0, 0.0, 200.0, 100.0],
            [80.0, 40.0, 120.0, 160.0],
            [0.0, 0.0, 200.0, 100.0]
        ]
    );
}

#[test]
fn an_empty_viewport_or_view_box_draws_nothing() {
    for attrs in ["width='0' height='100'", "viewBox='0 0 0 100'"] {
        for load in [svg_document, in_html] {
            let scene = paint(&mut load(attrs));
            assert!(!paints_red(&scene), "{attrs}");
        }
    }
}

fn size_of(source: &str, parse: Parse, selector: &str) -> (f32, f32) {
    let doc = load(source, parse);
    let node = doc.query_selector(selector).unwrap().unwrap();
    let size = doc.get_node(node).unwrap().final_layout().size;
    (size.width, size.height)
}

#[test]
fn the_box_does_not_depend_on_the_content() {
    for (svg, expected) in [
        (
            "<svg width='50' height='40'><rect width='a'/></svg>",
            (50.0, 40.0),
        ),
        (
            "<svg width='2em' height='1em' style='width:100px;height:auto'></svg>",
            (100.0, 50.0),
        ),
        ("<svg width='-10' height='50'></svg>", (0.0, 50.0)),
    ] {
        let source = format!("<!DOCTYPE html><div style='font-size:20px'>{svg}</div>");
        assert_eq!(
            size_of(&source, HtmlDocument::from_html, "svg"),
            expected,
            "{svg}"
        );
    }
    let source = "<html xmlns='http://www.w3.org/1999/xhtml'><body>\
        <svg xmlns='http://www.w3.org/2000/svg' xmlns:m='urn:m' m:width='40' height='50'/></body></html>";
    assert_eq!(
        size_of(source, HtmlDocument::from_xml, "svg"),
        (300.0, 50.0)
    );
}

#[test]
fn a_percentage_width_keeps_the_automatic_minimum_size() {
    let source = "<!DOCTYPE html><div style='display:flex;width:200px;align-items:flex-start'>\
        <canvas style='width:100%'></canvas><div style='flex:none;width:100px'></div></div>";
    assert_eq!(
        size_of(source, HtmlDocument::from_html, "canvas"),
        (200.0, 100.0)
    );
}

#[test]
fn style_sheets_in_the_content_see_the_attributes() {
    let source = "<!DOCTYPE html><svg width='30' height='20'>\
        <style>svg[width='30'] rect { fill: #f00 }</style><rect width='20' height='20'/></svg>";
    let scene = paint(&mut load(source, HtmlDocument::from_html));
    assert!(paints_red(&scene));
}
