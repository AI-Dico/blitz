use anyrender::{Scene, recording::RenderCommand};
use blitz_dom::{BaseDocument, DocumentConfig, FontContext, Node, build_single_font_ctx};
use blitz_html::HtmlDocument;
use blitz_traits::shell::{ColorScheme, Viewport};

fn load(html: &str) -> BaseDocument {
    thread_local! {
        static FONT: FontContext = build_single_font_ctx(include_bytes!(
            "../../../examples/todomvc/assets/DejaVuSans.woff2"
        ));
    }
    let config = DocumentConfig {
        viewport: Some(Viewport::new(400, 200, 1.0, ColorScheme::Light)),
        font_ctx: Some(FONT.with(Clone::clone)),
        incremental: Some(true),
        ..Default::default()
    };
    let mut doc = HtmlDocument::from_html(html, config).into_inner();
    doc.resolve_at_time_origin();
    doc
}

fn owner(doc: &BaseDocument) -> &Node {
    doc.get_node(doc.query_selector("#d").unwrap().unwrap())
        .unwrap()
}

fn scene(doc: &mut BaseDocument) -> Scene {
    let mut scene = Scene::new();
    blitz_paint::paint_scene(&mut scene, doc, 1.0, 400, 200, 0, 0);
    scene
}

fn glyphs(doc: &mut BaseDocument) -> Vec<u32> {
    let mut ids = Vec::new();
    for cmd in scene(doc).commands {
        if let RenderCommand::GlyphRun(run) = cmd {
            ids.extend(run.glyphs.iter().map(|g| g.id));
        }
    }
    ids
}

fn marker_bytes(node: &Node) -> Option<usize> {
    node.element_data()
        .unwrap()
        .inline_layout_data
        .as_ref()
        .unwrap()
        .text_overflow
        .as_ref()?
        .marker
        .get(0)
        .map(|line| line.text_range().len())
}

#[test]
fn anonymous_owner_restyle() {
    let mut mismatches = Vec::new();
    for (display, property, off, on) in [
        ("block", "text-overflow", "clip", "ellipsis"),
        ("inline-block", "overflow-x", "visible", "hidden"),
        ("flow-root", "overflow-x", "visible", "clip"),
    ] {
        let markup = |value: &str| {
            format!(
                "<div id=d style='display:{display};width:80px;white-space:nowrap;overflow-x:hidden;text-overflow:ellipsis;{property}:{value}'>some long text here<div>x</div></div>"
            )
        };
        for (from, to) in [(off, on), (on, off)] {
            let mut doc = load(&markup(from));
            let id = owner(&doc).id;
            let mut fresh = load(&markup(to));
            let expected = glyphs(&mut fresh);
            assert_ne!(glyphs(&mut doc), expected);
            doc.mutate().set_style_property(id, property, to);
            doc.resolve_at_time_origin();
            if glyphs(&mut doc) != expected {
                mismatches.push((display, property, from, to));
            }
        }
    }
    assert!(mismatches.is_empty(), "{mismatches:?}");
}

#[test]
fn pseudo_owns_its_marker() {
    let doc = load(
        "<style>#d::before{content:'a long generated label';display:block;width:60px;overflow:hidden;white-space:nowrap;text-overflow:ellipsis}</style><div id=d></div>",
    );
    let icon = load(
        "<style>#d{overflow:hidden;white-space:nowrap;text-overflow:ellipsis;width:300px}#d::after{content:'»»»';display:inline-block;width:.5em}</style><div id=d>text</div>",
    );
    assert_eq!(
        (
            marker_bytes(doc.get_node(owner(&doc).before().unwrap()).unwrap()).is_some(),
            marker_bytes(icon.get_node(owner(&icon).after().unwrap()).unwrap()).is_some()
        ),
        (true, false)
    );
}

#[test]
fn mixed_table_cell() {
    let doc = load(
        "<table style='table-layout:fixed;width:100px'><tr><td id=d style='overflow:hidden;white-space:nowrap;text-overflow:ellipsis'>a long piece of cell text<div>x</div></td></tr></table>",
    );
    let first = owner(&doc).layout_children.borrow().as_ref().unwrap()[0];
    assert!(marker_bytes(doc.get_node(first).unwrap()).is_some());
}

#[test]
fn long_marker_layout() {
    let doc = load(&format!(
        "<style>div{{width:1px;overflow:hidden;white-space:nowrap;text-overflow:'{}'}}</style><div id=d>ab</div><div>ab</div>",
        "x".repeat(100_000)
    ));
    let len = marker_bytes(owner(&doc)).unwrap();
    assert!(len <= 4096, "retained {len} marker bytes");
}

#[test]
fn clipped_marker_glyphs() {
    let x = glyphs(&mut load("x"))[0];
    for (width, expected) in [(1, 0), (15, 1)] {
        let mut doc = load(&format!(
            "<pre style=\"width:{width}px;overflow:hidden;text-overflow:'{}'\">ab</pre>",
            "x".repeat(256)
        ));
        assert_eq!(
            glyphs(&mut doc).iter().filter(|&&g| g == x).count(),
            expected
        );
    }
    // A completely clipped marker must not even allocate its shadow layer.
    let mut doc = load(
        "<pre style=\"width:1px;overflow:hidden;text-overflow:'xxxx';text-shadow:0 0 2px red\">ab</pre>",
    );
    let layers = scene(&mut doc)
        .commands
        .into_iter()
        .filter(|cmd| matches!(cmd, RenderCommand::PushLayer(_)))
        .count();
    assert_eq!(layers, 1);
}

#[test]
fn clipped_marker_lines() {
    let x = glyphs(&mut load("x"))[0];
    let mut doc = load(&format!(
        "<pre style=\"margin:0;width:30px;height:24px;line-height:24px;overflow:hidden;text-overflow:'x'\">{}</pre>",
        "abcdef\n".repeat(100)
    ));
    assert_eq!(glyphs(&mut doc).iter().filter(|&&g| g == x).count(), 1);
}

#[test]
fn marker_inside_scrollport() {
    let x = glyphs(&mut load("x"))[0];
    let mut doc = load(&format!(
        "<div style='width:12px;overflow:hidden'><pre style=\"margin-left:-100px;width:150px;overflow:hidden;text-overflow:'{}'\">{}</pre></div>",
        "x".repeat(256),
        "a".repeat(40)
    ));
    let visible = glyphs(&mut doc).iter().filter(|&&g| g == x).count();
    assert!((1..=3).contains(&visible), "{visible} marker glyphs");
}

#[test]
fn wide_unicode_marker() {
    let doc = load(&format!(
        "<div id=d style=\"width:1px;overflow:hidden;white-space:nowrap;text-overflow:'{}'\">ab</div>",
        "…".repeat(10000)
    ));
    let len = marker_bytes(owner(&doc)).unwrap();
    assert!(len < 1024, "retained {len} marker bytes");
}

#[test]
fn zero_width_marker_cap() {
    let doc = load(&format!(
        "<div id=d style=\"width:1px;overflow:hidden;white-space:nowrap;text-overflow:'{}'\">ab</div>",
        "\u{200b}".repeat(10000)
    ));
    assert!(marker_bytes(owner(&doc)).unwrap() <= 4096 * '\u{200b}'.len_utf8());
}

const ELLIPSIS: &str = "width:100px;overflow:hidden;white-space:nowrap;text-overflow:ellipsis";

#[test]
fn editing_and_scrolling_reveal_text() {
    let html = format!(
        "<div id=d contenteditable style='{ELLIPSIS};overflow:auto'>some long text here</div>"
    );
    let expected = glyphs(&mut load(&html.replace("ellipsis", "clip")));
    for edit in [true, false] {
        let mut doc = load(&html);
        let id = owner(&doc).id;
        assert_ne!(glyphs(&mut doc), expected);
        if edit {
            assert!(doc.set_focus_to(id));
        } else {
            assert!(doc.scroll_node_by_has_changed(id, -1000., 0.));
        }
        assert_eq!(glyphs(&mut doc), expected, "editing: {edit}");
    }
}

#[test]
fn color_only_reuses_marker() {
    let markup = |color: &str| {
        format!("<div id=d style='{ELLIPSIS};color:{color}'>some long text here<div>x</div></div>")
    };
    let mut doc = load(&markup("black"));
    let marker = |d: &BaseDocument| {
        let first = owner(d).layout_children.borrow().as_ref().unwrap()[0];
        let layout = d
            .get_node(first)
            .unwrap()
            .element_data()
            .unwrap()
            .inline_layout_data
            .as_ref()
            .unwrap();
        // PerformLayout replaces this allocation even when the line breaks are identical.
        std::ptr::from_ref(layout.text_overflow.as_deref().unwrap())
    };
    let before = marker(&doc);
    let id = owner(&doc).id;
    doc.mutate().set_style_property(id, "color", "red");
    doc.resolve_at_time_origin();
    assert_eq!(before, marker(&doc));
    assert_eq!(glyphs(&mut doc), glyphs(&mut load(&markup("red"))));
}

#[test]
fn hoisted_badge() {
    let mut leaks = Vec::new();
    for (style, content, sibling) in [
        ("z-index:1", "badge", ""),
        ("z-index:-1", "badge", ""),
        ("", "badge", "<div></div>"),
        (
            "",
            "<b style='position:relative;z-index:1;display:inline-block'>badge</b>",
            "",
        ),
    ] {
        let markup = |body: &str| {
            format!(
                "<div style='{ELLIPSIS}'>Some text <span style='display:inline-block;position:relative;{style};width:80px;background:red'>{body}</span>{sibling}</div>"
            )
        };
        let expected = glyphs(&mut load(&markup("")));
        assert!(!expected.is_empty());
        if glyphs(&mut load(&markup(content))) != expected {
            leaks.push((style, content, sibling));
        }
    }
    assert!(leaks.is_empty(), "{leaks:?}");
}

#[test]
fn hidden_box_paint_scaling() {
    // Measure just repaint, not parsing or layout. Take the fastest sample to avoid scheduler noise.
    let paint = |count| {
        let mut doc = load(&format!(
            "<style>i{{display:inline-block;width:9px;height:9px}}</style><div style='{ELLIPSIS}'>{}</div>",
            "<i></i>".repeat(count)
        ));
        (0..20)
            .map(|_| {
                let start = std::time::Instant::now();
                assert_eq!(glyphs(&mut doc).len(), 1);
                start.elapsed()
            })
            .min()
            .unwrap()
    };
    let small = paint(2048);
    let large = paint(16384);
    assert!(large < small * 32, "8x boxes: {small:?} -> {large:?}");
}

#[test]
fn hidden_text_mask() {
    let mask = |content: &str| {
        glyphs(&mut load(&format!(
            "<div style='{ELLIPSIS};color:transparent;background:linear-gradient(red,blue);background-clip:text'>Some text <span style='display:inline-block;width:120px'>{content}</span></div>"
        )))
    };
    let expected = mask("");
    assert!(!expected.is_empty());
    assert_eq!(mask("second label"), expected);
}

#[test]
fn opposite_direction_cluster() {
    let pair = glyphs(&mut load("שָ"));
    assert_eq!(pair.len(), 2);
    let mut doc = load(&format!(
        "<div dir=ltr style='{ELLIPSIS};width:80px'>{}</div>",
        "שָ".repeat(20)
    ));
    let painted = glyphs(&mut doc);
    let count = |id| painted.iter().filter(|&&g| g == id).count();
    assert!(count(pair[0]) > 0);
    assert_eq!(count(pair[0]), count(pair[1]), "{painted:?}");
}

#[test]
fn an_edge_is_not_the_first_atom() {
    // The first atomic inline is clipped, and not replaced by the marker. An edge is no atom.
    let count = |content: &str, text_overflow: &str| {
        let mut doc = load(&format!(
            "<style>i {{ display: inline-block; width: 200px; height: 10px }}</style><div id=d style='width: 80px;
            white-space: nowrap; overflow: hidden; text-overflow: {text_overflow}'>{content}</div>"
        ));
        glyphs(&mut doc).len()
    };
    let paints_marker = |content| count(content, "ellipsis") > count(content, "clip");
    assert!(!paints_marker("<i></i>"));
    assert!(!paints_marker(
        "<span style='margin-left: 5px'></span><i></i>"
    ));
    assert!(!paints_marker(
        "<span style='padding-left: 5px'><i></i></span>"
    ));
    assert!(paints_marker("<i style='width: 5px'></i><i></i>"));
}

#[test]
fn lines_of_a_split_inline_box_are_those_of_the_block_container() {
    let count = |main: &str, span: &str| {
        let mut doc = load(&format!(
            "<div id=d style='width: 80px; white-space: nowrap; {main}'><span style='{span}'>some long text here<div
            ></div></span></div>"
        ));
        glyphs(&mut doc).len()
    };
    let clips = "overflow: hidden; text-overflow: ellipsis";
    let all = count("overflow: hidden", "");
    assert!(count(clips, "") < all);
    assert_eq!(count("overflow: hidden", clips), all);
}
