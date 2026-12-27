use anyrender::{Paint, Scene, recording::RenderCommand};
use blitz_dom::{
    DocumentConfig, QualName, SvgImageData, SvgParser, SvgSource, ns, qual_name, usvg,
};
use blitz_html::{HtmlDocument, HtmlProvider};
use blitz_paint::paint_scene;
use blitz_traits::net::{Bytes, NetHandler, NetProvider, Request};
use std::sync::{Arc, Mutex};

const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect id="r" width="16" height="16" fill="red"/></svg>"#;

#[derive(Default)]
struct Network(Mutex<Vec<String>>);

impl NetProvider for Network {
    fn fetch(&self, _: usize, request: Request, handler: Box<dyn NetHandler>) {
        let url = request.url.to_string();
        self.0.lock().unwrap().push(url.clone());
        handler.bytes(url, Bytes::from_static(SVG.as_bytes()));
    }
}

fn load(html: &str, config: DocumentConfig) -> HtmlDocument {
    let mut doc = HtmlDocument::from_html(
        html,
        DocumentConfig {
            html_parser_provider: Some(Arc::new(HtmlProvider)),
            ..config
        },
    );
    doc.resolve_at_time_origin();
    doc.resolve_at_time_origin();
    doc
}

fn red_paths(doc: &mut HtmlDocument) -> usize {
    let mut scene = Scene::new();
    paint_scene(&mut scene, doc.as_mut(), 1.0, 800, 600, 0, 0);
    let mut depth = 0;
    for cmd in &scene.commands {
        match cmd {
            RenderCommand::PushLayer(_)
            | RenderCommand::PushClipLayer(_)
            | RenderCommand::PushMaskLayer(_) => depth += 1,
            RenderCommand::PopLayer => depth -= 1,
            _ => {}
        }
        assert!(depth >= 0);
    }
    assert_eq!(depth, 0);
    scene
        .commands
        .iter()
        .filter(|cmd| {
            matches!(cmd, RenderCommand::Fill(fill) if matches!(fill.brush,
            Paint::Solid(c) if c.to_rgba8().to_u8_array() == [255, 0, 0, 255]))
        })
        .count()
}

#[derive(Default)]
struct Parser {
    calls: Mutex<Vec<SvgSource>>,
    /// How many sources had been parsed when each pass started.
    passes: Mutex<Vec<usize>>,
    cost: Option<u64>,
}

impl SvgParser for Parser {
    fn begin_pass(&self) {
        let calls = self.calls.lock().unwrap().len();
        self.passes.lock().unwrap().push(calls);
    }

    fn parse(
        &self,
        source: &[u8],
        kind: SvgSource,
        fonts: &dyn usvg::FontResolver,
    ) -> Option<SvgImageData> {
        self.calls.lock().unwrap().push(kind);
        if kind == SvgSource::Image {
            assert_eq!(source, SVG.as_bytes());
        }
        let cost = self.cost?;
        if std::str::from_utf8(source).unwrap().contains("refuse") {
            return None;
        }
        let resolvers = usvg::Resolvers {
            font: fonts,
            ..Default::default()
        };
        let mut image = SvgImageData::from_data(source, &Default::default(), &resolvers).unwrap();
        assert_eq!(image.paint_cost, 0);
        image.paint_cost = cost;
        Some(image)
    }
}

fn config(parser: &Arc<Parser>, net: &Arc<Network>) -> DocumentConfig {
    DocumentConfig {
        svg_parser: Some(parser.clone()),
        net_provider: Some(net.clone()),
        ..Default::default()
    }
}

fn with_cost(cost: u64) -> DocumentConfig {
    config(
        &Arc::new(Parser {
            cost: Some(cost),
            ..Default::default()
        }),
        &Arc::default(),
    )
}

#[test]
fn every_pass_is_announced_before_it_parses() {
    let parser = Arc::new(Parser::default());
    let mut doc = load(SVG, config(&parser, &Arc::default()));
    assert_eq!(*parser.passes.lock().unwrap(), [0, 1]);
    let rect = doc.get_element_by_id("r").unwrap();
    doc.mutate().set_attribute(rect, qual_name!("fill"), "blue");
    doc.resolve_at_time_origin();
    assert_eq!(*parser.passes.lock().unwrap(), [0, 1, 1]);
    assert_eq!(parser.calls.lock().unwrap().len(), 2);
}

#[test]
fn refused_reparse_clears_old_picture() {
    check_reparse(|| with_cost(1), "refuse");
}

#[test]
fn inline_loads_stay_with_the_parser() {
    let parser = Arc::new(Parser::default());
    let cases = [
        ("image", "href", "https://example.test/one"),
        ("image", "xlink:href", "https://example.test/two"),
        ("feImage", "href", "https://example.test/three"),
        ("rect", "mask", "url(https://example.test/four)"),
        ("rect", "style", "mask:url(https://example.test/five)"),
        ("svg", "style", "background:url(https://example.test/six)"),
    ];
    let markup = |attrs: bool| {
        let mut html =
            String::from("<svg width='16' height='16'><rect width='16' height='16' fill='red'/>");
        for (i, (tag, name, value)) in cases.iter().enumerate() {
            let attr = if attrs {
                format!(" {name}='{value}'")
            } else {
                String::new()
            };
            html.push_str(&format!("<{tag} id='n{i}'{attr}/>"));
        }
        html + "<desc><span><img src='https://example.test/desc' style='background:url(https://example.test/metadata)'></span></desc></svg>"
    };
    let net = Arc::new(Network::default());
    let mut doc = load(&markup(false), config(&parser, &net));
    for (i, (_, name, value)) in cases.iter().enumerate() {
        let id = doc.get_element_by_id(&format!("n{i}")).unwrap();
        let attr = if *name == "xlink:href" {
            qual_name!("href", xlink)
        } else {
            QualName::new(None, ns!(), (*name).into())
        };
        doc.mutate().set_attribute(id, attr, value);
    }
    doc.resolve_at_time_origin();
    assert_eq!(*net.0.lock().unwrap(), Vec::<String>::new());
    let mut fresh = load(&markup(true), config(&parser, &net));
    assert_eq!(*net.0.lock().unwrap(), Vec::<String>::new());
    assert_eq!(red_paths(&mut fresh), 0);
    assert_eq!(red_paths(&mut doc), red_paths(&mut fresh));
    assert!(parser.calls.lock().unwrap().contains(&SvgSource::Inline));
}

#[test]
fn default_parser_still_loads_inline_images() {
    let net = Arc::new(Network::default());
    load(
        "<svg><image href='https://example.test/inner'/></svg>",
        DocumentConfig {
            net_provider: Some(net.clone()),
            ..Default::default()
        },
    );
    assert_eq!(*net.0.lock().unwrap(), ["https://example.test/inner"]);
}

#[test]
fn outer_box_and_foreign_html_still_fetch() {
    let net = Arc::new(Network::default());
    load(
        r#"<svg style="background:url(https://example.test/box)">
        <foreignObject><img src="https://example.test/html" style="background:url(https://example.test/css)"></foreignObject></svg>"#,
        config(&Arc::default(), &net),
    );
    let mut urls = net.0.lock().unwrap();
    urls.sort();
    assert_eq!(
        *urls,
        [
            "https://example.test/box",
            "https://example.test/css",
            "https://example.test/html"
        ]
    );
}

#[test]
fn srcdoc_inherits_parser() {
    let parser = Arc::new(Parser::default());
    let mut doc = load(
        &format!("<iframe srcdoc='{SVG}'></iframe>"),
        config(&parser, &Arc::default()),
    );
    assert!(parser.calls.lock().unwrap().contains(&SvgSource::Inline));
    assert_eq!(red_paths(&mut doc), 0);
}

#[test]
fn image_results_are_local_to_the_document() {
    let net = Arc::new(Network::default());
    let html = "<img id=i src=https://example.test/shared><div style='height:16px;background:url(https://example.test/css)'></div>";
    let allow = Arc::new(Parser {
        cost: Some(0),
        ..Default::default()
    });
    let deny = Arc::new(Parser::default());
    let mut a = load(html, config(&allow, &net));
    let mut b = load(html, config(&deny, &net));
    for parser in [allow, deny] {
        assert_eq!(*parser.calls.lock().unwrap(), [SvgSource::Image; 2]);
    }
    assert_eq!(red_paths(&mut a), 2);
    assert_eq!(red_paths(&mut b), 0);
    assert_eq!(net.0.lock().unwrap().len(), 4);
    let img = b.get_element_by_id("i").unwrap();
    assert!(
        std::iter::from_fn(|| b.pop_pending_event())
            .any(|event| event.target == img && event.name() == "error")
    );
}

fn boxes(count: usize) -> String {
    format!(
        "<style>div {{ position:absolute; width:16px; height:16px; background:url(https://example.test/icon) }}</style>{}",
        "<div></div>".repeat(count)
    )
}

#[test]
fn budget_and_clip_limit_are_independent() {
    let html = boxes(5000);
    let mut doc = load(&html, with_cost(1024 * 1024));
    assert_eq!(red_paths(&mut doc), 64);
    assert_eq!(red_paths(&mut doc), 64);
    let mut free = load(&html, with_cost(0));
    // Each background needs both the box clip and an isolation layer.
    assert_eq!(red_paths(&mut free), 512);
}

#[test]
fn subdocuments_share_one_scene_budget() {
    // Spread the boxes across documents so the layer cap doesn't mask the budget.
    let html = format!(
        "<iframe style='position:absolute' srcdoc='{}'></iframe>",
        boxes(500)
    )
    .repeat(10);
    for (cost, expected) in [(1, 4096), (0, 5000)] {
        let mut doc = load(&html, with_cost(cost));
        assert_eq!(red_paths(&mut doc), expected);
    }
}

#[test]
fn paint_cost_uses_device_pixels() {
    for (scale, cost, expected) in [
        (256, 32 << 20, 1),
        (256, 1 << 63, 0),
        (16384, 0, 2),
        (16385, 0, 0),
    ] {
        let html = format!(
            "<style>svg {{ position:absolute; top:0; left:0; transform-origin:0 0; transform:scaleY({scale}) }}</style>{SVG}{SVG}"
        );
        let mut doc = load(&html, with_cost(cost));
        assert_eq!(red_paths(&mut doc), expected, "scale={scale} cost={cost}");
    }
    // Four times 16 MiB: the cost follows the area.
    let html = format!(
        "<style>svg {{ position:absolute; top:0; left:0; transform-origin:0 0; transform:scale(256) }}</style>{SVG}{SVG}"
    );
    assert_eq!(red_paths(&mut load(&html, with_cost(16 << 20))), 1);
}

fn check_reparse(config: impl Fn() -> DocumentConfig, value: &str) {
    let mut doc = load(SVG, config());
    assert_eq!(red_paths(&mut doc), 1);
    let rect = doc.get_element_by_id("r").unwrap();
    doc.mutate()
        .set_attribute(rect, QualName::new(None, ns!(), "data-test".into()), value);
    doc.resolve_at_time_origin();
    let mut fresh = load(
        &SVG.replace("<rect", &format!("<rect data-test=\"{value}\"")),
        config(),
    );
    assert_eq!(red_paths(&mut fresh), 0);
    assert_eq!(red_paths(&mut doc), red_paths(&mut fresh));
}

#[test]
fn invalid_xml_clears_old_picture_without_hook() {
    check_reparse(DocumentConfig::default, "\x01");
}

#[test]
fn invalid_background_transform_is_not_painted() {
    for (style, expected) in [
        ("background-size:16px", 1),
        ("background-size:1e30px", 0),
        ("background-position:1e38% 0", 0),
    ] {
        let mut doc = load(
            &format!(
                "<div style='width:512px;height:16px;background-image:url(https://example.test/icon);{style}'></div>"
            ),
            DocumentConfig {
                net_provider: Some(Arc::new(Network::default())),
                ..Default::default()
            },
        );
        assert_eq!(red_paths(&mut doc), expected, "{style}");
    }
}
