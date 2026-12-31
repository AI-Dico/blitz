//! The quirks-mode rules for the root and the body of a quirks-mode document.
//!
//! In quirks mode the `html` element fills the viewport and the `body` element fills the
//! `html` element (the quirks standard, §3.6 and §3.7). The numbers below are the ones
//! Chrome gives for the same page, measured at a 600 by 220 viewport.

use blitz_dom::{DocumentConfig, QuirksMode};
use blitz_html::{HtmlDocument, HtmlProvider};
use blitz_traits::shell::{ColorScheme, Viewport};
use std::sync::Arc;

/// The viewport Chrome was measured at.
const VIEWPORT_WIDTH: u32 = 600;
const VIEWPORT_HEIGHT: u32 = 220;

/// The page: a wrapping flex body, whose second row moves down when the body is taller
/// than its content.
const PAGE: &str = r#"<style>
        body { margin: 10px; display: flex; gap: 14px; flex-wrap: wrap; }
        div { width: 110px; height: 70px; border: 2px solid #333; }
    </style>
    <body>
        <div></div><div></div><div></div><div></div><div></div><div></div>
    </body>"#;

/// The page, laid out at the viewport above.
fn document(quirks_mode: QuirksMode) -> HtmlDocument {
    let mut doc = HtmlDocument::from_html(
        PAGE,
        DocumentConfig {
            viewport: Some(Viewport::new(
                VIEWPORT_WIDTH,
                VIEWPORT_HEIGHT,
                1.0,
                ColorScheme::Light,
            )),
            html_parser_provider: Some(Arc::new(HtmlProvider) as _),
            quirks_mode: Some(quirks_mode),
            ..Default::default()
        },
    );
    doc.resolve_at_time_origin();
    doc
}

/// The size of the root element's box.
fn root_size(doc: &HtmlDocument) -> (f32, f32) {
    let size = doc
        .try_root_element()
        .expect("the document has a root element")
        .final_layout()
        .size;
    (size.width, size.height)
}

/// The size of the body element's box.
fn body_size(doc: &HtmlDocument) -> (f32, f32) {
    let id = doc
        .query_selector("body")
        .expect("the query runs")
        .expect("the document has a body");
    let size = doc
        .get_node(id)
        .expect("the body is a node")
        .final_layout()
        .size;
    (size.width, size.height)
}

#[test]
fn in_quirks_mode_the_root_element_fills_the_viewport() {
    let doc = document(QuirksMode::Quirks);
    assert_eq!(root_size(&doc), (600.0, 220.0));
}

#[test]
fn in_quirks_mode_the_body_fills_the_root_element() {
    let doc = document(QuirksMode::Quirks);
    // The body's margins (10px on each side) are its own, so its border box is the root
    // element's content box less them.
    assert_eq!(body_size(&doc), (580.0, 200.0));
}

#[test]
fn in_standards_mode_the_body_is_as_tall_as_its_content() {
    let doc = document(QuirksMode::NoQuirks);
    assert_eq!(body_size(&doc), (580.0, 162.0));
}

#[test]
fn a_body_taller_than_the_viewport_still_grows() {
    // The rules take the larger of the viewport's height and the height the box would have
    // anyway, so a document with more content than the viewport is as tall as its content.
    let page = "<style>body { margin: 8px } #tall { height: 400px }</style>\
               <body><div id=\"tall\"></div></body>";
    let mut doc = HtmlDocument::from_html(
        page,
        DocumentConfig {
            viewport: Some(Viewport::new(
                VIEWPORT_WIDTH,
                VIEWPORT_HEIGHT,
                1.0,
                ColorScheme::Light,
            )),
            html_parser_provider: Some(Arc::new(HtmlProvider) as _),
            quirks_mode: Some(QuirksMode::Quirks),
            ..Default::default()
        },
    );
    doc.resolve_at_time_origin();
    assert_eq!(root_size(&doc), (600.0, 416.0));
    assert_eq!(body_size(&doc), (584.0, 400.0));
}

use QuirksMode::{LimitedQuirks, NoQuirks, Quirks};
use blitz_dom::{BaseDocument, CopyStyleGetters, NodeId, QualName, local_name, ns};
use blitz_html::DocumentHtmlParser;

fn config(mode: Option<QuirksMode>, height: u32) -> DocumentConfig {
    DocumentConfig {
        viewport: Some(Viewport::new(600, height, 1.0, ColorScheme::Light)),
        html_parser_provider: Some(Arc::new(HtmlProvider)),
        quirks_mode: mode,
        ..Default::default()
    }
}

fn load(html: &str, mode: QuirksMode) -> HtmlDocument {
    let mut doc = HtmlDocument::from_html(html, config(Some(mode), 220));
    doc.resolve_at_time_origin();
    doc
}

fn id(doc: &BaseDocument, selector: &str) -> NodeId {
    doc.query_selector(selector).unwrap().unwrap()
}
fn height(doc: &BaseDocument, selector: &str) -> f32 {
    doc.get_node(id(doc, selector))
        .unwrap()
        .final_layout()
        .size
        .height
}
fn color(doc: &BaseDocument, selector: &str) -> [u8; 3] {
    let c = doc
        .get_node(id(doc, selector))
        .unwrap()
        .primary_styles()
        .unwrap()
        .clone_color();
    let rgb = c.raw_components();
    [rgb[0], rgb[1], rgb[2]].map(|v| (v * 255.).round() as u8)
}
fn attr(doc: &mut BaseDocument, selector: &str, name: &str, val: &str) {
    let node = id(doc, selector);
    doc.mutate()
        .set_attribute(node, QualName::new(None, ns!(), name.into()), val);
    doc.resolve_at_time_origin();
}

#[test]
fn parser_decides_before_author_css() {
    for (doctype, expected) in [
        ("", Quirks),
        ("<!doctype html>", NoQuirks),
        (
            r#"<!DOCTYPE HTML PUBLIC "-//W3C//DTD HTML 4.01 Transitional//EN" "http://www.w3.org/TR/html4/loose.dtd">"#,
            LimitedQuirks,
        ),
    ] {
        // §§3.1, 3.2: "The hashless hex color quirk", "The unitless length quirk".
        let html = format!(
            "<!--before-->{doctype}<html style='color:ff0000'><style>div{{height:7}}</style><div></div>"
        );
        let mut doc = BaseDocument::new(config(None, 220));
        DocumentHtmlParser::parse_markup_into_mutator(&mut doc.mutate(), &html);
        doc.resolve_at_time_origin();
        assert_eq!(doc.quirks_mode(), expected);
        assert_eq!(
            height(&doc, "div"),
            if expected == Quirks { 7. } else { 0. }
        );
        assert_eq!(
            color(&doc, "html"),
            if expected == Quirks {
                [255, 0, 0]
            } else {
                [0; 3]
            }
        );
        let overridden = load(&html, NoQuirks);
        assert_eq!(height(&overridden, "div"), 0.);
    }
    assert_eq!(load("<!doctype html>", Quirks).quirks_mode(), Quirks);
}

#[test]
fn xml_and_srcdoc_are_standards() {
    let doc = HtmlDocument::from_xml(
        "<html xmlns='http://www.w3.org/1999/xhtml'/>",
        config(Some(Quirks), 220),
    );
    assert_eq!(doc.quirks_mode(), NoQuirks);
    let doc = load("<iframe srcdoc='<p>hi'></iframe>", Quirks);
    let frame = doc.get_node(id(&doc, "iframe")).unwrap().subdoc().unwrap();
    assert_eq!(frame.inner().quirks_mode(), NoQuirks);
}

#[test]
fn override_also_controls_tree_building() {
    for mode in [Quirks, LimitedQuirks, NoQuirks] {
        for prefix in ["", "<!doctype html>"] {
            let doc = load(&format!("{prefix}<p><table></table>"), mode);
            assert_eq!(
                doc.query_selector("p table").unwrap().is_some(),
                mode == Quirks
            );
        }
    }
}

#[test]
fn parsing_exceptions() {
    for mode in [Quirks, NoQuirks] {
        let mut cfg = config(Some(mode), 220);
        cfg.ua_stylesheets
            .push(blitz_dom::UserAgentStylesheet::parse(
                "div { height:8; color:ff0000 }",
            ));
        let mut doc = HtmlDocument::from_html(
            "<style>@supports (width:7) or (color:ff0000) {div{height:10px}}</style><div></div><svg color='ff0000'></svg><img width=20 height=10>",
            cfg,
        );
        doc.resolve_at_time_origin();
        // CSS Values 4, appendix C: "while <quirky-length> must be valid as a <length> when
        // parsing the affected properties in the @supports rule, it is not valid for those
        // properties when used in the CSS.supports() method." Color 4, appendix B: the same.
        assert_eq!(height(&doc, "div"), if mode == Quirks { 10. } else { 0. });
        assert_eq!(color(&doc, "div"), [0; 3]);
        assert_eq!(color(&doc, "svg"), [0; 3]);
        assert_eq!(height(&doc, "img"), 10.);
        // Neither appendix excludes the CSSOM setters.
        assert_eq!(
            doc.style_attr_set_property("", "height", "12", false),
            (mode == Quirks).then(|| "height: 12px;".to_string())
        );
        let div = id(&doc, "div");
        doc.mutate().set_style_property(div, "height", "14");
        doc.resolve_at_time_origin();
        assert_eq!(height(&doc, "div"), if mode == Quirks { 14. } else { 0. });
    }
}

#[test]
fn fragment_cssom_and_supports() {
    for mode in [Quirks, NoQuirks] {
        let mut doc = load("<style>div{}</style><body>", mode);
        let body = id(&doc, "body");
        doc.mutate()
            .set_inner_html(body, "<p><table></table><div style='height:9'></div>");
        doc.resolve_at_time_origin();
        assert_eq!(
            doc.query_selector("p table").unwrap().is_some(),
            mode == Quirks
        );
        let fresh = load(
            "<style>div{}</style><body><p><table></table><div style='height:9'></div>",
            mode,
        );
        assert_eq!(height(&doc, "div"), height(&fresh, "div"));
        assert_eq!(height(&doc, "div"), if mode == Quirks { 9. } else { 0. });
        assert_eq!(
            doc.style_attr_get_property("height:9", "height"),
            if mode == Quirks { "9px" } else { "" }
        );
        assert!(!doc.css_supports_condition("(width: 7)"));
        assert!(!doc.css_supports_condition("(color: ff0000)"));
        let sheet = id(&doc, "style");
        doc.stylesheet_rule_style_set_css_text(sheet, &[0], "color:ff0000")
            .unwrap();
        doc.resolve_at_time_origin();
        assert_eq!(
            color(&doc, "div"),
            if mode == Quirks { [255, 0, 0] } else { [0; 3] }
        );
        attr(&mut doc, "div", "style", "height:12");
        assert_eq!(
            height(&doc, "div"),
            height(&load("<div style='height:12'></div>", mode), "div")
        );
    }
}

#[test]
fn host_mode_before_content_only() {
    let mut doc = BaseDocument::new(config(None, 220));
    let count = doc.useragent_stylesheets().count();
    assert!(doc.set_quirks_mode(Quirks));
    assert_eq!(doc.useragent_stylesheets().count(), count + 1);
    assert!(doc.set_quirks_mode(NoQuirks));
    assert_eq!(doc.useragent_stylesheets().count(), count);
    doc.mutate()
        .create_element(QualName::new(None, ns!(html), local_name!("p")), vec![]);
    assert!(!doc.set_quirks_mode(Quirks));
    assert_eq!(doc.quirks_mode(), NoQuirks);
}

#[test]
fn detached_and_attached_selectors() {
    for mode in [Quirks, NoQuirks, LimitedQuirks] {
        let mut doc = load(
            "<section class='Box'><div class='Foo É' id='Bar'></div></section>",
            mode,
        );
        let div = id(&doc, "div");
        let section = id(&doc, "section");
        assert_eq!(doc.get_element_by_id("bar"), None);
        assert_eq!(doc.get_element_by_id("Bar"), Some(div));
        assert_eq!(
            doc.get_elements_by_class_name("foo").contains(&div),
            mode == Quirks
        );
        assert_eq!(
            doc.query_selector("#bar.foo").unwrap().is_some(),
            mode == Quirks
        );
        doc.mutate().remove_node(section);
        assert_eq!(
            doc.get_elements_by_class_name_in(section, "foo É")
                .contains(&div),
            mode == Quirks
        );
        assert_eq!(doc.matches_selector(div, ".foo").unwrap(), mode == Quirks);
        assert!(!doc.matches_selector(div, ".é").unwrap());
        assert_eq!(doc.closest(div, ".box").unwrap().is_some(), mode == Quirks);
        assert_eq!(
            doc.query_selector_in(section, "#bar").unwrap().is_some(),
            mode == Quirks
        );
    }
}

#[test]
fn hover_active() {
    // §4.1: "must not match elements that would not also match the :any-link selector."
    for mode in [Quirks, NoQuirks] {
        let mut doc = load(
            "<body style='margin:0'><div style='height:40px'></div>",
            mode,
        );
        doc.set_hover_to(5., 5.);
        doc.active_node();
        let div = id(&doc, "div");
        assert!(doc.matches_selector(div, "div:hover:active").unwrap());
        assert!(doc.matches_selector(div, ":is(:hover)").unwrap());
        assert_eq!(
            doc.matches_selector(div, ":hover:active").unwrap(),
            mode != Quirks
        );
        for href in ["", "href=here"] {
            let mut doc = load(
                &format!(
                    "<body style='margin:0'><a {href} style='display:block;height:40px'>x</a>"
                ),
                mode,
            );
            doc.set_hover_to(5., 5.);
            let a = id(&doc, "a");
            assert_eq!(
                doc.matches_selector(a, ":hover").unwrap(),
                mode != Quirks || !href.is_empty()
            );
        }
    }
}

#[test]
fn late_sheet_and_has_invalidation() {
    for mode in [Quirks, NoQuirks] {
        for resize in [false, true] {
            let mut doc = load("<section><div class=Foo></div></section>", mode);
            if resize {
                doc.set_viewport(Viewport::new(600, 400, 1., ColorScheme::Light));
                doc.resolve_at_time_origin();
            }
            let head = id(&doc, "head");
            let css = "<style>.Foo{color:red}section:has(#NaMe.fOo){height:17px}</style>";
            doc.mutate().set_inner_html(head, css);
            doc.resolve_at_time_origin();
            assert_eq!(color(&doc, "div"), [255, 0, 0]);
            attr(&mut doc, "div", "id", "name");
            let fresh = load(
                &format!("{css}<section><div class=Foo id=name></div></section>"),
                mode,
            );
            assert_eq!(height(&doc, "section"), height(&fresh, "section"));
            assert_eq!(
                height(&doc, "section"),
                if mode == Quirks { 17. } else { 0. }
            );
            attr(&mut doc, "div", "class", "other");
            assert_eq!(height(&doc, "section"), 0.);
        }
    }
}

#[test]
fn percentage_through_auto_blocks() {
    // §3.5: "If element has a computed value of the height property that is not auto, then return element."
    // "Otherwise, return the initial containing block." Half of 220, then half of 140.
    for mode in [Quirks, NoQuirks, LimitedQuirks] {
        let page = "<main><section><div style='height:50%'></div></section></main>";
        let mut doc = load(page, mode);
        assert_eq!(height(&doc, "div"), if mode == Quirks { 110. } else { 0. });
        attr(&mut doc, "main", "style", "height:140px");
        let fresh = load(&format!("<style>main{{height:140px}}</style>{page}"), mode);
        assert_eq!(height(&doc, "div"), height(&fresh, "div"));
        assert_eq!(height(&doc, "div"), if mode == Quirks { 70. } else { 0. });
        attr(&mut doc, "section", "style", "position:absolute");
        assert_eq!(height(&doc, "div"), 0.);
    }
}

#[test]
fn inline_flow_root_and_table_body() {
    // §3.7: "Let size be the size of body’s parent element’s content box in the block flow direction minus margins."
    for display in ["block", "flow-root", "table"] {
        let page = format!(
            "<body style='margin:10px;border:1px solid;display:{display}'>Hello <b>world</b>"
        );
        assert_eq!(body_size(&load(&page, Quirks)).1, 200., "{display}"); // 220 - 2*10, including borders
        assert!(body_size(&load(&page, NoQuirks)).1 < 200.);
    }
    assert_eq!(
        root_size(&load("<body style='display:inline'>hello", Quirks)).1,
        220.
    );
}

#[test]
fn used_parent_content_box() {
    // §§3.6-7: "Return the bigger value of size and the normal border box size the element would have according to the CSS specification."
    for (html, body, expected) in [
        ("height:100%", "", 220.),
        ("height:500px", "", 500.),
        ("min-height:500px", "", 500.),
        ("", "min-height:300px", 300.),
        ("", "max-height:100px", 220.), // max(100px or less, 220px)
        ("", "margin:0 calc(50% - 100px)", 220.),
        ("padding:0 calc(50% - 100px)", "", 220.),
        ("max-width:400px;margin:auto", "margin:5% 0", 180.), // 220 - 2 * .05 * 400
        ("min-width:800px", "margin:5% 0", 140.),             // 220 - 2 * .05 * 800
        ("", "margin:calc(5% - 10px) 0", 180.),               // 220 - 2 * (.05 * 600 - 10)
        ("width:300px", "padding:10% 0", 220.),               // padding is within border box
        ("height:300px;box-sizing:border-box;padding:20px", "", 260.), // 300 - 2 * 20
    ] {
        let page = format!("<style>html{{{html}}}body{{margin:0;{body}}}</style><body><div></div>");
        assert_eq!(body_size(&load(&page, Quirks)).1, expected, "{page}");
    }
}

#[test]
fn changing_parent_and_table_floors() {
    // §3.7: "Return the bigger value of size and the normal border box size the
    // element would have according to the CSS specification." 220 - 2 * 10 = 200.
    for mode in [Quirks, NoQuirks] {
        let page = "<body style='margin:10px;display:table'><div style='height:10px'></div>";
        let mut doc = load(page, mode);
        for css in [
            "height:400px",
            "height:100%",
            "",
            "min-height:300px",
            "padding:10px",
        ] {
            attr(&mut doc, "html", "style", css);
            let fresh = load(&format!("<html style='{css}'>{page}"), mode);
            assert_eq!(body_size(&doc), body_size(&fresh), "{mode:?}: {css}");
        }
        attr(
            &mut doc,
            "body",
            "style",
            "display:table;margin:10px;height:30px",
        );
        assert_eq!(body_size(&doc).1, 30.);
    }
}

#[test]
fn percentage_root_body_and_descendant() {
    // §3.5: "If element has a computed value of the height property that is
    // not auto, then return element." Each percentage establishes a new basis.
    for mode in [Quirks, NoQuirks] {
        let page = "<body style='margin:0;height:50%'><main><div style='height:50%'></div></main>";
        let mut doc = load(page, mode);
        for size in [220, 400, 220] {
            doc.set_viewport(Viewport::new(600, size, 1., ColorScheme::Light));
            doc.resolve_at_time_origin();
            let mut fresh = HtmlDocument::from_html(page, config(Some(mode), size));
            fresh.resolve_at_time_origin();
            assert_eq!(height(&doc, "div"), height(&fresh, "div"));
            let basis = if mode == Quirks { size as f32 } else { 0. };
            assert_eq!(height(&doc, "body"), basis / 2.);
            assert_eq!(height(&doc, "div"), basis / 4.);
        }
    }
}

#[test]
fn incremental_root_and_body() {
    let page = "<style>body{margin:10px}</style><body><div>x</div>";
    for mode in [Quirks, NoQuirks] {
        let mut doc = load(page, mode);
        doc.set_viewport(Viewport::new(600, 400, 1., ColorScheme::Light));
        doc.resolve_at_time_origin();
        let mut fresh = HtmlDocument::from_html(page, config(Some(mode), 400));
        fresh.resolve_at_time_origin();
        assert_eq!(body_size(&doc), body_size(&fresh)); // 400 - 2 * 10 in quirks
        for (selector, css) in [
            ("html", "padding-top:50px"),
            ("html", "margin:30px"),
            ("body", "padding:12px"),
            ("body", "margin:25px"),
            ("body", "writing-mode:vertical-rl;margin:0"),
        ] {
            let mut doc = load(page, mode);
            attr(&mut doc, selector, "style", css);
            let fresh = load(&format!("{page}<style>{selector}{{{css}}}</style>"), mode);
            assert_eq!(body_size(&doc), body_size(&fresh), "{css}");
            assert_eq!(root_size(&doc), root_size(&fresh), "{css}");
            if mode == Quirks && css.contains("vertical") {
                // §3.6: "the size of the initial containing block in the block flow direction minus margins."
                assert_eq!(root_size(&doc).0, 600.);
                assert_eq!(body_size(&doc).0, 600.);
            }
        }
    }
}

#[test]
fn second_body_loses_floor() {
    for mode in [Quirks, NoQuirks] {
        let mut doc = load(
            "<body id=old style='margin:0'><div style='height:10px'></div>",
            mode,
        );
        let old = id(&doc, "#old");
        let mut m = doc.mutate();
        let new = m.create_element(QualName::new(None, ns!(html), local_name!("body")), vec![]);
        m.insert_nodes_before(old, &[new]);
        drop(m);
        doc.resolve_at_time_origin();
        assert_eq!(height(&doc, "#old"), 10.); // only the first body fills html
    }
}

#[test]
fn table_inheritance() {
    // §3.12: "Return the used value of the color property of the document’s body element."
    for mode in [Quirks, NoQuirks] {
        let page = "<body style='color:red'><div style='color:blue;font-size:30px'><table><tr><td>x</td></tr></table></div>";
        let mut doc = load(page, mode);
        assert_eq!(
            color(&doc, "td"),
            if mode == Quirks {
                [255, 0, 0]
            } else {
                [0, 0, 255]
            }
        );
        assert_eq!(
            doc.resolved_style_value(id(&doc, "table"), "font-size"),
            if mode == Quirks { "16px" } else { "30px" }
        );
        attr(&mut doc, "body", "style", "color:lime");
        let fresh = load(&page.replace("red", "lime"), mode);
        assert_eq!(color(&doc, "td"), color(&fresh, "td"));
        attr(&mut doc, "table", "style", "color:inherit");
        assert_eq!(color(&doc, "td"), [0, 0, 255]);
        // §3.12: "the initial value of the color property must be quirk-inherit".
        attr(&mut doc, "table", "style", "color:initial");
        assert_eq!(
            color(&doc, "td"),
            if mode == Quirks { [0, 255, 0] } else { [0; 3] }
        );
        attr(&mut doc, "body", "style", "color:red");
        let fresh = load(
            &page.replace("<table>", "<table style='color:initial'>"),
            mode,
        );
        assert_eq!(color(&doc, "td"), color(&fresh, "td"));
    }
}

#[test]
fn quirks_ua_sheet() {
    for mode in [Quirks, NoQuirks, LimitedQuirks] {
        let doc = load(
            "<body><p>x</p><form style='font-size:12px'></form><li>x</li><textarea></textarea><img align=LEFT>",
            mode,
        );
        let value = |s, p| doc.resolved_style_value(id(&doc, s), p);
        let q = mode == Quirks;
        // HTML: "form { margin-block-end: 1em; }" 1em = 12px.
        assert_eq!(
            value("form", "margin-bottom"),
            if q { "12px" } else { "0px" }
        );
        assert_eq!(value("p", "margin-top"), if q { "0px" } else { "16px" });
        assert_eq!(
            value("li", "list-style-position"),
            if q { "inside" } else { "outside" }
        );
        assert_eq!(
            value("textarea", "box-sizing"),
            if q { "border-box" } else { "content-box" }
        );
        assert_eq!(value("img", "margin-right"), if q { "3px" } else { "0px" });
    }
}

#[test]
fn decoration_stops_at_table() {
    // §3.11: "In quirks mode, text decoration must not propagate into table elements."
    for mode in [Quirks, NoQuirks] {
        let mut doc = load(
            "<style>body{text-decoration:underline solid red 3px}table,tbody,tr,td{display:inline}</style><table><tr><td>text</td></tr></table>",
            mode,
        );
        let pixels = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
            |scene| blitz_paint::paint_scene(scene, &mut doc, 1., 600, 220, 0, 0),
            600,
            220,
        );
        let underline = pixels
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| p[0] > 200 && p[1] < 50 && p[2] < 50);
        assert_eq!(underline, mode == NoQuirks);
    }
}

#[test]
fn decoration_does_not_bridge_table() {
    // §3.11: "text decoration must not propagate into table elements."
    // Two decorated runs on either side must not form one continuous line.
    for mode in [NoQuirks, Quirks] {
        let mut doc = load(
            "<style>body{text-decoration:underline solid red 3px}table,tbody,tr,td{display:inline}td{padding:0}</style>one<table><tr><td>middle</td></tr></table>two",
            mode,
        );
        let pixels = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
            |scene| blitz_paint::paint_scene(scene, &mut doc, 1., 600, 220, 0, 0),
            600,
            220,
        );
        let mut red = [false; 600];
        for (i, p) in pixels.as_chunks::<4>().0.iter().enumerate() {
            red[i % 600] |= p[0] > 200 && p[1] < 50 && p[2] < 50;
        }
        let segments = red.split(|v| !v).filter(|run| !run.is_empty()).count();
        assert_eq!(segments, if mode == Quirks { 2 } else { 1 });
    }
}

#[test]
fn substantial_text_and_blank_margins() {
    // HTML §15.3.9: "A node is substantial if it is a text node that is not
    // inter-element whitespace, or if it is an element node."
    for mode in [Quirks, NoQuirks] {
        let mut doc = load("<body>before<p> </p>", mode);
        let p = id(&doc, "p");
        let margins = |doc: &BaseDocument| {
            ["margin-top", "margin-bottom"].map(|prop| doc.resolved_style_value(id(doc, "p"), prop))
        };
        // The default paragraph margins are 1em at the default 16px size.
        assert_eq!(margins(&doc), ["16px", "16px"]);
        let text = doc.get_node(id(&doc, "body")).unwrap().children[0];
        doc.mutate().set_node_text(text, " ");
        doc.resolve_at_time_origin();
        assert_eq!(margins(&doc), margins(&load("<body> <p> </p>", mode)));
        assert_eq!(
            margins(&doc),
            if mode == Quirks {
                ["0px", "0px"]
            } else {
                ["16px", "16px"]
            }
        );
        let inner = doc.get_node(p).unwrap().children[0];
        doc.mutate().append_text_to_node(inner, "x").unwrap();
        doc.resolve_at_time_origin();
        assert_eq!(margins(&doc), margins(&load("<body> <p> x</p>", mode)));
    }
}

#[test]
fn percentage_basis_changes() {
    // §3.5: "If element has a computed value of the position property that is absolute,
    // or if element is a not a block container or a table wrapper box, then return element."
    for mode in [Quirks, NoQuirks] {
        let page =
            "<main><section><article><div style='height:50%'></div></article></section></main>";
        let mut doc = load(page, mode);
        doc.set_viewport(Viewport::new(600, 400, 1., ColorScheme::Light));
        doc.resolve_at_time_origin();
        for (css, basis) in [
            ("", 400.),
            ("position:absolute", 0.),
            ("position:relative", 400.),
            ("height:140px", 140.),
            ("height:180px", 180.),
            ("height:auto", 400.),
        ] {
            attr(&mut doc, "main", "style", css);
            let mut fresh = HtmlDocument::from_html(
                &format!("<style>main{{{css}}}</style>{page}"),
                config(Some(mode), 400),
            );
            fresh.resolve_at_time_origin();
            assert_eq!(height(&doc, "div"), height(&fresh, "div"), "{mode:?} {css}");
            assert_eq!(
                height(&doc, "div"),
                if mode == Quirks { basis / 2. } else { 0. },
                "{css}"
            );
        }
    }
}

#[test]
fn body_exclusions_and_vertical_root() {
    for mode in [Quirks, NoQuirks] {
        for css in [
            "position:absolute",
            "position:fixed",
            "float:left",
            "display:inline-block",
            "height:10px",
        ] {
            let page = format!("<body style='margin:0;{css}'><div style='height:10px'></div>");
            assert_eq!(body_size(&load(&page, mode)).1, 10., "{css}");
        }
        // §3.6 requires "the computed value of the width property of element is auto"
        // in vertical writing modes. The author specified 100px.
        let doc = load(
            "<html style='writing-mode:vertical-rl;width:100px'><body style='margin:0'>",
            mode,
        );
        assert_eq!(root_size(&doc).0, 100.);
        if mode == Quirks {
            assert_eq!(body_size(&doc).0, 100.);
        }
    }
}

#[test]
fn linked_imported_and_inserted_styles() {
    use blitz_traits::net::{Bytes, NetHandler, NetProvider, Request};
    struct Resources;
    impl NetProvider for Resources {
        fn fetch(&self, _: usize, request: Request, handler: Box<dyn NetHandler>) {
            let data = match request.url.path() {
                "/main.css" => {
                    "@import 'quirk.css' supports(width:7); @import 'child.css'; div{height:7} @supports (height:7){div{height:20px}}"
                }
                "/child.css" => {
                    "div{color:ff0000} @media all{@supports (color:ff0000){div{color:blue}}}"
                }
                "/quirk.css" => "body{margin-top:3px}",
                "/frame" => "<p>quirks",
                _ => unreachable!(),
            };
            handler.bytes(request.url.to_string(), Bytes::from_static(data.as_bytes()));
        }
    }
    for mode in [Quirks, NoQuirks] {
        let mut cfg = config(Some(mode), 220);
        cfg.net_provider = Some(Arc::new(Resources));
        cfg.base_url = Some("https://example.org/".into());
        let mut doc = HtmlDocument::from_html(
            "<link rel=stylesheet href=main.css><style></style><div></div><iframe src=frame></iframe>",
            cfg,
        );
        doc.resolve_at_time_origin();
        let frame = doc.get_node(id(&doc, "iframe")).unwrap().subdoc().unwrap();
        assert_eq!(frame.inner().quirks_mode(), Quirks);
        assert_eq!(height(&doc, "div"), if mode == Quirks { 20. } else { 0. });
        assert_eq!(
            color(&doc, "div"),
            if mode == Quirks { [0, 0, 255] } else { [0; 3] }
        );
        assert_eq!(
            doc.resolved_style_value(id(&doc, "body"), "margin-top"),
            if mode == Quirks { "3px" } else { "8px" }
        );
        let sheet = id(&doc, "style");
        doc.stylesheet_insert_rule(sheet, &[], "div{height:11}", 0)
            .unwrap();
        doc.stylesheet_insert_rule(sheet, &[], "@supports (width:7){div{height:25px}}", 1)
            .unwrap();
        doc.stylesheet_rule_style_set_property(sheet, &[0], "width", "42", false)
            .unwrap();
        doc.resolve_at_time_origin();
        assert_eq!(height(&doc, "div"), if mode == Quirks { 25. } else { 0. });
        let width = doc.get_node(id(&doc, "div")).unwrap();
        let width = width.final_layout().size.width;
        assert_eq!(width == 42., mode == Quirks);
    }
}

#[test]
fn margin_quirks_do_not_leak_through_style_sharing() {
    // HTML §15.3.9 only takes the margin of an element that "has no substantial previous
    // siblings". The two paragraphs are alike in every other way.
    for mode in [Quirks, NoQuirks] {
        for html in [
            "<body><p>a</p>text<p>b</p>text",
            "<body><p>a</p><table></table><p>b</p>text",
            "<table><tr><td><p>a</p>x<td>x<p>b</p>x</table>",
        ] {
            let doc = load(html, mode);
            let tops: Vec<_> = doc
                .query_selector_all("p")
                .unwrap()
                .iter()
                .map(|&p| doc.resolved_style_value(p, "margin-top"))
                .collect();
            let first = if mode == Quirks { "0px" } else { "16px" };
            assert_eq!(tops, [first, "16px"], "{html}");
        }
    }
}

#[test]
fn pages_cannot_use_the_private_predicates() {
    let doc = load(
        "<style>p:state(-blitz-blank), p:state(blank) {display:none}</style><body><p></p>",
        Quirks,
    );
    assert_eq!(doc.resolved_style_value(id(&doc, "p"), "display"), "block");
    assert!(
        doc.query_selector("p:state(-blitz-first)")
            .unwrap()
            .is_none()
    );
}

#[test]
fn margins_follow_the_text_on_both_sides() {
    // The paragraph is neither the first nor the last substantial child at first.
    for (html, i, prop) in [
        ("<body>before<p>x</p>after", 0, "margin-top"),
        (
            "<table><tr><td>before<p>x</p>after</table>",
            2,
            "margin-bottom",
        ),
    ] {
        for remove in [false, true] {
            let mut doc = load(html, Quirks);
            let p = id(&doc, "p");
            assert_eq!(doc.resolved_style_value(p, prop), "16px");
            let parent = doc.get_node(p).unwrap().parent.unwrap();
            let text = doc.get_node(parent).unwrap().children[i];
            if remove {
                doc.mutate().remove_node(text);
            } else {
                doc.mutate().set_node_text(text, " ");
            }
            doc.resolve_at_time_origin();
            assert_eq!(doc.resolved_style_value(p, prop), "0px", "{prop} {remove}");
        }
    }
}

#[test]
fn a_cell_width_overrides_nowrap() {
    // HTML §15.3.8: a cell with "a nowrap attribute but also [...] a width attribute whose
    // value [...] is found to be a length" gets 'white-space: normal' in quirks mode.
    for mode in [Quirks, NoQuirks] {
        for (attrs, wraps) in [
            ("nowrap width=100", true),
            ("nowrap width=0", false),
            ("nowrap width=50%", false),
            ("nowrap", false),
        ] {
            let mut doc = load(&format!("<table><tr><td {attrs}>a b</table>"), mode);
            let nowrap = |doc: &BaseDocument| {
                doc.resolved_style_value(id(doc, "td"), "text-wrap-mode") == "nowrap"
            };
            assert_eq!(nowrap(&doc), !(wraps && mode == Quirks), "{attrs}");
            attr(&mut doc, "td", "width", "20");
            assert_eq!(nowrap(&doc), mode != Quirks, "{attrs}");
        }
        // Only the HTML attribute counts, not one of the same name in a namespace.
        let mut doc = load(
            "<table><tr style='white-space:pre'><td width=100>a  b</table>",
            mode,
        );
        let td = id(&doc, "td");
        let name = QualName::new(None, "urn:test".into(), "nowrap".into());
        doc.mutate().set_attribute(td, name, "");
        doc.resolve_at_time_origin();
        assert_eq!(
            doc.resolved_style_value(td, "white-space-collapse"),
            "preserve"
        );
    }
}

#[test]
fn a_constrained_root_keeps_one_entry_per_hoisted_box() {
    let mut doc = load(
        "<style>html{max-width:400px}</style><body><div style='position:fixed;top:0;height:10px'></div>x",
        Quirks,
    );
    let root = doc.root_element().id;
    for _ in 0..3 {
        assert_eq!(
            doc.get_node(root).unwrap().hoisted_children.borrow().len(),
            1
        );
        doc.resolve_at_time_origin();
    }
}

#[test]
fn a_measured_width_follows_the_basis_of_a_definite_parent() {
    // The image is 100x100, so half of the height is also its width.
    let page = |h: u32| {
        format!(
            "<main style='height:{h}px'><div style='width:fit-content'>\
             <canvas width=100 height=100 style='display:block;height:50%'></canvas></div></main>"
        )
    };
    let width = |doc: &BaseDocument| {
        let node = doc.get_node(id(doc, "div")).unwrap();
        node.final_layout().size.width
    };
    let mut doc = load(&page(300), Quirks);
    assert_eq!(width(&doc), 150.);
    attr(&mut doc, "main", "style", "height:400px");
    assert_eq!(width(&doc), width(&load(&page(400), Quirks)));
    assert_eq!(width(&doc), 200.);
}

#[test]
fn a_second_parse_keeps_tree_and_css_in_one_mode() {
    let mut doc = BaseDocument::new(config(None, 220));
    DocumentHtmlParser::parse_markup_into_mutator(&mut doc.mutate(), "<!doctype html><p>a");
    assert_eq!(doc.quirks_mode(), NoQuirks);
    DocumentHtmlParser::parse_markup_into_mutator(&mut doc.mutate(), "<p id=b><table></table>");
    assert_eq!(doc.quirks_mode(), NoQuirks);
    assert!(doc.query_selector("#b table").unwrap().is_none());
}

#[test]
fn pseudo_elements_of_an_initial_table_inherit_the_body_color() {
    for (mode, before) in [(Quirks, ""), (NoQuirks, ""), (Quirks, "color:currentcolor")] {
        let doc = load(
            &format!(
                "<style>table{{color:initial}}table::before{{content:'x';{before}}}table::after{{content:'y';color:blue}}</style>\
             <body style='color:lime'><table><tr><td>y</table>"
            ),
            mode,
        );
        let table = doc.get_node(id(&doc, "table")).unwrap();
        let rgb = |node: Option<NodeId>| {
            let style = doc.get_node(node.unwrap()).unwrap().primary_styles();
            let c = style.unwrap().clone_color();
            let c = c.raw_components();
            [c[0], c[1], c[2]].map(|v| (v * 255.).round() as u8)
        };
        let expected = if mode == Quirks { [0, 255, 0] } else { [0; 3] };
        assert_eq!(rgb(table.before()), expected);
        assert_eq!(rgb(table.after()), [0, 0, 255]);
    }
}

#[test]
fn a_measured_width_follows_where_the_basis_comes_from() {
    // A percentage min-height or max-height needs a definite parent. The quirk gives none.
    let page = |css: &str| {
        format!(
            "<section style='height:300px'><main style='{css}'>\
             <div style='width:fit-content;min-height:50%;max-height:50%'>\
             <canvas width=100 height=100 style='display:block;height:50%'></canvas></div></main></section>"
        )
    };
    let width = |doc: &BaseDocument| {
        let node = doc.get_node(id(doc, "div")).unwrap();
        node.final_layout().size.width
    };
    let mut doc = load(&page(""), Quirks);
    assert_eq!(width(&doc), 150.);
    attr(&mut doc, "main", "style", "height:300px");
    assert_eq!(width(&doc), width(&load(&page("height:300px"), Quirks)));
}

#[test]
fn an_absolute_root_takes_its_width_from_its_insets() {
    let doc = load(
        "<style>html{position:absolute;left:150px;right:150px;max-width:400px}body{margin:0}</style>\
         <body><div style='width:100%'></div>",
        Quirks,
    );
    let node = doc.get_node(id(&doc, "div")).unwrap();
    assert_eq!(
        (root_size(&doc).0, node.final_layout().size.width),
        (300., 300.)
    );
}

#[test]
fn percentage_limits_use_the_containing_block_of_a_percentage_height() {
    // WPT quirks/percentage-height-quirk-min-height-001 and -002: the containing block only
    // changes for an element whose own height is a percentage.
    for (css, expected) in [
        ("height:0%;min-height:100%", 200.),
        ("height:100%;max-height:25%", 50.),
        ("height:0px;min-height:100%", 0.),
        ("height:100px;max-height:25%", 100.),
    ] {
        let doc = load(
            &format!(
                "<main style='height:200px'><section><div style='{css}'></div></section></main>"
            ),
            Quirks,
        );
        assert_eq!(height(&doc, "div"), expected, "{css}");
    }
}

#[test]
fn an_inside_bullet_keeps_the_line_height() {
    // A list item outside a list has its marker inside in quirks mode (HTML §15.3.7).
    for mode in [Quirks, NoQuirks] {
        for (inner, lines) in [("x", 1.), ("<br>x", 2.), ("<b>x</b>", 1.)] {
            for line_height in [50., 6.] {
                let doc = load(
                    &format!(
                        "<li style='list-style-position:inside;line-height:{line_height}px'>{inner}</li>"
                    ),
                    mode,
                );
                assert_eq!(height(&doc, "li"), lines * line_height, "{inner} {mode:?}");
            }
        }
    }
}

#[test]
fn the_root_obeys_its_max_width_and_centers_in_either_mode() {
    for mode in [Quirks, NoQuirks] {
        let mut doc = load(
            "<style>html{max-width:400px;margin:0 auto}body{margin:0}</style><body><div>x</div>",
            mode,
        );
        let place = |doc: &BaseDocument, selector: &str| {
            let node = doc.get_node(id(doc, selector)).unwrap();
            (
                node.absolute_position(0., 0.).x,
                node.final_layout().size.width,
            )
        };
        assert_eq!(place(&doc, "html"), (100., 400.));
        assert_eq!(place(&doc, "div"), (100., 400.));
        doc.set_viewport(Viewport::new(300, 220, 1., ColorScheme::Light));
        doc.resolve_at_time_origin();
        assert_eq!(place(&doc, "div"), (0., 300.));
    }
}

#[test]
fn a_percentage_child_follows_its_definite_parent() {
    let page = |h: u32| {
        format!(
            "<main style='height:{h}px'><div style='width:fit-content;height:100%'>\
             <canvas width=100 height=100 style='display:block;height:50%'></canvas></div></main>"
        )
    };
    for mode in [Quirks, NoQuirks] {
        let mut doc = load(&page(300), mode);
        attr(&mut doc, "main", "style", "height:400px");
        let width = doc
            .get_node(id(&doc, "div"))
            .unwrap()
            .final_layout()
            .size
            .width;
        assert_eq!(width, 200., "{mode:?}");
    }
}

#[test]
fn a_flex_or_grid_root_fills_its_max_width() {
    for mode in [Quirks, NoQuirks] {
        for display in ["block", "flex", "grid;grid-template-columns:100px"] {
            let doc = load(
                &format!(
                    "<style>html{{display:{display};max-width:400px;margin:0 auto}}body{{width:100px;margin:0}}</style><body>x"
                ),
                mode,
            );
            let root = doc.root_element();
            let place = (
                root.absolute_position(0., 0.).x,
                root.final_layout().size.width,
            );
            assert_eq!(place, (100., 400.), "{mode:?} {display}");
        }
    }
}

#[test]
fn an_anonymous_block_hands_a_definite_height_to_its_content() {
    let page = |h: u32| {
        format!(
            "<main style='height:{h}px'><section style='height:100%;width:600px;justify-items:center'>\
             <canvas width=100 height=100 style='width:auto;height:50%'></canvas><div></div></section></main>"
        )
    };
    let place = |doc: &BaseDocument| {
        let node = doc.get_node(id(doc, "canvas")).unwrap();
        (
            node.absolute_position(0., 0.).x,
            node.final_layout().size.width,
        )
    };
    for mode in [Quirks, NoQuirks] {
        let mut doc = load(&page(200), mode);
        attr(&mut doc, "main", "style", "height:400px");
        assert_eq!(place(&doc), place(&load(&page(400), mode)), "{mode:?}");
        assert_eq!(place(&doc).1, 200., "{mode:?}");
    }
}

#[test]
fn a_measured_width_follows_the_width_of_a_vertical_parent() {
    let page = |w: u32| {
        format!(
            "<main style='writing-mode:vertical-rl;position:relative;width:{w}px;height:300px'>\
             <section style='writing-mode:horizontal-tb;position:absolute;display:flex;width:max-content;\
             max-width:50%;height:80px'><div style='width:150px;flex-shrink:0'></div></section></main>"
        )
    };
    let width = |doc: &BaseDocument| {
        let node = doc.get_node(id(doc, "section")).unwrap();
        node.final_layout().size.width
    };
    let mut doc = load(&page(100), NoQuirks);
    assert_eq!(width(&doc), 50.);
    attr(
        &mut doc,
        "main",
        "style",
        "writing-mode:vertical-rl;position:relative;width:200px;height:300px",
    );
    assert_eq!(width(&doc), width(&load(&page(200), NoQuirks)));
}

fn width(doc: &BaseDocument, selector: &str) -> f32 {
    doc.get_node(id(doc, selector))
        .unwrap()
        .final_layout()
        .size
        .width
}

#[test]
fn lines_without_a_strut() {
    // §3.4: “the element’s line-height must be ignored for the purpose of calculating
    // the minimal height of line boxes within the element. This means that the "strut"
    // is not created.”
    let page = |content: &str| {
        format!(
            "<style>main{{font:16px/60px serif}}i{{line-height:20px}}\
        b{{display:inline-block;width:1px;height:2px}}img{{width:1px;height:1px}}\
        .before:before,.after:after{{content:'x';line-height:22px}}\
        .empty:before{{content:'';border:1px solid;line-height:28px}}\
        .letter:first-letter{{line-height:26px}}</style><main>{content}</main>"
        )
    };
    for mode in [Quirks, LimitedQuirks, NoQuirks] {
        let mut doc = load(&page("x"), mode);
        let main = id(&doc, "main");
        for (content, expected) in [
            ("<img>", 1.),
            ("<b></b>", 2.),
            ("<i>x</i>", 20.),
            ("<i>x</i><br><i>x</i>", 40.),
            ("<br>", 60.),
            ("<b></b> <br>", 2.),
            ("<img> <img>", 60.),
            ("<img>x", 60.),
            ("x<br><img>", 61.),
            ("<i style='float:left'>x</i>", 0.),
            ("<i style='position:absolute'>x</i>", 0.),
            ("<i style='float:left'>x</i><img>", 1.),
            ("<i style='position:absolute'>x</i><img>", 1.),
            ("<span class=before></span>", 22.),
            ("<span class=after></span>", 22.),
            ("<span class=empty></span>", 28.),
            ("<div class=letter>x</div>", 26.),
            ("<li style='list-style-position:inside'><b></b></li>", 60.),
            ("<li><br><b></b></li>", 120.),
        ] {
            doc.mutate().set_inner_html(main, content);
            doc.resolve_at_time_origin();
            let h = height(&doc, "main");
            assert_eq!(
                h,
                height(&load(&page(content), mode), "main"),
                "{mode:?} {content}"
            );
            if mode != NoQuirks {
                assert_eq!(h, expected, "{mode:?} {content}");
            } else if content == "<img>" {
                assert_eq!(h, 60.);
            }
        }
    }
}

fn inline_data<'a>(doc: &'a BaseDocument, selector: &str) -> &'a blitz_dom::node::TextLayout {
    doc.get_node(id(doc, selector))
        .unwrap()
        .element_data()
        .unwrap()
        .inline_layout_data
        .as_deref()
        .unwrap()
}

#[test]
fn text_without_a_matching_font() {
    // §3.3: text that survives collapsing counts even if shaping finds no font.
    let page = |mode, display| {
        let mut cfg = config(Some(mode), 220);
        // build_single_font_ctx maps the font to every common generic. Register
        // just the marker font, as a host without system fonts can do.
        let mut fonts = blitz_dom::build_font_ctx([]);
        assert!(
            !fonts
                .collection
                .register_fonts(blitz_dom::BULLET_FONT.to_vec().into(), None)
                .is_empty()
        );
        cfg.font_ctx = Some(fonts);
        let mut doc = HtmlDocument::from_html(
            &format!(
                "<details open><summary>1</summary><p id=p style='display:{display}'>4</p>\
                 <p id=s><span>4</span></p><p id=i><img width=1 height=1></p><p id=e> </p></details>"
            ),
            cfg,
        );
        doc.resolve_at_time_origin();
        doc
    };
    let expected = height(&page(NoQuirks, "block"), "#p");
    assert!(expected > 0.);
    for mode in [Quirks, LimitedQuirks] {
        let fresh = page(mode, "block");
        let mut doc = page(mode, "none");
        attr(&mut doc, "#p", "style", "display:block");
        assert_eq!(height(&doc, "#p"), height(&fresh, "#p"));
        for selector in ["#p", "#s"] {
            let data = inline_data(&doc, selector);
            assert_eq!(data.text, "4");
            assert!(data.layout.lines().all(|l| l.runs().next().is_none()));
            assert_eq!(height(&doc, selector), expected, "{mode:?} {selector}");
        }
        assert!(height(&doc, "#i") < expected);
        assert_eq!(height(&doc, "#e"), 0.);
    }
}

#[test]
fn aligned_inline_subtree() {
    use anyrender::{Scene, recording::RenderCommand};
    // §3.3 leaves the alignment of text and child boxes within a span alone.
    for align in [
        "top",
        "bottom",
        "text-top",
        "text-bottom",
        "middle",
        "sub",
        "super",
        "5px",
    ] {
        // For parent-relative alignment give the parent its own text. Otherwise
        // the standards-mode strut adds its leading even below text-bottom.
        let sibling = if matches!(align, "top" | "bottom") {
            ""
        } else {
            "y"
        };
        let page = format!(
            "<style>main{{font:16px/20px serif}}span{{vertical-align:{align}}}b{{font-weight:normal}}</style>\
            <main><span>x<img width=10 height=60></span>{sibling}</main>\
            <main><span>a<b>b</b><i style='display:contents'>c</i></span></main>"
        );
        let normal = load(&page, NoQuirks);
        for mode in [Quirks, LimitedQuirks] {
            let mut doc = load(&page, mode);
            let mut scene = Scene::new();
            blitz_paint::paint_scene(&mut scene, &mut *doc, 1.0, 600, 220, 0, 0);
            let mut text = Vec::new();
            for command in &scene.commands {
                if let RenderCommand::GlyphRun(run) = command
                    && let Some(glyph) = run.glyphs.first()
                {
                    text.push(run.transform.as_coeffs()[5] as f32 + glyph.y);
                }
            }
            let img = doc.get_node(id(&doc, "img")).unwrap();
            let reference = normal.get_node(id(&normal, "img")).unwrap();
            assert_eq!(
                img.final_layout().location.y,
                reference.final_layout().location.y,
                "{mode:?} {align}"
            );
            assert_eq!(
                img.absolute_position(0., 0.).y + 60.,
                text[0],
                "{mode:?} {align}"
            );
            let nested = &text[1 + sibling.len()..];
            assert!(
                nested.len() >= 2 && nested.iter().all(|y| *y == nested[0]),
                "{mode:?} {align} {nested:?}"
            );
            assert_eq!(
                height(&doc, "main"),
                height(&normal, "main"),
                "{mode:?} {align}"
            );
        }
    }
}

#[test]
fn text_only_spans_need_one_style() {
    let page = format!("<body>{}", "<a href=#>x</a><br>".repeat(33_000));
    for mode in [NoQuirks, LimitedQuirks, Quirks] {
        assert!(height(&load(&page, mode), "body") > 33_000.);
        let doc = load(
            "<main><span style='vertical-align:top'><i style='vertical-align:bottom'>x</i></span></main>",
            mode,
        );
        let data = inline_data(&doc, "main");
        assert_eq!(data.layout.styles().len(), 3);
        assert!(data.layout.first_baseline().unwrap().is_finite());
    }
}

#[test]
fn decorated_empty_boxes_preserve_breaks() {
    // §3.3 changes a box only “for the purpose of line height calculation”.
    let page = "<style>main{display:inline-block;font:16px/20px serif}i{padding-left:16px}</style>\
        <main id=a>a <i></i> b</main><br><main id=b><i></i> b</main><br>\
        <main id=c style='width:min-content'>aaa <i></i>bbb</main><br>\
        <main id=d>Menu <i></i></main><br><main id=e>Menu <i style='padding-left:10%'></i> item</main><br>\
        <main id=f><img width=1 height=1><i></i></main><br><main id=g>a<br><i></i> b</main><br>\
        <main id=h style='width:min-content'>x<i></i>y</main><br>\
        <main id=j style='width:min-content;white-space:pre-wrap'>aaa <i></i>bbb</main>";
    let measure = |doc: &BaseDocument, selector| {
        (
            width(doc, selector),
            inline_data(doc, selector).layout.len(),
        )
    };
    let normal = load(page, NoQuirks);
    assert_eq!(measure(&normal, "#c").1, 2);
    for mode in [Quirks, LimitedQuirks] {
        let doc = load(page, mode);
        for selector in ["#a", "#b", "#c", "#d", "#e", "#f", "#g", "#h", "#j"] {
            assert_eq!(
                measure(&doc, selector),
                measure(&normal, selector),
                "{mode:?} {selector}"
            );
        }
        assert_eq!(height(&doc, "#f"), 20.);
    }
}

#[test]
fn decorated_empty_box_selection() {
    for mode in [Quirks, LimitedQuirks] {
        let mut doc = load(
            "<main style='display:inline-block;font:16px/20px serif'>a <i style='padding-left:1px'></i> b</main>",
            mode,
        );
        let root = id(&doc, "main");
        let node = doc.get_node(root).unwrap();
        let data = inline_data(&doc, "main");
        let end = data.text.len();
        // The space goes before the box, which takes up some characters of its own
        assert_eq!(data.text.trim_matches('\u{fffc}'), data.text);
        assert_eq!(data.text.replace('\u{fffc}', ""), "a b");
        let source = |i: usize| node.children[i].as_u64();
        assert_eq!(data.offset_map.layout_offset(source(0), 1), Some(1));
        assert_eq!(data.offset_map.layout_offset(source(0), 2), Some(2));
        assert_eq!(data.offset_map.layout_range(source(1)), None);
        assert_eq!(data.offset_map.layout_offset(source(2), 1), Some(end - 1));
        assert_eq!(
            data.offset_map
                .source_position(1, blitz_dom::node::Affinity::Downstream),
            Some((source(0), 1))
        );
        assert_eq!(
            data.offset_map
                .source_position(2, blitz_dom::node::Affinity::Upstream),
            Some((source(0), 2))
        );
        let pos = node.absolute_position(0., 0.);
        assert_eq!(
            doc.find_text_position(pos.x + 1., pos.y + 10.),
            Some((root, 0))
        );
        assert_eq!(
            doc.find_text_position(pos.x + width(&doc, "main") - 1., pos.y + 10.),
            Some((root, end))
        );
        doc.set_text_selection(root, 0, root, end);
        assert_eq!(doc.get_selected_text().as_deref(), Some("a b"));
    }
}

#[test]
fn collapsed_inline_content() {
    // §3.3: “It either contains no text or it contains only collapsed whitespace.”
    // “the border-right-width, border-left-width, padding-right and padding-left
    // properties have a used value of zero and the box has a horizontal writing mode.”
    let page = |css: &str, text: &str| {
        format!(
            "<style>main{{font:16px/20px serif}}span{{line-height:80px;{css}}}i{{line-height:24px}}</style><main><span>{text}</span></main>"
        )
    };
    for mode in [Quirks, LimitedQuirks] {
        for (css, text, expected) in [
            ("", " <i>x</i> ", 24.),
            ("padding-top:3px", "<i>x</i>", 24.),
            ("border-left:5px hidden", "<i>x</i>", 24.),
            ("border-right:1px solid", "<i>x</i>", 80.),
            ("padding-left:1px", "", 80.),
            ("padding-right:10%", "", 80.),
            ("white-space:pre", " ", 80.),
            ("white-space:pre-line", "\n", 80.),
            ("", "<i>x</i> <i>y</i>", 80.),
            ("", "<i><img width=1 height=1></i> ", 1.),
        ] {
            let mut doc = load(&page(css, "x"), mode);
            let span = id(&doc, "span");
            doc.mutate().set_inner_html(span, text);
            doc.resolve_at_time_origin();
            let h = height(&doc, "main");
            assert_eq!(
                h,
                height(&load(&page(css, text), mode), "main"),
                "{css} {text:?}"
            );
            assert_eq!(h, expected, "{mode:?} {css} {text:?}");
        }
    }
}

#[test]
fn line_alignment_and_text_ownership() {
    for mode in [Quirks, LimitedQuirks] {
        let doc = load(
            "<style>main{font:30px/90px serif}span{font:12px/18px serif;vertical-align:super}</style>\
            <main id=a>x<span>y</span></main><main id=b><span>y</span></main>\
            <main id=c><img id=base width=1 height=1><img id=up style='vertical-align:super' width=1 height=1></main>\
            <main id=d style='width:32px;overflow:hidden;white-space:nowrap;text-overflow:ellipsis'>abcdefghijk</main>",
            mode,
        );
        assert_eq!(height(&doc, "#b"), 18.);
        let main = id(&doc, "#a");
        let layout = doc
            .get_node(main)
            .unwrap()
            .element_data()
            .unwrap()
            .inline_layout_data
            .as_ref()
            .unwrap();
        let line = layout.layout.get(0).unwrap();
        let ids: Vec<_> = line
            .runs()
            .flat_map(|r| r.clusters().map(|c| c.style().brush.id))
            .collect();
        assert_eq!(ids, [main, id(&doc, "#a span")]);
        assert_eq!(layout.text, "xy");
        assert!(line.metrics().baseline.is_finite());
        let source = |selector| doc.get_node(id(&doc, selector)).unwrap().children[0].as_u64();
        assert_eq!(
            layout.offset_map.layout_range(source("#a")),
            Some((0..1).into())
        );
        assert_eq!(
            layout.offset_map.layout_range(source("#a span")),
            Some((1..2).into())
        );
        let y = |selector| {
            doc.get_node(id(&doc, selector))
                .unwrap()
                .final_layout()
                .location
                .y
        };
        assert_eq!(y("#base") - y("#up"), 10.);
        let clipped = doc
            .get_node(id(&doc, "#d"))
            .unwrap()
            .element_data()
            .unwrap()
            .inline_layout_data
            .as_ref()
            .unwrap();
        assert!(clipped.text_overflow.is_some());
        assert_eq!(clipped.layout.styles()[0].brush.id, id(&doc, "#d"));
    }
}

const SMALL_TABLE: &str = "<style>table{border-spacing:0;width:25px}td,th{padding:0}img,b{display:inline-block;width:20px;height:2px}</style>";

#[test]
fn cell_image_minimum() {
    // §3.8: “if cell has a computed value of the width property that is auto, img elements
    // that are inline-level replaced elements in that inline formatting context must
    // not have a soft wrap opportunity before or after them.”
    let page = |css: &str, content: &str| {
        format!("{SMALL_TABLE}<table><tr><td style='{css}'>{content}</table>")
    };
    for mode in [Quirks, LimitedQuirks, NoQuirks] {
        assert_eq!(
            width(&load(&page("", "<img><img><img>"), mode), "table"),
            if mode == Quirks { 60. } else { 25. }
        );
        let pair = "<span><img><img></span>";
        let mut doc = load(&page("", pair), mode);
        assert_eq!(
            width(&doc, "table"),
            if mode == Quirks { 40. } else { 25. },
            "{mode:?}"
        );
        for css in ["width:0", "width:25px", "width:auto"] {
            attr(&mut doc, "td", "style", css);
            assert_eq!(
                width(&doc, "table"),
                if mode == Quirks && css == "width:auto" {
                    40.
                } else {
                    25.
                }
            );
            assert_eq!(
                width(&doc, "table"),
                width(&load(&page(css, pair), mode), "table"),
                "{mode:?} {css}"
            );
        }
        for content in [
            "<div><img><img></div>",
            "<span style='display:inline-block'><img><img></span>",
            "<b></b><b></b>",
            "<img><br><img>",
            // The space's own break opportunity survives §3.8.
            "<img> <img> <img>",
            "i <img>",
            "<img> i",
            "<img><img style='position:absolute'>",
        ] {
            assert_eq!(
                width(&load(&page("", content), mode), "table"),
                25.,
                "{mode:?} {content}"
            );
        }
    }
}

#[test]
fn nowrap_sets_a_cell_floor() {
    // §3.9: “the bigger value of cell’s computed value of the width property and the
    // outer min-content width of a table cell.”
    // WPT quirks/table-cell-nowrap-minimum-width-calculation.html compares a padded
    // width:10px cell with a padded cell holding a 10px image. The floor is outer.
    for mode in [Quirks, LimitedQuirks, NoQuirks] {
        for (tag, css, expected, normal) in [
            ("td", "padding:4px", 78., 25.),
            ("th", "padding:4px;box-sizing:border-box", 70., 25.),
            ("td", "width:0", 25., 25.),
            ("td", "width:50%", 25., 25.),
            ("td", "width:70px;max-width:40px", 70., 25.),
            ("td", "width:70px;min-width:90px", 90., 90.),
        ] {
            let page = |nowrap: &str| {
                format!(
                    "{SMALL_TABLE}<table><tr><{tag} {nowrap} colspan=2 style='width:70px;white-space:normal;{css}'></{tag}><tr><td><td></table>"
                )
            };
            let mut doc = load(&page(""), mode);
            attr(&mut doc, tag, "nowrap", "");
            assert_eq!(
                width(&doc, "table"),
                width(&load(&page("nowrap"), mode), "table")
            );
            assert_eq!(
                width(&doc, "table"),
                if mode == Quirks { expected } else { normal },
                "{mode:?} {css}"
            );
            let cell = id(&doc, tag);
            doc.mutate()
                .clear_attribute(cell, QualName::new(None, ns!(), local_name!("nowrap")));
            doc.resolve_at_time_origin();
            assert_eq!(width(&doc, "table"), width(&load(&page(""), mode), "table"));
        }
    }
    for (css, expected) in [
        ("", 70.),
        ("table-layout:fixed", 25.),
        ("border-collapse:collapse", 70.),
    ] {
        // A fixed table is as wide as the columns in its first row, so the cell is in the second.
        let page =
            format!("{SMALL_TABLE}<table style='{css}'><tr><td><tr><td nowrap width=70></table>");
        assert_eq!(width(&load(&page, Quirks), "table"), expected, "{css}");
    }
    let border_box = format!(
        "{SMALL_TABLE}<table style='border-collapse:collapse'><tr><td nowrap style='box-sizing:border-box;width:70px;border:2px solid;padding:4px'></table>"
    );
    assert_eq!(width(&load(&border_box, Quirks), "table"), 70.);
    let page = |body| {
        format!(
            "{SMALL_TABLE}<table style='border-collapse:collapse'><tr><td nowrap style='width:70px;border:2px solid;padding:4px'>{body}</table>"
        )
    };
    let mut doc = load(&page(""), Quirks);
    assert_eq!(width(&doc, "table"), 82.);
    let cell = id(&doc, "td");
    let body = "<img style='width:100px'>";
    doc.mutate().set_inner_html(cell, body);
    doc.resolve_at_time_origin();
    assert_eq!(
        width(&doc, "table"),
        width(&load(&page(body), Quirks), "table")
    );
    assert!(width(&doc, "table") >= 112.);
}

#[test]
fn collapsing_table_uses_box_children() {
    // §3.10: “must have a used value of the height property of 0 and a used value of the
    // border-style property of none.”
    let page = |inside: &str| {
        format!(
            "<style>main{{display:table;box-sizing:border-box;height:60px;border:4px solid}}section{{display:contents}}</style><main>{inside}</main>"
        )
    };
    let limited = |display| {
        format!(
            "<main style='display:table;min-height:60px'><div style='display:{display}'></div></main>"
        )
    };
    let mut table = load(&limited("none"), Quirks);
    assert_eq!(height(&table, "main"), 0.);
    for display in ["table-row", "none"] {
        attr(&mut table, "div", "style", &format!("display:{display}"));
        assert_eq!(
            height(&table, "main"),
            height(&load(&limited(display), Quirks), "main")
        );
    }
    for mode in [Quirks, LimitedQuirks, NoQuirks] {
        let mut doc = load(&page(""), mode);
        let main = id(&doc, "main");
        for (inside, empty) in [
            ("<div style='display:table-row'></div>", false),
            ("", true),
            (
                "<section><div style='display:table-header-group'></div></section>",
                false,
            ),
            ("<div style='display:table-caption'></div>", false),
            // §3.10 requires a column group that “itself has a child table-column box”.
            ("<div style='display:table-column'></div>", true),
            ("<div style='display:table-column-group'></div>", true),
            (
                "<div style='display:table-column-group'><i style='display:table-column'></i></div>",
                false,
            ),
            ("<div style='display:none'></div>", true),
            ("<div style='position:absolute'></div>", true),
            ("&nbsp;", false),
        ] {
            doc.mutate().set_inner_html(main, inside);
            doc.resolve_at_time_origin();
            assert_eq!(
                height(&doc, "main"),
                height(&load(&page(inside), mode), "main"),
                "{inside}"
            );
            let collapse = empty && mode == Quirks;
            assert_eq!(
                height(&doc, "main"),
                if collapse { 0. } else { 60. },
                "{mode:?} {inside}"
            );
            assert_eq!(
                doc.get_node(main).unwrap().final_layout().border.left,
                if collapse { 0. } else { 4. }
            );
        }
    }
}

#[test]
fn cell_height_not_width_is_border_box() {
    // §3.13: “must act as they have used value of the box-sizing property of border-box,
    // but only for the purpose of the height, min-height and max-height properties.”
    for mode in [Quirks, LimitedQuirks, NoQuirks] {
        let page = |css: &str| {
            format!(
                "<style>main{{display:table;border-spacing:0}}section{{display:table-row}}div{{display:table-cell;box-sizing:content-box;width:50px;padding:5px;border:2px solid}}</style><main><section><div style='{css}'></div></section></main>"
            )
        };
        let mut doc = load(&page(""), mode);
        for css in [
            "height:40px",
            "min-height:40px",
            "height:80px;max-height:40px",
        ] {
            attr(&mut doc, "div", "style", css);
            assert_eq!(
                height(&doc, "main"),
                height(&load(&page(css), mode), "main"),
                "{css}"
            );
            assert_eq!(
                height(&doc, "main"),
                if mode == Quirks { 40. } else { 54. },
                "{mode:?} {css}"
            );
            assert_eq!(width(&doc, "main"), 64.);
            assert_eq!(
                doc.resolved_style_value(id(&doc, "div"), "box-sizing"),
                "content-box"
            );
            assert_eq!(
                doc.get_node(id(&doc, "div"))
                    .unwrap()
                    .primary_styles()
                    .unwrap()
                    .clone_box_sizing(),
                style::computed_values::box_sizing::T::ContentBox
            );
        }
    }
}

#[test]
fn used_inline_edges_and_contents() {
    // §3.3 says “have a used value of zero”, not a computed value of zero.
    let page = |width: u32, edge: &str| {
        format!(
            "<main style='width:{width}px;line-height:60px'><span style='{edge}'><img width=1 height=1></span></main>"
        )
    };
    for mode in [Quirks, LimitedQuirks] {
        let mut doc = load(&page(200, ""), mode);
        for (w, edge, h) in [
            (200, "padding-left:1px", 60.),
            (200, "border-left:0 solid", 1.),
            (200, "padding-right:calc(50% - 80px)", 60.),
            (100, "padding-right:calc(50% - 80px)", 1.),
        ] {
            attr(&mut doc, "span", "style", edge);
            attr(
                &mut doc,
                "main",
                "style",
                &format!("width:{w}px;line-height:60px"),
            );
            assert_eq!(
                height(&doc, "main"),
                height(&load(&page(w, edge), mode), "main"),
                "{w} {edge}"
            );
            assert_eq!(height(&doc, "main"), h, "{w} {edge}");
        }
        let mixed = |edge| {
            format!(
                "<main style='line-height:60px'><section></section><span style='{edge}'><img width=1 height=1></span></main>"
            )
        };
        let mut wrapper = load(&mixed(""), mode);
        attr(&mut wrapper, "span", "style", "padding-right:2px");
        assert_eq!(
            height(&wrapper, "main"),
            height(&load(&mixed("padding-right:2px"), mode), "main")
        );
        assert_eq!(height(&wrapper, "main"), 60.);
        attr(&mut doc, "span", "style", "display:contents");
        let span = id(&doc, "span");
        doc.mutate().set_inner_html(span, "x");
        doc.resolve_at_time_origin();
        assert_eq!(height(&doc, "main"), 60.);
    }
}

#[test]
fn image_breaks_are_intrinsic_only() {
    // §3.8: “for the purpose of calculating the min-content width of an inline formatting context”.
    let text_and_image = |white_space| {
        let page = format!(
            "{SMALL_TABLE}<table><tr><td style='white-space:{white_space}'>word<img>word</table>"
        );
        width(&load(&page, Quirks), "table")
    };
    assert_eq!(text_and_image("normal"), text_and_image("nowrap"));
    let doc = load(
        &format!("{SMALL_TABLE}<table><tr><td><img><wbr><img><img id=third><img id=last></table>"),
        Quirks,
    );
    assert_eq!(width(&doc, "table"), 60.);
    let pos = |selector| {
        doc.get_node(id(&doc, selector))
            .unwrap()
            .final_layout()
            .location
    };
    assert_eq!(pos("#third").x, 40.);
    assert_eq!(pos("#last").x, 0.);
    let content = doc
        .get_node(id(&doc, "td"))
        .unwrap()
        .element_data()
        .unwrap()
        .inline_layout_data
        .as_ref()
        .unwrap();
    assert_eq!(content.text, "\u{fffc}".repeat(4));
    let doc = load(
        &format!("{SMALL_TABLE}<table><tr><td><b></b><img><b></b><b></b></table>"),
        Quirks,
    );
    assert_eq!(width(&doc, "table"), 60.);
    let doc = load(
        &format!(
            "{SMALL_TABLE}<table><tr><td><canvas width=20 height=2></canvas><canvas width=20 height=2></canvas></table>"
        ),
        Quirks,
    );
    assert_eq!(width(&doc, "table"), 25.);
}

#[test]
fn host_selected_mode_reaches_lines_and_cells() {
    // The host can change mode until the first element is created.
    let html = "<main style='line-height:60px'><img width=1 height=1></main><table style='height:80px;border:3px solid'></table>";
    for mode in [Quirks, LimitedQuirks, NoQuirks] {
        let mut doc = BaseDocument::new(config(Some(Quirks), 220));
        assert!(doc.set_quirks_mode(NoQuirks));
        assert!(doc.set_quirks_mode(mode));
        DocumentHtmlParser::parse_markup_into_mutator(&mut doc.mutate(), html);
        doc.resolve_at_time_origin();
        let fresh = load(html, mode);
        for tag in ["main", "table"] {
            assert_eq!(height(&doc, tag), height(&fresh, tag));
        }
        assert_eq!(
            height(&doc, "main"),
            if mode == NoQuirks { 60. } else { 1. }
        );
        if mode == Quirks {
            assert_eq!(height(&doc, "table"), 0.);
        }
    }
}

#[test]
fn vertical_line_edges_and_cell_height() {
    // §3.3: “The border-top-width, border-bottom-width, padding-top and padding-bottom
    // properties have a used value of zero and the box has a vertical writing mode”.
    for mode in [Quirks, LimitedQuirks] {
        let doc = load(
            "<style>body{writing-mode:vertical-rl}main{line-height:60px}table{border-spacing:0}td{width:40px;height:50px;padding:5px;box-sizing:content-box}</style>\
            <main id=a><span style='padding-top:1px'><img width=1 height=1></span></main>\
            <main id=b><span style='padding-left:1px'><img width=1 height=1></span></main>\
            <table><tr><td></td></tr></table>",
            mode,
        );
        let vertical =
            taffy::CoreStyle::size(&doc.get_node(id(&doc, "td")).unwrap().layout_style())
                .width
                .value()
                == 50.;
        if vertical && mode == Quirks {
            let page = |w| {
                format!(
                    "<style>body{{writing-mode:vertical-rl}}table{{border-spacing:0}}tr{{height:20px}}td{{padding:0}}</style><table><tr style='width:{w}px'><td></table>"
                )
            };
            let mut rows = load(&page(30), mode);
            attr(&mut rows, "tr", "style", "width:80px");
            assert_eq!(
                width(&rows, "table"),
                width(&load(&page(80), mode), "table")
            );
            assert_eq!(width(&rows, "table"), 80.);
        }
        if vertical {
            assert_eq!(width(&doc, "#a"), 60.);
            assert_eq!(width(&doc, "#b"), 1.);
            assert_eq!(width(&doc, "table"), if mode == Quirks { 40. } else { 50. });
            assert_eq!(height(&doc, "table"), 60.);
        } else {
            assert_eq!(height(&doc, "#a"), 1.);
            assert_eq!(height(&doc, "#b"), 60.);
        }
    }
}

#[test]
fn cell_height_is_a_minimum() {
    // CSS 2.1 §17.5.3 includes “the minimum height (MIN) required by the cells”.
    let page = |size, content| {
        format!(
            "<table style='border-spacing:0'><tr><td style='height:30px;padding:5px;box-sizing:{size};vertical-align:bottom'><div style='height:{content}'></div></td></tr></table>"
        )
    };
    for mode in [Quirks, LimitedQuirks, NoQuirks] {
        for size in ["content-box", "border-box"] {
            let mut doc = load(&page(size, "50%"), mode);
            let floor = if mode == Quirks || size == "border-box" {
                30.
            } else {
                40.
            };
            assert_eq!(height(&doc, "td"), floor);
            assert_eq!(height(&doc, "div"), (floor - 10.) / 2.);
            assert_eq!(
                doc.get_node(id(&doc, "div"))
                    .unwrap()
                    .final_layout()
                    .location
                    .y,
                floor / 2.
            );
            attr(&mut doc, "div", "style", "height:80px");
            let fresh = load(&page(size, "80px"), mode);
            for tag in ["td", "table"] {
                assert_eq!(height(&doc, tag), height(&fresh, tag));
                assert_eq!(height(&doc, tag), 90., "{mode:?} {size} {tag}");
            }
        }
    }
}

#[test]
fn cell_floor_in_spanning_and_collapsed_rows() {
    for mode in [Quirks, LimitedQuirks, NoQuirks] {
        let tall = load(
            "<table style='height:100px;border-spacing:0'><tr><td style='height:30px;padding:0;vertical-align:middle'><div style='height:10px'></div></td></tr></table>",
            mode,
        );
        assert_eq!(height(&tall, "td"), 100.);
        assert_eq!(
            tall.get_node(id(&tall, "div"))
                .unwrap()
                .final_layout()
                .location
                .y,
            45.
        );
        for (table, span) in [("", 2), ("height:50px", 1), ("border-collapse:collapse", 1)] {
            let page = |h| {
                format!(
                    "<style>table{{border-spacing:0;{table}}}td{{padding:0;border:2px solid}}</style>\
                <table><tr><td rowspan={span} style='height:{h}'><div style='height:80px'></div></td><td></td></tr><tr><td></td></tr></table>"
                )
            };
            let auto = load(&page("auto"), mode);
            let doc = load(&page("30px"), mode);
            for tag in ["td", "table"] {
                assert_eq!(
                    height(&doc, tag),
                    height(&auto, tag),
                    "{mode:?} {table} {span} {tag}"
                );
            }
        }
    }
}

#[test]
fn auto_cell_height_with_limits() {
    // §3.13: “elements that have a computed value of the display property of table-cell”.
    for container in ["block", "table"] {
        let page = |css| {
            format!(
                "<main style='display:{container};border-spacing:0'><div style='display:table-cell;box-sizing:content-box;padding:5px;{css}'><section style='height:80px'></section></div></main>"
            )
        };
        let mut doc = load(&page(""), Quirks);
        for css in ["height:30px", "max-height:30px", "min-height:100px"] {
            attr(
                &mut doc,
                "div",
                "style",
                &format!("display:table-cell;box-sizing:content-box;padding:5px;{css}"),
            );
            let fresh = load(&page(css), Quirks);
            assert_eq!(
                height(&doc, "div"),
                height(&fresh, "div"),
                "{container} {css}"
            );
            assert_eq!(
                height(&doc, "div"),
                match (container, css) {
                    (_, "min-height:100px") => 100.,
                    ("table", "height:30px") => 90.,
                    _ => 30.,
                },
                "{container} {css}"
            );
        }
    }
}

#[test]
fn constrained_cell_and_row_share_block_size() {
    // §3.13: “but only for the purpose of the height, min-height and max-height properties.”
    let page = |css| {
        format!(
            "<style>table{{height:100px;border-spacing:0}}td{{padding:5px;box-sizing:content-box}}</style><table><tr><td id=a style='{css}'><div></div><tr><td id=b></table>"
        )
    };
    for mode in [Quirks, LimitedQuirks, NoQuirks] {
        let limits = load(
            "<table style='border-spacing:0;width:20px'><tr><td style='height:30px;min-width:50px;box-sizing:content-box;padding:5px;border:2px solid'></table>",
            mode,
        );
        assert_eq!(width(&limits, "table"), 64.);
        let mut doc = load(&page(""), mode);
        for css in ["height:30px", "height:20px", "height:auto"] {
            attr(&mut doc, "#a", "style", css);
            let fresh = load(&page(css), mode);
            for selector in ["#a", "#b"] {
                assert_eq!(height(&doc, selector), height(&fresh, selector), "{css}");
            }
            if css == "height:30px" {
                let expected = if mode == Quirks { 30. } else { 40. };
                assert_eq!(height(&doc, "#a"), expected);
                assert_eq!(height(&doc, "#b"), 100. - expected);
            }
        }
    }
}
