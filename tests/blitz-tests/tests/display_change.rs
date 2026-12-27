//! Changing display must produce the same boxes as parsing the final markup.

use blitz_dom::{BaseDocument, BoundingRect, DocumentConfig, FontContext, build_single_font_ctx};
use blitz_html::HtmlDocument;
use blitz_traits::shell::{ColorScheme, Viewport};

fn load(html: &str) -> BaseDocument {
    // Avoid system font discovery for every document in the matrix.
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
    let mut doc = HtmlDocument::from_html(html, config).into_inner();
    doc.resolve_at_time_origin();
    doc
}

#[derive(Debug, PartialEq)]
struct Geometry {
    layout: [f32; 4],
    fragments: Vec<BoundingRect>,
    paint_children: Option<usize>,
}

fn geometry(doc: &BaseDocument) -> Vec<Geometry> {
    doc.query_selector_all("*")
        .unwrap()
        .into_iter()
        .map(|id| {
            let node = doc.get_node(id).unwrap();
            let l = node.final_layout();
            Geometry {
                layout: [l.location.x, l.location.y, l.size.width, l.size.height],
                fragments: doc.node_client_rects(id),
                // Newly exposed table rows also need paint lists to reach their cells.
                paint_children: node.paint_children.borrow().as_ref().map(|p| p.len()),
            }
        })
        .collect()
}

const ROWS: &str = "<tr><td>x</td></tr>";

#[test]
fn display_pairs() {
    let displays = [
        "block",
        "inline",
        "inline-block",
        "flex",
        "grid",
        "table",
        "table-row",
        "table-cell",
        "list-item",
        "contents",
        "none",
    ];
    for (parent, tag, children) in [
        ("block", "span", "x"),
        ("block", "div", "<div>x</div>"),
        ("block", "div", "<div><div>x</div></div>"),
        ("block", "div", "<span>x</span>"),
        ("block", "table", ROWS),
        ("flex", "div", "<div>x</div>"),
        ("grid", "table", ROWS),
        ("table", "div", "<div style='display:table-cell'>x</div>"),
    ] {
        let html = |display: &str| {
            format!(
                "<!doctype html><div style='display:{parent}'>before\
             <{tag} id=t style='display:{display}'>{children}</{tag}>\
             <b>after</b></div><div>next</div>"
            )
        };
        for to in displays {
            let expected = geometry(&load(&html(to)));
            for from in displays {
                let mut doc = load(&html(from));
                let id = doc.query_selector("#t").unwrap().unwrap();
                doc.mutate().set_style_property(id, "display", to);
                doc.resolve_at_time_origin();
                assert_eq!(geometry(&doc), expected, "{from} -> {to}: {}", html(from));
            }
        }
    }
}

#[test]
fn remove_block() {
    for (tag, children) in [
        ("span", "x"),
        ("table", ROWS),
        ("select", "<option>x</option>"),
    ] {
        let html = format!("<!doctype html>before<{tag} id=t>{children}</{tag}><b>after</b>");
        let mut doc = load(&html);
        let id = doc.query_selector("#t").unwrap().unwrap();
        doc.mutate().set_style_property(id, "display", "block");
        doc.resolve_at_time_origin();
        assert!(!matches!(
            doc.get_node(id)
                .unwrap()
                .element_data()
                .unwrap()
                .special_data,
            blitz_dom::node::SpecialElementData::TableRoot(_)
        ));
        doc.mutate().remove_style_property(id, "display");
        doc.resolve_at_time_origin();
        assert_eq!(geometry(&doc), geometry(&load(&html)), "{tag}");
    }
}

#[test]
fn move_under_none() {
    let moved = "<span><b>x</b></span>";
    let parent = "<div style='color:red;font-size:30px'><div style='display:none' id=hidden>";
    let mut doc = load(&format!("{moved}{parent}</div></div>"));
    let expected = load(&format!("{parent}{moved}</div></div>"));
    let id = doc.query_selector("span").unwrap().unwrap();
    let hidden = doc.query_selector("#hidden").unwrap().unwrap();
    doc.mutate().append_children(hidden, &[id]);
    doc.resolve_at_time_origin();
    for selector in ["span", "b"] {
        let style = |d: &BaseDocument| {
            let id = d.query_selector(selector).unwrap().unwrap();
            ["color", "font-size"].map(|p| d.resolved_style_value(id, p))
        };
        assert_eq!(style(&doc), style(&expected), "{selector}");
    }
    doc.mutate().remove_style_property(hidden, "display");
    doc.resolve_at_time_origin();
    let visible = parent.replace("display:none", "");
    assert_eq!(
        geometry(&doc),
        geometry(&load(&format!("{visible}{moved}</div></div>")))
    );
}

#[test]
fn move_below_an_unstyled_hidden_parent() {
    let moved = "<span><b>x</b></span>";
    let parent = "<div style='color:red;font-size:30px'><div style='display:none'><p id=inner>";
    let mut doc = load(&format!("{moved}{parent}</p></div></div>"));
    let expected = load(&format!("{parent}{moved}</p></div></div>"));
    let id = doc.query_selector("span").unwrap().unwrap();
    let inner = doc.query_selector("#inner").unwrap().unwrap();
    doc.resolve_at_time_origin();
    doc.mutate().append_children(inner, &[id]);
    doc.resolve_at_time_origin();
    for selector in ["span", "b"] {
        let style = |d: &BaseDocument| {
            let id = d.query_selector(selector).unwrap().unwrap();
            ["color", "font-size"].map(|p| d.resolved_style_value(id, p))
        };
        assert_eq!(style(&doc), style(&expected), "{selector}");
    }
}

#[test]
fn hidden_inline_drops_the_boxes_inside_it() {
    let html = |display: &str| {
        format!(
            "a<span id=t style='{display}'><i><em style='display:inline-block'>x</em></i></span>b"
        )
    };
    let mut doc = load(&html(""));
    let id = doc.query_selector("#t").unwrap().unwrap();
    let em = doc.query_selector("em").unwrap().unwrap();
    doc.mutate().set_style_property(id, "display", "none");
    doc.resolve_at_time_origin();
    assert_eq!(geometry(&doc), geometry(&load(&html("display:none"))));
    assert!(doc.get_node(em).unwrap().layout_children.borrow().is_none());
    doc.mutate().remove_style_property(id, "display");
    doc.resolve_at_time_origin();
    assert_eq!(geometry(&doc), geometry(&load(&html(""))));
}

#[test]
fn boxes_moved_into_a_hidden_subtree_are_dropped() {
    let table = "<table id=t><tr><td>cell</td></tr></table>";
    for hidden in ["", "<p>"] {
        for moved in ["#t", "tbody", "tr"] {
            let html = format!("{table}<div style='display:none' id=hidden>{hidden}</div>");
            let mut doc = load(&html);
            let id = |s: &str| doc.query_selector(s).unwrap().unwrap();
            let (moved_id, cell, hidden_id) = (id(moved), id("td"), id("#hidden"));
            let parent = id(if hidden.is_empty() { "#hidden" } else { "p" });
            doc.resolve_at_time_origin();
            {
                // Restyling the hidden element makes Stylo drop the styles below it first.
                let mut m = doc.mutate();
                m.set_style_property(hidden_id, "color", "red");
                m.append_children(parent, &[moved_id]);
            }
            doc.resolve_at_time_origin();
            let cell = doc.get_node(cell).unwrap();
            let element = cell.element_data().unwrap();
            assert!(element.inline_layout_data.is_none(), "{moved} {hidden}");
            assert!(cell.layout_children.borrow().is_none(), "{moved} {hidden}");
        }
    }
}
