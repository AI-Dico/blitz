use anyrender::render_to_buffer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::{
    BaseDocument, BoundingRect, DocumentConfig, FontContext, NodeId, build_single_font_ctx,
};
use blitz_html::HtmlDocument;
use blitz_paint::paint_scene;
use blitz_traits::shell::{ColorScheme, Viewport};

fn load(html: &str) -> BaseDocument {
    thread_local! {
        static FONT: FontContext = build_single_font_ctx(include_bytes!(
            "../../../examples/todomvc/assets/DejaVuSans.woff2"
        ));
    }
    let config = DocumentConfig {
        viewport: Some(Viewport::new(400, 400, 1.0, ColorScheme::Light)),
        font_ctx: Some(FONT.with(Clone::clone)),
        incremental: Some(true),
        ..Default::default()
    };
    let html = format!(
        "<!doctype html><style>body{{margin:0;background:white}}table{{border-spacing:0}}td{{padding:0}}</style>{html}"
    );
    let mut doc = HtmlDocument::from_html(&html, config).into_inner();
    doc.resolve_at_time_origin();
    doc
}

fn id(doc: &BaseDocument, selector: &str) -> NodeId {
    doc.query_selector(selector).unwrap().expect(selector)
}

fn rect(doc: &BaseDocument, selector: &str) -> BoundingRect {
    doc.get_client_bounding_rect(id(doc, selector)).unwrap()
}

#[test]
fn grid_decoration_excludes_captions() {
    let mut doc = load(
        "<table style='width:100px;height:40px;border:4px solid red;padding:2px;background:blue'>\
        <caption style='height:20px;margin:3px 0 7px'></caption>\
        <tr><td></td></tr><caption id=b style='caption-side:bottom;background:lime'>\
        <div style='height:6px;margin:2px 0'></div></caption></table><div id=after></div>",
    );
    let top = rect(&doc, "caption");
    assert_eq!((top.x, top.y, top.width, top.height), (0., 3., 100., 20.));
    assert_eq!(rect(&doc, "td").y, 36.);
    assert_eq!(rect(&doc, "#b").y, 70.);
    assert_eq!(rect(&doc, "table").height, 80.);
    assert_eq!(rect(&doc, "#after").y, 80.);
    for (y, selector) in [
        (10., "caption"),
        (31., "table"),
        (71., "#b"),
        (75., "#b div"),
    ] {
        assert_eq!(doc.hit(50., y).unwrap().node_id, id(&doc, selector));
    }
    let pixels = render_to_buffer::<VelloCpuImageRenderer, _>(
        |scene| paint_scene(scene, &mut doc, 1., 400, 400, 0, 0),
        400,
        400,
    );
    let pixel = |y: usize| {
        let i = 4 * (400 * y + 50);
        &pixels[i..i + 3]
    };
    assert_eq!(pixel(10), [255, 255, 255]);
    assert_eq!(pixel(31), [255, 0, 0]);
    assert_eq!(pixel(45), [0, 0, 255]);
    assert_eq!(pixel(75), [0, 255, 0]);
}

#[test]
fn side_and_order_through_table_parts() {
    let doc = load(
        "<style>section{display:table-caption;height:10px}</style>\
        <div style='display:table;width:100px;height:40px'>\
        <section id=b style='caption-side:bottom'></section>\
        <div style='display:table-row-group'><div style='display:contents'>\
        <section id=a style='height:50%'></section></div>\
        <div style='display:table-row'><div id=cell style='display:table-cell'></div></div></div>\
        <div style='display:table-header-group'><section id=c></section></div>\
        <section id=d style='caption-side:bottom'></section></div>",
    );
    assert_eq!(
        ["#a", "#c", "#cell", "#b", "#d"].map(|s| rect(&doc, s).y),
        [0., 20., 30., 70., 80.]
    );
}

#[test]
fn fixed_grid_height_in_flow() {
    for parent in ["flex", "grid", "block"] {
        let doc = load(&format!(
            "<div style='display:{parent}'><table style='position:relative;left:5px;margin-left:10px;width:100px;height:40px'>\
            <caption style='caption-side:bottom;height:50%;margin:2px auto;width:60px'>\
            <div id=anchor style='position:absolute;width:1px;height:1px'></div></caption>\
            <tr><td></td></tr></table></div><div id=after></div>"
        ));
        assert_eq!(rect(&doc, "#after").y, 64., "{parent}");
        assert_eq!(rect(&doc, "table").height, 64., "{parent}");
        assert_eq!(rect(&doc, "caption").x, 35., "{parent}");
        assert_eq!(rect(&doc, "#anchor").y, 42., "{parent}");
    }
}

#[test]
fn only_min_content_widens_table() {
    for (parent, table) in [
        ("", ""),
        ("", "float:left"),
        ("display:flex", ""),
        ("display:grid;grid-template-columns:max-content", ""),
    ] {
        let doc = load(&format!(
            "<div style='{parent}'><table style='{table}'>\
            <caption><span style='display:inline-block;width:90px;height:10px'></span> <span style='display:inline-block;width:70px;height:10px'></span></caption>\
            <tr><td><div style='width:30px;height:5px'></div></td></tr></table></div>"
        ));
        for s in ["table", "caption", "td"] {
            assert_eq!(rect(&doc, s).width, 90., "{s} {parent} {table}");
        }
        assert_eq!(rect(&doc, "span:last-child").x, 10.);
        assert_eq!(rect(&doc, "td").y, rect(&doc, "caption").height);
        assert_eq!(
            rect(&doc, "table").height,
            rect(&doc, "caption").height + 5.
        );
    }
}

fn check(doc: &mut BaseDocument, html: &str) {
    doc.resolve_at_time_origin();
    let geometry = |doc: &BaseDocument| {
        doc.query_selector_all("body *")
            .unwrap()
            .into_iter()
            .map(|id| {
                let n = doc.get_node(id).unwrap();
                let l = n.final_layout();
                (
                    doc.node_client_rects(id),
                    l.location,
                    l.size,
                    n.paint_children.borrow().as_ref().map(|p| p.len()),
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(geometry(doc), geometry(&load(html)), "{html}");
}

#[test]
fn restyle_and_edit() {
    let html = |table: &str, display: &str, side: &str, text: &str| {
        format!(
            "<table style='display:{table}'><caption style='display:{display};caption-side:{side}'>{text}</caption><tr><td>x</td></tr></table><div>after</div>"
        )
    };
    let mut doc = load(&html("table", "table-caption", "top", "a"));
    let cap = id(&doc, "caption");
    let table = id(&doc, "table");
    let text = doc.get_node(cap).unwrap().children[0];
    doc.mutate().set_node_text(text, "LongerTitle");
    check(
        &mut doc,
        &html("table", "table-caption", "top", "LongerTitle"),
    );
    assert!(rect(&doc, "caption").width > 50.);
    doc.mutate()
        .set_style_property(cap, "caption-side", "bottom");
    check(
        &mut doc,
        &html("table", "table-caption", "bottom", "LongerTitle"),
    );
    for display in [
        "block",
        "table-caption",
        "none",
        "table-caption",
        "contents",
        "table-caption",
    ] {
        doc.mutate().set_style_property(cap, "display", display);
        check(&mut doc, &html("table", display, "bottom", "LongerTitle"));
    }
    for display in [
        "block", "table", "none", "table", "contents", "table", "flex", "table",
    ] {
        doc.mutate().set_style_property(table, "display", display);
        check(
            &mut doc,
            &html(display, "table-caption", "bottom", "LongerTitle"),
        );
    }
}

#[test]
fn hit_after_rewrap() {
    let html = |width| {
        format!(
            "<table style='width:{width}px'><caption>one two three four five</caption><tr><td>x</td></tr></table>"
        )
    };
    let mut doc = load(&html(200));
    let table = id(&doc, "table");
    doc.mutate().set_style_property(table, "width", "50px");
    check(&mut doc, &html(50));
    let y = rect(&doc, "caption").height as f32 - 2.;
    assert!(y > 40.);
    assert_eq!(doc.hit(1., y).unwrap().node_id, id(&doc, "caption"));
}

#[test]
fn move_remove_and_reinsert() {
    let cap = "<caption>Title</caption>";
    let html = |a: &str, b: &str| {
        format!(
            "<table id=a><tr><td>1</td></tr>{a}</table><table id=b><tr><td>2</td></tr>{b}</table>"
        )
    };
    let mut doc = load(&html(cap, ""));
    let c = id(&doc, "caption");
    let b = id(&doc, "#b");
    doc.mutate().append_children(b, &[c]);
    check(&mut doc, &html("", cap));
    assert_eq!(rect(&doc, "caption").y, rect(&doc, "#b").y);
    doc.mutate().remove_node(c);
    check(&mut doc, &html("", ""));
    doc.mutate().append_children(b, &[c]);
    check(&mut doc, &html("", cap));
}
