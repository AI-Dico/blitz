//! `::first-letter` styles the first letter unit of a block's text.

use blitz_dom::{BaseDocument, CopyStyleGetters, NodeId};
use blitz_test_harness::Harness;

fn id(doc: &BaseDocument, selector: &str) -> NodeId {
    doc.query_selector(selector).unwrap().unwrap()
}

fn layout(doc: &BaseDocument, id: NodeId) -> &blitz_dom::node::TextLayout {
    doc.get_node(id)
        .unwrap()
        .element_data()
        .unwrap()
        .inline_layout_data
        .as_ref()
        .unwrap()
}

fn snapshot(doc: &BaseDocument, id: NodeId) -> Vec<(String, f32, bool)> {
    let text_layout = layout(doc, id);
    let mut runs = Vec::new();
    for run in text_layout.layout.lines().flat_map(|l| l.runs()) {
        let text = text_layout.text[run.text_range()].to_string();
        let is_first_letter = run
            .clusters()
            .next()
            .is_some_and(|c| c.style().brush.first_letter.is_some());
        runs.push((text, run.font_size(), is_first_letter));
    }
    runs
}

fn runs(html: &str) -> Vec<(String, f32, bool)> {
    let harness = Harness::from_html(html);
    let doc = &*harness.base();
    snapshot(doc, id(doc, "#test"))
}

#[test]
fn first_letter_gets_its_style() {
    let runs = runs(
        "<style>p { font-size: 16px } p::first-letter { font-size: 48px }</style>\
         <p id='test'>Hello world</p>",
    );
    assert_eq!(runs[0], ("H".to_string(), 48.0, true), "{runs:?}");
    assert_eq!(runs[1], ("ello world".to_string(), 16.0, false), "{runs:?}");
}

#[test]
fn punctuation_around_the_first_letter_goes_with_it() {
    let runs = runs(
        "<style>p::first-letter { font-size: 48px }</style>\
         <p id='test'>  \u{201C}Hello,\u{201D} she said</p>",
    );
    assert_eq!(runs[0].0, "\u{201C}H", "{runs:?}");
    assert!(runs[0].2, "{runs:?}");
}

/// CSS Pseudo 4 §2.2: "as well as any intervening typographic space".
#[test]
fn space_between_punctuation_and_letter_goes_with_it() {
    for text in ["« Bonjour", "«  Bonjour", "«\u{a0}Bonjour"] {
        let runs = runs(&format!(
            "<style>p {{ font-size: 16px }} p::first-letter {{ font-size: 48px }}</style>\
             <p id='test'>{text}</p>"
        ));
        let (letter, rest): (Vec<_>, Vec<_>) = runs.iter().partition(|run| run.2);
        let join = |runs: Vec<&(String, f32, bool)>| {
            runs.iter().map(|run| run.0.as_str()).collect::<String>()
        };
        assert!(letter.iter().all(|run| run.1 == 48.0), "{runs:?}");
        assert_eq!(join(letter).replace('\u{a0}', " "), "« B", "{runs:?}");
        assert_eq!(join(rest), "onjour", "{runs:?}");
    }
}

#[test]
fn first_letter_reaches_into_inline_children() {
    let runs = runs(
        "<style>p::first-letter { font-size: 48px }</style>\
         <p id='test'><b>Bold</b> start</p>",
    );
    assert_eq!(runs[0], ("B".to_string(), 48.0, true), "{runs:?}");
}

#[test]
fn an_image_before_the_text_means_no_first_letter() {
    let runs = runs(
        "<style>p::first-letter { font-size: 48px }</style>\
         <p id='test'><img style='width:10px;height:10px'>Text</p>",
    );
    assert!(runs.iter().all(|run| !run.2), "{runs:?}");
}

#[test]
fn span_context_and_letter_transform() {
    let r = runs(
        "<style>p::first-letter { font-size:48px; text-transform:uppercase }</style>\
        <p id=test><span style='white-space:pre;text-transform:capitalize'>  ßeta  next</span></p>",
    );
    assert_eq!(
        r.iter().map(|r| r.0.as_str()).collect::<String>(),
        "  SSeta  Next"
    );
    assert_eq!(r.iter().find(|r| r.2).unwrap().0, "SS");
}

#[test]
fn hit_and_selection_use_text_owner() {
    let mut h = Harness::from_html(
        "<style>*{margin:0}p::first-letter{font-size:48px}</style>\
        <p id=test><span>Word</span></p>",
    );
    let doc = &mut *h.base_mut();
    let root = id(doc, "#test");
    let brush = layout(doc, root)
        .layout
        .lines()
        .next()
        .unwrap()
        .runs()
        .next()
        .unwrap()
        .clusters()
        .next()
        .unwrap()
        .style()
        .brush;
    assert_eq!(brush.id, id(doc, "span"));
    assert_eq!(
        brush.first_letter,
        doc.get_node(root).unwrap().first_letter()
    );
    assert_eq!(doc.hit(6., 25.).unwrap().node_id, id(doc, "span"));
    doc.set_text_selection(root, 0, root, 4);
    assert_eq!(doc.get_selected_text().unwrap(), "Word");
}

#[test]
fn map_matches_unsplit_nodes() {
    use blitz_dom::node::Affinity;
    for (case, word) in [
        ("capitalize", "élan"),
        ("uppercase", "ßeta"),
        ("uppercase", "ﬃle"),
        ("uppercase", "ſtar"),
        ("capitalize", "e\u{301}lan"),
    ] {
        let html = |rule: &str| {
            Harness::from_html(&format!(
                "<style>{rule}span{{text-transform:{case}}}</style>\
            <p id=test>  <span>   {word}  next   </span>  last </p>"
            ))
        };
        let plain = html("");
        let styled = html("p::first-letter{font-size:48px}");
        let a = &*plain.base();
        let b = &*styled.base();
        let l = layout(a, id(a, "#test"));
        let r = layout(b, id(b, "#test"));
        assert_eq!(l.text, r.text);
        let nodes = |doc: &BaseDocument| {
            let p = doc.get_node(id(doc, "#test")).unwrap();
            [
                p.children[0],
                doc.get_node(id(doc, "span")).unwrap().children[0],
                p.children[2],
            ]
        };
        let (left, right) = (nodes(a), nodes(b));
        for (x, y) in left.into_iter().zip(right) {
            for i in 0..=a.get_node(x).unwrap().text_content().len() + 1 {
                assert_eq!(
                    l.offset_map.layout_offset(x.as_u64(), i),
                    r.offset_map.layout_offset(y.as_u64(), i)
                );
            }
        }
        for i in 0..=l.text.len() {
            for affinity in [Affinity::Upstream, Affinity::Downstream] {
                let pos = |map: &blitz_dom::node::TextOffsetMap, nodes: [NodeId; 3]| {
                    map.source_position(i, affinity)
                        .map(|(id, n)| (nodes.iter().position(|k| k.as_u64() == id).unwrap(), n))
                };
                assert_eq!(pos(&l.offset_map, left), pos(&r.offset_map, right));
            }
        }
        assert!(snapshot(b, id(b, "#test")).iter().any(|r| r.2));
    }
}

#[test]
fn without_a_rule_there_is_no_first_letter_node() {
    let harness = Harness::from_html("<p id='test'>Hello</p>");
    let doc = harness.base();
    let id = doc.query_selector("#test").unwrap().unwrap();
    assert_eq!(doc.get_node(id).unwrap().first_letter(), None);
}

#[test]
fn only_block_containers() {
    for display in [
        "block",
        "inline-block",
        "list-item",
        "table-caption",
        "table-cell",
        "inline",
        "flex",
        "grid",
    ] {
        let h = Harness::from_html(&format!(
            "<style>#test{{display:{display}}}#test::first-letter{{font-size:48px}}</style><div id=test>Word</div>"
        ));
        let doc = &*h.base();
        let root = id(doc, "#test");
        if matches!(display, "inline" | "flex" | "grid") {
            assert!(doc.get_node(root).unwrap().first_letter().is_none());
        } else {
            assert_eq!(snapshot(doc, root)[0], ("W".into(), 48., true), "{display}");
        }
    }
}

#[test]
fn first_in_flow_content() {
    for (before, expected) in [
        ("<i style='position:absolute'>A</i>", "W"),
        ("<i style='float:left'>A</i>", "W"),
        ("<i style='display:inline-block'>A</i>", ""),
        ("<br>", ""),
        ("<b style='white-space:pre'>\n</b>", ""),
        ("<i></i>", "G"),
    ] {
        let r = runs(&format!(
            "<style>li{{list-style-position:inside}}li::first-letter{{font-size:48px}} i:empty::before{{content:'Generated'}}</style>\
            <ul><li id=test>{before}Word</li></ul>"
        ));
        assert_eq!(
            r.iter()
                .filter(|r| r.2)
                .map(|r| r.0.as_str())
                .collect::<String>(),
            expected,
            "{before} {r:?}"
        );
    }
}

#[test]
fn nested_first_line() {
    for (inner, size) in [("", 48.), ("p::first-letter{font-size:36px}", 36.)] {
        let r = runs(&format!(
            "<style>div::first-letter{{font-size:48px;text-transform:uppercase}}{inner}</style>\
        <div><p id=test>text</p></div>"
        ));
        assert_eq!(r[0], ("T".into(), size, true));
    }
}

fn load(html: &str) -> BaseDocument {
    let mut doc = blitz_html::HtmlDocument::from_html(
        html,
        blitz_dom::DocumentConfig {
            incremental: Some(true),
            ..Default::default()
        },
    )
    .into_inner();
    doc.resolve_at_time_origin();
    doc
}

#[test]
fn restyle_matches_fresh() {
    let html = |class: &str, display: &str, text: &str| {
        format!(
            "<style>\
        .a::first-letter{{font-size:42px;color:red}} .b::first-letter{{font-size:42px;color:blue}}\
        .c::first-letter{{font-size:32px}}</style>\
        <p id=test class='{class}' style='display:{display}'>{text}</p>"
        )
    };
    let mut doc = load(&html("", "block", "Word"));
    let p = id(&doc, "p");
    let text = doc.get_node(p).unwrap().children[0];
    let state = |doc: &BaseDocument| {
        let p = doc.get_node(id(doc, "p")).unwrap();
        let color = p.first_letter().map(|l| {
            doc.get_node(l)
                .unwrap()
                .primary_styles()
                .unwrap()
                .clone_color()
        });
        let runs = p
            .element_data()
            .unwrap()
            .inline_layout_data
            .as_ref()
            .map(|_| snapshot(doc, p.id));
        (color, runs)
    };
    let mut previous = ("", "block", "Word");
    for (class, display, value) in [
        ("a", "block", "Word"),
        ("b", "block", "Word"),
        ("c", "block", "Word"),
        ("c", "block", "   “Élan"),
        ("c", "block", ""),
        ("c", "block", "Back"),
        ("c", "inline", "Back"),
        ("c", "flex", "Back"),
        ("c", "grid", "Back"),
        ("c", "block", "Back"),
        ("c", "none", "Back"),
        ("c", "inline-block", "Back"),
        ("", "inline-block", "Back"),
    ] {
        let old = doc.get_node(p).unwrap().first_letter();
        if class != previous.0 {
            doc.mutate()
                .set_attribute(p, blitz_dom::qual_name!("class"), class);
        }
        if display != previous.1 {
            doc.mutate().set_style_property(p, "display", display);
        }
        if value != previous.2 {
            doc.mutate().set_node_text(text, value);
        }
        doc.resolve_at_time_origin();
        assert_eq!(
            state(&doc),
            state(&load(&html(class, display, value))),
            "{class} {display} {value}"
        );
        if let Some(old) = old
            && doc.get_node(p).unwrap().first_letter() != Some(old)
        {
            assert!(doc.get_node(old).is_none());
        }
        previous = (class, display, value);
    }
}

#[test]
fn moving_cloning_and_dropping() {
    let page = |body: &str| {
        format!(
            "<style>div::first-letter{{font-size:42px}} p::first-letter{{text-transform:uppercase}}</style>{body}"
        )
    };
    let mut doc = load(&page("<div><p>one</p><p>two</p></div><section></section>"));
    let p = id(&doc, "p");
    let section = id(&doc, "section");
    let clone = doc.deep_clone_node(p);
    assert_eq!(doc.get_node(clone).unwrap().first_letter(), None);
    assert!(
        doc.get_node(clone)
            .unwrap()
            .element_data()
            .unwrap()
            .inline_layout_data
            .is_none()
    );
    doc.mutate().append_children(section, &[p, clone]);
    doc.resolve_at_time_origin();
    let fresh = load(&page(
        "<div><p>two</p></div><section><p>one</p><p>one</p></section>",
    ));
    for selector in ["div p", "section p", "section p + p"] {
        assert_eq!(
            snapshot(&doc, id(&doc, selector)),
            snapshot(&fresh, id(&fresh, selector)),
            "{selector}"
        );
    }
    let letter = doc.get_node(p).unwrap().first_letter().unwrap();
    assert_ne!(Some(letter), doc.get_node(clone).unwrap().first_letter());
    doc.mutate().remove_and_drop_node(p);
    assert!(doc.get_node(letter).is_none());
}

#[test]
fn new_first_child_takes_over() {
    let page = |content: &str| {
        format!("<style>div::first-letter{{font-size:42px}}</style><div>{content}</div>")
    };
    let mut doc = load(&page("<p>one</p><p>two</p>"));
    let first = id(&doc, "p");
    let parent = id(&doc, "div");
    doc.mutate().append_children(parent, &[first]);
    doc.resolve_at_time_origin();
    let fresh = load(&page("<p>two</p><p>one</p>"));
    for selector in ["p", "p + p"] {
        assert_eq!(
            snapshot(&doc, id(&doc, selector)),
            snapshot(&fresh, id(&fresh, selector))
        );
    }
}

#[test]
fn controls_and_placeholders_are_not_styled() {
    let doc = load(
        "<style>*::first-letter{font-size:48px;text-transform:uppercase}</style>\
        <input placeholder='hint'><textarea placeholder='hint'></textarea><input value='value'><textarea>value</textarea>",
    );
    for id in doc.query_selector_all("input,textarea").unwrap() {
        let el = doc.get_node(id).unwrap();
        assert_eq!(el.first_letter(), None);
        let input = el.element_data().unwrap().text_input_data().unwrap();
        if let Some(hint) = &input.placeholder {
            assert_eq!(hint.editor.displayed_text(), "hint");
        } else {
            assert_eq!(input.editor.displayed_text(), "value");
        }
    }
}

#[test]
fn changed_inheritance_and_hidden_subtree() {
    let page = |class: &str| {
        format!(
            "<style>p::first-letter{{font-size:48px}} .reset::first-letter{{text-transform:none}}</style>\
        <section><p class='{class}'><span style='text-transform:uppercase'>word</span></p></section>"
        )
    };
    let mut doc = load(&page(""));
    let p = id(&doc, "p");
    let section = id(&doc, "section");
    let expected = load(&page("reset"));
    doc.mutate()
        .set_attribute(p, blitz_dom::qual_name!("class"), "reset");
    doc.resolve_at_time_origin();
    assert_eq!(snapshot(&doc, p), snapshot(&expected, id(&expected, "p")));
    let letter = doc.get_node(p).unwrap().first_letter().unwrap();
    doc.mutate().set_style_property(section, "display", "none");
    doc.resolve_at_time_origin();
    assert!(doc.get_node(letter).is_none());
    doc.mutate().set_style_property(section, "display", "block");
    doc.resolve_at_time_origin();
    assert_eq!(snapshot(&doc, p), snapshot(&expected, id(&expected, "p")));
}

#[test]
fn span_repaint_reaches_letter() {
    let page = |color: &str| {
        format!(
            "<style>p::first-letter{{font-size:48px}}</style><p><span style='color:{color}'>word</span></p>"
        )
    };
    let color = |doc: &BaseDocument| {
        let letter = doc.get_node(id(doc, "p")).unwrap().first_letter().unwrap();
        doc.get_node(letter)
            .unwrap()
            .primary_styles()
            .unwrap()
            .clone_color()
    };
    let mut doc = load(&page("red"));
    let span = id(&doc, "span");
    doc.mutate().set_style_property(span, "color", "blue");
    doc.resolve_at_time_origin();
    assert_eq!(color(&doc), color(&load(&page("blue"))));
}

#[test]
fn adjacent_text_keeps_inline_block_letter() {
    let page = |suffix: &str| {
        format!(
            "<style>b{{display:inline-block}}b::first-letter{{font-size:32px}}</style>\
        <div><b><span style='color:red'>word</span></b>{suffix}</div>"
        )
    };
    let mut doc = load(&page("one"));
    let text = doc.get_node(id(&doc, "div")).unwrap().children[1];
    doc.mutate().set_node_text(text, "two");
    doc.resolve_at_time_origin();
    let color = |doc: &BaseDocument| {
        let letter = doc.get_node(id(doc, "b")).unwrap().first_letter().unwrap();
        doc.get_node(letter)
            .unwrap()
            .primary_styles()
            .unwrap()
            .clone_color()
    };
    assert_eq!(color(&doc), color(&load(&page("two"))));
}

#[test]
fn sticky_letter_paints_and_hits_like_a_span() {
    let render = |content: &str| {
        let mut h = Harness::from_html(&format!(
            "<style>*{{margin:0}} #s{{height:80px;overflow:hidden}} p{{height:500px}}\
            #owner{{position:sticky;top:0}} .letter::first-letter, i{{color:red;background:yellow;font:32px serif}}\
            .backdrop span{{background:lime}} .backdrop::first-letter{{color:black}}</style>\
            <div id=s>{content}</div>"
        ));
        let doc = &mut *h.base_mut();
        doc.scroll_to(id(doc, "#s"), 0., 100., blitz_dom::ScrollBehavior::Instant);
        if content.contains("class=letter") {
            assert_eq!(doc.hit(5., 14.).unwrap().node_id, id(doc, "#owner"));
        }
        anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
            |scene| blitz_paint::paint_scene(scene, doc, 1., 320, 180, 0, 0),
            320,
            180,
        )
    };
    let actual = render("<p class=letter><span id=owner>Word</span></p>");
    let expected = render("<p><span id=owner><i>W</i>ord</span></p>");
    assert!(actual == expected);
    let actual = render("<p class=backdrop><span id=owner>Word</span></p>");
    let expected = render("<p><span id=owner style='background:lime'>Word</span></p>");
    assert!(
        actual == expected,
        "a transparent letter covers the span background"
    );
}

fn pixels(html: &str) -> Vec<u8> {
    let mut h = Harness::from_html(html);
    let doc = &mut *h.base_mut();
    if let Some(scroller) = doc.query_selector("#s").unwrap() {
        doc.scroll_to(scroller, 0., 100., blitz_dom::ScrollBehavior::Instant);
    }
    anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |scene| blitz_paint::paint_scene(scene, doc, 1., 320, 180, 0, 0),
        320,
        180,
    )
}

/// The text of a block with block children is in an anonymous box. The letter belongs to that
/// box like the rest, not to the block, whose background and sticky offset would apply twice.
#[test]
fn letter_in_an_anonymous_box_belongs_to_it() {
    for (style, content) in [
        ("background:rgba(0,0,255,.3)", "TEXT<p>x</p>"),
        ("position:sticky;top:0", "TEXT<p>x</p>"),
        (
            "",
            "<span style='display:contents;background:lime'>TEXT</span>",
        ),
    ] {
        let page = |rule: &str, text: &str| {
            format!(
                "<style>*{{margin:0;font:16px serif}} #s{{height:120px;overflow:hidden}} \
                 #s>section{{height:600px}} {rule}{{font-size:40px}}</style>\
                 <div id=s><section><div class=c style='{style}'>{}</div></section></div>",
                content.replace("TEXT", text)
            )
        };
        let letter = page(".c::first-letter", "Text");
        let span = page("i", "<i>T</i>ext");
        assert!(pixels(&letter) == pixels(&span), "{style} {content}");
        // The letter is hit like the text after it.
        let mut h = Harness::from_html(&letter);
        let doc = &mut *h.base_mut();
        doc.scroll_to(id(doc, "#s"), 0., 100., blitz_dom::ScrollBehavior::Instant);
        let hit = |x: f32| doc.hit(x, 28.).map(|hit| (hit.node_id, hit.is_text));
        assert!(hit(8.).is_some(), "{style} {content}");
        assert_eq!(hit(8.), hit(32.), "{style} {content}");
    }
}

/// Only a change on the way to the letter rebuilds the block of the rule.
#[test]
fn unrelated_restyle_keeps_the_boxes() {
    let mut doc = load(
        "<style>article::first-letter{font-size:40px}</style>\
         <article><div id=first><span id=span>Word</span></div>text<p id=other>x</p></article>",
    );
    let article = id(&doc, "article");
    let boxes = |doc: &BaseDocument| doc.get_node(article).unwrap().anonymous_blocks.clone();
    let color = |doc: &BaseDocument| {
        let letter = doc.get_node(article).unwrap().first_letter().unwrap();
        let styles = doc.get_node(letter).unwrap().primary_styles().unwrap();
        styles.clone_color()
    };
    let before = boxes(&doc);
    assert!(!before.is_empty());
    let mut set = |selector: &str, value: &str| {
        let node = id(&doc, selector);
        doc.mutate().set_style_property(node, "color", value);
        doc.resolve_at_time_origin();
        (boxes(&doc) == before, color(&doc))
    };
    let start = set("#other", "red");
    assert!(start.0, "the boxes were rebuilt");
    let mut last = start.1;
    for (selector, value) in [("#span", "blue"), ("#span", "inherit"), ("#first", "lime")] {
        let (_, now) = set(selector, value);
        assert_ne!(now, last, "{selector} {value}");
        last = now;
    }
}

#[test]
fn what_ends_the_search() {
    for (content, letter) in [
        // Content that is no letter, and a preserved break, come before it.
        ("&#8203;Hello <b>world</b>", ""),
        ("<span style='white-space:pre'>“\nA</span>", ""),
        ("“\n  A", "“ A"),
        (" <b> </b><i>word</i>", "w"),
    ] {
        let runs = runs(&format!(
            "<style>p::first-letter{{font-size:48px}}</style><p id=test>{content}</p>"
        ));
        let styled: String = runs.iter().filter(|r| r.2).map(|r| r.0.as_str()).collect();
        assert_eq!(styled, letter, "{content:?}: {runs:?}");
    }
    // A generated flex box is not a block container, a generated block is.
    for (display, styled) in [("flex", false), ("block", true)] {
        let doc = load(&format!(
            "<style>div::first-letter{{font-size:48px}} div::before{{content:'Gen';display:{display}}}</style>\
             <div id=test><p>text</p></div>"
        ));
        let before = doc.get_node(id(&doc, "#test")).unwrap().before().unwrap();
        let root = doc.get_node(before).unwrap();
        let root = if root.flags.is_inline_root() {
            before
        } else {
            root.layout_children.borrow().as_ref().unwrap()[0]
        };
        assert_eq!(
            snapshot(&doc, root).iter().any(|r| r.2),
            styled,
            "{display}"
        );
    }
}
