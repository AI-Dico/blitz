//! HTML Rendering: an unavailable image with alternative text is non-replaced.

use anyrender::render_to_buffer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::{BaseDocument, DocumentConfig, NodeId, ScrollBehavior};
use blitz_html::HtmlDocument;
use blitz_paint::paint_scene;
use blitz_traits::net::{Bytes, NetHandler, NetProvider, Request};
use blitz_traits::shell::{ColorScheme, Viewport};
use markup5ever::{LocalName, QualName, local_name, ns};
use std::sync::{Arc, Mutex};
use taffy::CoreStyle;

#[derive(Default)]
struct Images(Mutex<Vec<(String, Box<dyn NetHandler>)>>);

impl NetProvider for Images {
    fn fetch(&self, _: usize, request: Request, handler: Box<dyn NetHandler>) {
        self.0
            .lock()
            .unwrap()
            .push((request.url.to_string(), handler));
    }
}

impl Images {
    fn finish(&self, doc: &mut BaseDocument) {
        let (url, handler) = self.0.lock().unwrap().pop().unwrap();
        if url.ends_with("ok.svg") {
            handler.bytes(
                url,
                Bytes::from_static(
                    br#"<svg xmlns="http://www.w3.org/2000/svg" width="36" height="28"/>"#,
                ),
            );
        } else {
            handler.error(url, "404".into());
        }
        doc.resolve_at_time_origin();
    }
}

fn parse(body: &str) -> (BaseDocument, Arc<Images>) {
    let images = Arc::new(Images::default());
    let mut doc = HtmlDocument::from_html(
        &format!("<!doctype html><body style='margin:0;font:16px/20px sans-serif'>{body}"),
        DocumentConfig {
            base_url: Some("https://example.test/".into()),
            viewport: Some(Viewport::new(320, 180, 1.0, ColorScheme::Light)),
            net_provider: Some(images.clone()),
            ..Default::default()
        },
    )
    .into_inner();
    doc.resolve_at_time_origin();
    (doc, images)
}

fn load(body: &str) -> BaseDocument {
    let (mut doc, images) = parse(body);
    while !images.0.lock().unwrap().is_empty() {
        images.finish(&mut doc);
    }
    doc
}

fn id(doc: &BaseDocument, name: &str) -> NodeId {
    doc.get_element_by_id(name).unwrap()
}

fn text<'a>(doc: &'a BaseDocument, name: &str) -> Option<&'a str> {
    doc.get_node(id(doc, name))
        .unwrap()
        .element_data()
        .unwrap()
        .inline_layout_data
        .as_ref()
        .map(|l| l.text.as_str())
}

#[track_caller]
fn same_layout(doc: &BaseDocument, expected: &BaseDocument) {
    for name in ["p", "i"] {
        let rects = |d: &BaseDocument| {
            d.node_client_rects(id(d, name))
                .iter()
                .map(|r| (r.x, r.y, r.width, r.height))
                .collect::<Vec<_>>()
        };
        assert_eq!(text(doc, name), text(expected, name), "#{name}");
        assert_eq!(rects(doc), rects(expected), "#{name}");
    }
}

fn change(doc: &mut BaseDocument, attr: LocalName, value: Option<&str>) {
    let i = id(doc, "i");
    let name = QualName::new(None, ns!(), attr);
    if let Some(value) = value {
        doc.mutate().set_attribute(i, name, value);
    } else {
        doc.mutate().clear_attribute(i, name);
    }
    doc.resolve_at_time_origin();
}

#[test]
fn missing_empty_or_invalid_src_renders_text() {
    let span = load("<div id=p>left <span id=i>hello</span> right</div>");
    for src in ["", "src=''", "src='http://[::1'"] {
        let doc = load(&format!(
            "<div id=p>left <img id=i {src} alt=hello> right</div>"
        ));
        same_layout(&doc, &span);
    }
}

#[test]
fn pending_box_becomes_wrapping_text_after_failure() {
    let (mut doc, images) = parse(
        "<div id=p style='width:112px'>one <a href='#'><img id=i src=bad alt='two three four five six' width=80 height=65 style='width:70px;height:60px'></a> seven</div>",
    );
    let i = id(&doc, "i");
    assert!(doc.get_node(i).unwrap().layout_style().is_replaced());
    let size = doc.get_node(i).unwrap().final_layout().size;
    assert_eq!((size.width, size.height), (70.0, 60.0));
    images.finish(&mut doc);
    let span = load(
        "<div id=p style='width:112px'>one <a href='#'><span id=i>two three four five six</span></a> seven</div>",
    );
    same_layout(&doc, &span);
    assert!(doc.node_client_rects(i).len() > 1);
    assert!(!doc.get_node(i).unwrap().layout_style().is_replaced());
    assert_eq!(doc.resolved_style_value(i, "width"), "70px");
}

#[test]
fn no_text_keeps_a_zero_natural_size_replaced_box() {
    for attrs in ["", "alt=''", "src=''", "src=bad alt=''", "src=bad"] {
        let doc = load(&format!(
            "<div><img id=i {attrs}><img id=s {attrs} width=73 height=41></div>"
        ));
        for (name, expected) in [("i", (0.0, 0.0)), ("s", (73.0, 41.0))] {
            let node = doc.get_node(id(&doc, name)).unwrap();
            assert!(!node.is_non_atomic_inline());
            let size = node.final_layout().size;
            assert_eq!((size.width, size.height), expected, "{attrs}");
        }
    }
}

#[test]
fn block_inline_block_and_items_take_css_sizes() {
    for (parent, display) in [
        ("block", "block"),
        ("block", "inline-block"),
        ("flex", "inline"),
        ("grid", "inline"),
    ] {
        let layout = |child: &str| {
            load(&format!(
                "<style>#i{{display:{display};width:60px;height:55px}}</style><div id=p style='display:{parent}'>{child}</div>"
            ))
        };
        same_layout(
            &layout("<img id=i alt='one two three'>"),
            &layout("<span id=i>one two three</span>"),
        );
    }
    same_layout(
        &load("<div id=p><img style='display:block' id=i alt=word></div>"),
        &load("<div id=p><span style='display:block' id=i>word</span></div>"),
    );
}

#[test]
fn generated_text_is_not_dom_text() {
    let mut doc = load("<div id=p>x<img id=i alt=word>y</div>");
    let img = doc.get_node(id(&doc, "i")).unwrap();
    assert!(img.children.is_empty());
    assert_eq!(doc.get_node(id(&doc, "p")).unwrap().text_content(), "xy");
    assert_eq!(text(&doc, "p"), Some("xwordy"));
    // innerText excludes runs attributed to generated pseudos.
    let layout = doc
        .get_node(id(&doc, "p"))
        .unwrap()
        .element_data()
        .unwrap()
        .inline_layout_data
        .as_ref()
        .unwrap();
    let cluster = layout
        .layout
        .lines()
        .flat_map(|line| line.runs())
        .flat_map(|run| run.clusters())
        .find(|c| c.text_range().start == 1)
        .unwrap();
    let owner = cluster.style().brush.id;
    assert!(img.before() == Some(owner) || img.after() == Some(owner));
    let selected = |doc: &mut BaseDocument| {
        let p = id(doc, "p");
        doc.set_text_selection(p, 0, p, 6);
        doc.get_selected_text()
    };
    let mut pseudo =
        load("<style>span::before{content:'word'}</style><div id=p>x<span></span>y</div>");
    assert_eq!(selected(&mut doc), selected(&mut pseudo));
}

#[test]
fn alternative_inherits_text_transform_without_replacing_after_content() {
    let layout = |child: &str| {
        load(&format!(
            "<style>#i{{text-transform:uppercase}}#i::after{{content:'!'}}</style><div id=p>left {child} right</div>"
        ))
    };
    let doc = layout("<img id=i alt='one two'>");
    same_layout(&doc, &layout("<span id=i>one two</span>"));
    assert_eq!(text(&doc, "p"), Some("left ONE TWO! right"));
}

#[test]
fn retry_hides_text_while_pending_and_when_loaded() {
    let (mut doc, images) = parse("<div id=p>left<img id=i src=bad alt=word>right</div>");
    images.finish(&mut doc);
    same_layout(
        &doc,
        &load("<div id=p>left<span id=i>word</span>right</div>"),
    );
    let final_html = "<div id=p>left<img id=i src=ok.svg alt=word>right</div>";
    change(&mut doc, local_name!("src"), Some("ok.svg"));
    same_layout(&doc, &parse(final_html).0);
    images.finish(&mut doc);
    same_layout(&doc, &load(final_html));
    assert_eq!(
        doc.get_node(id(&doc, "i"))
            .unwrap()
            .final_layout()
            .size
            .width,
        36.0
    );
}

#[test]
fn removing_or_emptying_loaded_src_reveals_text() {
    for value in [None, Some("")] {
        let mut doc = load("<div id=p>left<img id=i src=ok.svg alt=word>right</div>");
        change(&mut doc, local_name!("src"), value);
        same_layout(
            &doc,
            &load("<div id=p>left<span id=i>word</span>right</div>"),
        );
        change(&mut doc, local_name!("src"), Some("ok.svg"));
        same_layout(
            &doc,
            &load("<div id=p>left<img id=i src=ok.svg alt=word>right</div>"),
        );
    }
}

#[test]
fn changing_removing_and_emptying_failed_alt_rebuilds_parent() {
    let mut doc = load("<div id=p>left<img id=i src=bad alt=old width=48>right</div>");
    for (value, attrs) in [
        (Some("new"), "alt=new"),
        (None, ""),
        (Some("next"), "alt=next"),
        (Some(""), "alt=''"),
    ] {
        change(&mut doc, local_name!("alt"), value);
        same_layout(
            &doc,
            &load(&format!(
                "<div id=p>left<img id=i src=bad {attrs} width=48>right</div>"
            )),
        );
        if let Some(word) = value.filter(|s| !s.is_empty()) {
            assert_eq!(text(&doc, "p").unwrap(), format!("left{word}right"));
        }
    }
}

#[test]
fn moving_and_cloning_generated_text() {
    let (mut doc, images) =
        parse("<div id=old><img id=i src=bad alt=word></div><div id=p>start</div>");
    images.finish(&mut doc);
    let i = id(&doc, "i");
    let p = id(&doc, "p");
    doc.mutate().append_children(p, &[i]);
    doc.resolve_at_time_origin();
    same_layout(
        &doc,
        &load("<div id=old></div><div id=p>start<span id=i>word</span></div>"),
    );
    assert_eq!(text(&doc, "old"), None);
    let clone = doc.deep_clone_node(i);
    doc.mutate()
        .clear_attribute(clone, QualName::new(None, ns!(), local_name!("id")));
    doc.mutate().append_children(p, &[clone]);
    doc.resolve_at_time_origin();
    assert!(doc.get_node(clone).unwrap().layout_style().is_replaced());
    images.finish(&mut doc);
    same_layout(
        &doc,
        &load("<div id=p>start<span id=i>word</span><span>word</span></div>"),
    );
}

#[test]
fn clone_drops_the_original_block_layout() {
    let mut doc = load("<div style='display:flex'><img id=i alt=word></div><div id=p>start</div>");
    assert_eq!(text(&doc, "i"), Some("word"));
    let clone = doc.deep_clone_node(id(&doc, "i"));
    let p = id(&doc, "p");
    doc.mutate().append_children(p, &[clone]);
    doc.resolve_at_time_origin();
    assert_eq!(text(&doc, "p"), Some("startword"));
    assert!(
        doc.get_node(clone)
            .unwrap()
            .element_data()
            .unwrap()
            .inline_layout_data
            .is_none()
    );
}

#[test]
fn hidden_fallback_reappears_with_current_text() {
    let mut doc = load("<div id=p>before<img id=i src=bad alt=old>after</div>");
    change(&mut doc, local_name!("style"), Some("display:none"));
    change(&mut doc, local_name!("alt"), Some("new"));
    assert_eq!(text(&doc, "p"), Some("beforeafter"));
    change(&mut doc, local_name!("style"), None);
    same_layout(
        &doc,
        &load("<div id=p>before<span id=i>new</span>after</div>"),
    );
}

#[test]
fn moving_into_a_hidden_parent_drops_the_old_box() {
    let mut doc = load(
        "<div style='display:flex'><img id=i src=bad alt=old></div><div id=p style='display:none'>start</div>",
    );
    let i = id(&doc, "i");
    let p = id(&doc, "p");
    doc.mutate().append_children(p, &[i]);
    doc.resolve_at_time_origin();
    assert!(doc.node_client_rects(i).is_empty());
    assert_eq!(text(&doc, "i"), None);
    change(&mut doc, local_name!("alt"), Some("new"));
    doc.mutate()
        .clear_attribute(p, QualName::new(None, ns!(), local_name!("style")));
    doc.resolve_at_time_origin();
    same_layout(&doc, &load("<div id=p>start<span id=i>new</span></div>"));
}

#[test]
fn sticky_link_paints_and_hits_like_text() {
    let render = |child: &str| {
        let mut doc = load(&format!(
            "<style>#i{{color:red;position:sticky;top:0;text-decoration:underline}}</style><div id=s style='height:80px;overflow:hidden'><div id=p style='height:500px'><a href='#'>{child}</a></div></div>"
        ));
        change(
            &mut doc,
            local_name!("style"),
            Some("color:green;background:yellow"),
        );
        let i = id(&doc, "i");
        doc.scroll_to(id(&doc, "s"), 0.0, 100.0, ScrollBehavior::Instant);
        assert_eq!(doc.element_from_point(4.0, 10.0), Some(i));
        assert_eq!(doc.hit(4.0, 10.0).unwrap().node_id, i);
        render_to_buffer::<VelloCpuImageRenderer, _>(
            |scene| paint_scene(scene, &mut doc, 1.0, 320, 180, 0, 0),
            320,
            180,
        )
    };
    let span = render("<span id=i>sticky</span>");
    assert!(span == render("<img id=i alt=sticky>"));
}

#[test]
fn other_alt_attributes_do_not_generate_text() {
    let doc = load("<div id=p><input type=IMAGE alt=wrong><object alt=wrong>right</object></div>");
    let content = text(&doc, "p").unwrap();
    assert!(!content.contains("wrong"));
    assert!(content.contains("right"));
}

#[test]
fn a_page_style_for_before_does_not_replace_the_text() {
    let body = "<style>img::before{content:'broken';font-size:40px} .big{font-size:24px}</style><p id=p><img id=i src=bad alt=Logo></p>";
    let mut doc = load(body);
    assert_eq!(text(&doc, "p"), Some("Logo"));
    change(&mut doc, local_name!("class"), Some("big"));
    let fresh = load(&body.replace("id=i", "id=i class=big"));
    assert_eq!(text(&doc, "p"), Some("Logo"));
    same_layout(&doc, &fresh);
    change(&mut doc, local_name!("class"), None);
    same_layout(&doc, &load(body));
}
