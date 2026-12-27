use blitz_dom::{
    BaseDocument, BoundingRect, DocumentConfig, NodeId, QualName, local_name, ns, qual_name,
};
use blitz_html::HtmlDocument;
use blitz_traits::net::{Bytes, NetHandler, NetProvider, Request};
use blitz_traits::shell::{ColorScheme, Viewport};
use std::sync::{Arc, Mutex};

fn load(html: &str) -> BaseDocument {
    let mut doc = HtmlDocument::from_html(html, config()).into_inner();
    doc.resolve_at_time_origin();
    doc
}

fn config() -> DocumentConfig {
    DocumentConfig {
        viewport: Some(Viewport::new(400, 300, 1.0, ColorScheme::Light)),
        ..Default::default()
    }
}

fn id(doc: &BaseDocument, selector: &str) -> NodeId {
    doc.query_selector(selector).unwrap().expect(selector)
}

fn check_sheet(doc: &mut BaseDocument, html: &str) {
    doc.resolve_at_time_origin();
    let fresh = load(html);
    for property in ["width", "height"] {
        let value = |d: &BaseDocument| d.resolved_style_value(id(d, "#t"), property);
        assert_eq!(value(doc), value(&fresh), "{property}");
    }
    assert_eq!(
        doc.author_stylesheets().count(),
        fresh.author_stylesheets().count()
    );
}

#[test]
fn detached_style_uses_current_text_and_tree_order_on_insertion() {
    let html = "<style>#t{width:20px}</style><div id=t></div>";
    let mut doc = load(html);
    let (style, text) = {
        let mut m = doc.mutate();
        let style = m.create_element(QualName::new(None, ns!(html), local_name!("style")), vec![]);
        let text = m.create_text_node("#t{width:10px}");
        m.append_children(style, &[text]);
        (style, text)
    };
    check_sheet(&mut doc, html);
    let current = "<style>#t{width:30px;height:40px}</style>";
    doc.mutate()
        .set_node_text(text, "#t{width:30px;height:40px}");
    check_sheet(&mut doc, html);
    let other = id(&doc, "style");
    doc.mutate().insert_nodes_before(other, &[style]);
    check_sheet(&mut doc, &format!("{current}{html}"));
    let body = id(&doc, "body");
    doc.mutate().append_children(body, &[style]);
    check_sheet(&mut doc, &format!("{html}{current}"));
}

#[test]
fn removed_style_is_inert_even_if_queued_before_removal() {
    let mut doc = load("<style>#t{height:15px}</style><div id=t></div>");
    let style = id(&doc, "style");
    let text = doc.get_node(style).unwrap().children[0];
    {
        let mut m = doc.mutate();
        m.set_node_text(text, "#t{height:25px}");
        m.remove_node(style);
    }
    check_sheet(&mut doc, "<div id=t></div>");
    doc.mutate().set_node_text(text, "#t{height:35px}");
    check_sheet(&mut doc, "<div id=t></div>");
    let body = id(&doc, "body");
    doc.mutate().append_children(body, &[style]);
    check_sheet(&mut doc, "<div id=t></div><style>#t{height:35px}</style>");
}

#[test]
fn late_stylesheet_response_does_not_style_the_document() {
    #[derive(Default)]
    struct Net(Mutex<Option<Box<dyn NetHandler>>>);
    impl NetProvider for Net {
        fn fetch(&self, _: usize, _: Request, handler: Box<dyn NetHandler>) {
            *self.0.lock().unwrap() = Some(handler);
        }
    }
    let net = Arc::new(Net::default());
    let mut doc = HtmlDocument::from_html(
        "<link rel=stylesheet href='https://example.org/a.css'><div id=t></div>",
        DocumentConfig {
            net_provider: Some(net.clone()),
            ..config()
        },
    )
    .into_inner();
    let link = id(&doc, "link");
    doc.mutate().remove_node(link);
    let handler = net.0.lock().unwrap().take().unwrap();
    handler.bytes(
        "https://example.org/a.css".into(),
        Bytes::from_static(b"#t{width:42px}"),
    );
    check_sheet(&mut doc, "<div id=t></div>");
    assert!(!doc.has_pending_critical_resources());
}

#[test]
fn hover_and_active_follow_the_moved_subtree() {
    fn pressed(left: &str, right: &str) -> BaseDocument {
        let mut doc = load(&format!(
            "<style>body{{margin:0}} #t{{height:40px}} \
            section:hover{{color:red}} section:active{{opacity:0.5}}</style>\
            <section id=a>{left}</section><section id=b>{right}</section>"
        ));
        doc.set_hover_to(10.0, 10.0);
        assert_eq!(doc.get_hover_node_id(), Some(id(&doc, "#t")));
        assert!(doc.active_node());
        doc.resolve_at_time_origin();
        doc
    }
    for subtree in ["<div id=t></div>", "<div><div id=t></div></div>"] {
        let mut doc = pressed(subtree, "");
        let fresh = pressed("", subtree);
        let child = doc.get_node(id(&doc, "#a")).unwrap().children[0];
        let b = id(&doc, "#b");
        doc.mutate().append_children(b, &[child]);
        doc.resolve_at_time_origin();
        assert!(!doc.set_hover_to(10.0, 10.0));
        for selector in ["#a", "#b", "#t", "body"] {
            let state = |d: &BaseDocument| {
                let id = id(d, selector);
                let node = d.get_node(id).unwrap();
                (
                    node.is_hovered(),
                    node.is_active(),
                    d.resolved_style_value(id, "color"),
                    d.resolved_style_value(id, "opacity"),
                )
            };
            assert_eq!(state(&doc), state(&fresh), "{selector}");
        }
    }
}

#[test]
fn removed_subtree_does_not_carry_a_press_to_a_new_parent() {
    let mut doc = load("<div id=a><div id=t style='height:40px'></div></div><div id=b></div>");
    let (a, b, target) = (id(&doc, "#a"), id(&doc, "#b"), id(&doc, "#t"));
    doc.set_hover_to(10.0, 10.0);
    assert_eq!(doc.get_hover_node_id(), Some(target));
    assert!(doc.active_node());
    doc.mutate().remove_node(target);
    assert_eq!(doc.get_hover_node_id(), Some(a));
    assert!(doc.get_node(a).unwrap().is_active());
    doc.clear_hover();
    doc.unactive_node();
    doc.mutate().append_children(a, &[target]);
    doc.mutate().append_children(b, &[target]);
    doc.resolve_at_time_origin();
    let fresh = load("<div id=a></div><div id=b><div id=t style='height:40px'></div></div>");
    for selector in ["#b", "#t"] {
        let state = |d: &BaseDocument| {
            let node = d.get_node(id(d, selector)).unwrap();
            (node.is_hovered(), node.is_active())
        };
        assert_eq!(state(&doc), state(&fresh), "{selector}");
    }
}

fn check_no_box(doc: &BaseDocument, node: NodeId) {
    let rect = doc.get_client_bounding_rect(node).unwrap();
    assert_eq!([rect.x, rect.y, rect.width, rect.height], [0.0; 4]);
    assert!(doc.node_client_rects(node).is_empty());
    assert!(
        doc.inline_fragment_rects(node)
            .is_none_or(|mut rects| rects.next().is_none())
    );
}

fn geometry(doc: &BaseDocument, selector: &str) -> (Option<BoundingRect>, Vec<BoundingRect>) {
    let node = id(doc, selector);
    (
        doc.get_client_bounding_rect(node),
        doc.node_client_rects(node),
    )
}

const BOXES: &str =
    "<div id=outer><div id=box style='width:90px;height:40px'><span>text</span></div></div>";

#[test]
fn display_none_hides_cached_boxes() {
    let mut doc = load(BOXES);
    let outer = id(&doc, "#outer");
    doc.mutate()
        .set_attribute(outer, qual_name!("style"), "display:none");
    doc.resolve_at_time_origin();
    let fresh = load(&BOXES.replace("id=outer", "id=outer style='display:none'"));
    for selector in ["#outer", "#box", "span"] {
        assert_eq!(
            geometry(&doc, selector),
            geometry(&fresh, selector),
            "{selector}"
        );
        check_no_box(&doc, id(&doc, selector));
    }
    doc.mutate().set_attribute(outer, qual_name!("style"), "");
    doc.resolve_at_time_origin();
    let shown = load(BOXES);
    for selector in ["#outer", "#box", "span"] {
        assert_eq!(geometry(&doc, selector), geometry(&shown, selector));
    }
}

#[test]
fn display_contents_keeps_only_descendant_boxes() {
    let mut doc = load("<div><span>text</span></div>");
    let wrapper = id(&doc, "div");
    doc.mutate()
        .set_attribute(wrapper, qual_name!("style"), "display:contents");
    doc.resolve_at_time_origin();
    let fresh = load("<div style='display:contents'><span>text</span></div>");
    check_no_box(&doc, wrapper);
    assert_eq!(geometry(&doc, "div"), geometry(&fresh, "div"));
    assert_eq!(geometry(&doc, "span"), geometry(&fresh, "span"));
    assert!(geometry(&doc, "span").0.unwrap().width > 0.0);
}

#[test]
fn detached_subtree_has_no_client_rects() {
    let mut doc = load(BOXES);
    let outer = id(&doc, "#outer");
    let body = id(&doc, "body");
    let descendants = [id(&doc, "span"), id(&doc, "#box"), outer];
    doc.mutate().remove_node(outer);
    doc.resolve_at_time_origin();
    for node in descendants {
        check_no_box(&doc, node);
    }
    doc.mutate().append_children(body, &[outer]);
    doc.resolve_at_time_origin();
    let shown = load(BOXES);
    for selector in ["#box", "span"] {
        assert_eq!(geometry(&doc, selector), geometry(&shown, selector));
    }
}

#[test]
fn moved_under_hidden_parent_has_no_client_rects() {
    let mut doc = load(&format!("{BOXES}<div hidden></div>"));
    let outer = id(&doc, "#outer");
    let hidden = id(&doc, "[hidden]");
    doc.mutate().append_children(hidden, &[outer]);
    doc.resolve_at_time_origin();
    let fresh = load(&format!("<div hidden>{BOXES}</div>"));
    for selector in ["span", "#box", "#outer"] {
        assert_eq!(geometry(&doc, selector), geometry(&fresh, selector));
        check_no_box(&doc, id(&doc, selector));
    }
}

#[test]
fn style_inside_a_template_does_not_style_the_page() {
    let page = "<div id=t></div>";
    let html = format!("<template><style>#t{{width:20px;height:9px}}</style></template>{page}");
    check_sheet(&mut load(&html), page);
}
