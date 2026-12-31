//! What a pointer selects and hits in lines with the margins, borders and padding of non-atomic
//! inline boxes.

use anyrender::render_to_buffer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::{QualName, local_name, ns};
use blitz_paint::paint_scene;
use blitz_test_harness::Harness;

fn load(content: &str) -> Harness {
    Harness::from_html(&format!(
        "<!DOCTYPE html><style>body {{ margin: 0; font: 20px/20px monospace }}</style>{content}"
    ))
}

fn set_style(harness: &mut Harness, selector: &str, style: &str) {
    let id = harness.node(selector);
    let name = QualName::new(None, ns!(), local_name!("style"));
    harness.base_mut().mutate().set_attribute(id, name, style);
    harness.pump();
}

/// Drag from the character `from` of the text in `selector` to `to`
fn select(harness: &mut Harness, selector: &str, from: usize, to: usize) {
    let id = harness.node(selector);
    let (rect, len) = {
        let doc = harness.base();
        let len = doc.get_node(id).unwrap().text_content().chars().count();
        (doc.get_client_bounding_rect(id).unwrap(), len)
    };
    let advance = rect.width / len as f64;
    let point = |index: usize| {
        let x = rect.x + advance * index as f64;
        (x as f32, (rect.y + rect.height / 2.0) as f32)
    };
    harness.drag(point(from), point(to), 3);
}

fn selected(harness: &Harness) -> Option<String> {
    harness.base().get_selected_text()
}

#[test]
fn a_selection_stays_on_its_text() {
    let text = "<p id=p style='margin:0'><b id=x>12</b><span id=s>abcdefghijklmnop</span><b id=y>34</b></p>";
    // In an anonymous block, which is made again
    let mixed = format!(
        "<div id=d>{}<div>block</div></div>",
        &text[24..text.len() - 4]
    );
    for html in [text, &mixed] {
        for (from, to, wanted) in [
            (12, 15, "mno"),
            (15, 12, "mno"),
            (0, 3, "abc"),
            (3, 0, "abc"),
            (13, 16, "nop"),
            (0, 16, "abcdefghijklmnop"),
        ] {
            let mut harness = load(html);
            select(&mut harness, "#s", from, to);
            assert_eq!(selected(&harness).as_deref(), Some(wanted));
            for style in [
                "padding-left:5px",
                "padding:0 5px;border:1px solid",
                "margin-right:5px",
                "text-transform:uppercase",
                "display:inline-block",
            ] {
                for id in ["#s", "#x", "#y"] {
                    set_style(&mut harness, id, style);
                    let is_upper = style.starts_with("text") && id == "#s";
                    let wanted = if is_upper {
                        wanted.to_uppercase()
                    } else {
                        wanted.to_string()
                    };
                    assert_eq!(selected(&harness), Some(wanted), "{from} {to} {id} {style}");
                    set_style(&mut harness, id, "");
                }
            }
        }
    }
}

#[test]
fn a_selection_over_several_blocks_stays_on_its_text() {
    for (from, to) in [("#a", "#c"), ("#c", "#a")] {
        let mut harness = load(
            "<div><span id=a>abc</span></div><div><i id=x></i>def</div><div><span id=c>ghi</span></div>",
        );
        let point = |harness: &Harness, id: &str| {
            let rect = harness
                .base()
                .get_client_bounding_rect(harness.node(id))
                .unwrap();
            ((rect.x + rect.width / 3.0) as f32, (rect.y + 10.0) as f32)
        };
        let (from, to) = (point(&harness, from), point(&harness, to));
        harness.drag(from, to, 4);
        assert_eq!(selected(&harness).as_deref(), Some("bc def g"));
        for id in ["#a", "#x", "#c"] {
            set_style(&mut harness, id, "padding:0 5px");
            assert_eq!(selected(&harness).as_deref(), Some("bc def g"), "{id}");
        }
        // The anchor stays where it is when the selection goes on
        let end = harness
            .base()
            .get_client_bounding_rect(harness.node("#c"))
            .unwrap();
        assert!(
            harness.base_mut().extend_text_selection_to_point(
                (end.x + end.width - 6.0) as f32,
                end.y as f32 + 10.0
            )
        );
        let selected = selected(&harness).unwrap();
        assert!(selected == "bc def ghi" || selected == "hi", "{selected}");
    }
}

#[test]
fn a_selection_goes_on_after_a_change() {
    // Without the padding, the end has the offset that the start had with it (an edge takes 12 bytes)
    let mut harness =
        load("<p style='margin:0'><span id=s style='padding-left:1px'>abcdefghijklmnop</span></p>");
    select(&mut harness, "#s", 3, 4);
    set_style(&mut harness, "#s", "");
    let rect = harness.layout_rect("p");
    let span = harness
        .base()
        .get_client_bounding_rect(harness.node("#s"))
        .unwrap();
    let x = span.width as f32 / 16.0 * 15.0;
    let y = rect.y + rect.height / 2.0;
    assert!(harness.base_mut().extend_text_selection_to_point(x, y));
    assert_eq!(selected(&harness).as_deref(), Some("defghijklmno"));
    assert!(harness.base().has_text_selection());
}

#[test]
fn a_selection_does_not_move_to_other_text() {
    let mut harness =
        load("<p style='margin:0'><b id=x>12</b><span id=s>abcdef</span><b>345678</b></p>");
    select(&mut harness, "#s", 3, 6);
    let text = harness
        .base()
        .get_node(harness.node("#s"))
        .unwrap()
        .children[0];
    harness.base_mut().mutate().set_node_text(text, "ab");
    set_style(&mut harness, "#x", "padding:5px");
    assert_eq!(selected(&harness), None);
}

#[test]
fn a_selection_in_text_without_edges_is_as_before() {
    let mut harness = load("<p id=p style='margin:0'>one  two</p>");
    harness.drag((1.0, 10.0), (200.0, 10.0), 2);
    assert_eq!(selected(&harness).as_deref(), Some("one two"));
    set_style(&mut harness, "#p", "margin:0;white-space:pre");
    assert_eq!(selected(&harness).as_deref(), Some("one  two"));
    let text = harness
        .base()
        .get_node(harness.node("#p"))
        .unwrap()
        .children[0];
    harness.base_mut().mutate().set_node_text(text, "on");
    harness.pump();
    assert_eq!(selected(&harness).as_deref(), Some("on"));
    let node = harness.node("#p");
    harness.base_mut().mutate().remove_node(node);
    harness.pump();
    assert_eq!(selected(&harness), None);
}

/// The hits are those of Chrome
#[test]
fn hidden_and_transparent_inline_boxes() {
    for (html, hits) in [
        ("<a id=a style='visibility:hidden;padding-left:40px'>x</a>", [(10., "#r"), (45., "#r")]),
        ("<a id=a style='visibility:collapse;padding-left:40px'>x</a>", [(10., "#r"), (45., "#r")]),
        ("<a id=a style='opacity:0;padding-left:40px'>x</a>", [(10., "#a"), (45., "#a")]),
        ("<a id=a style='pointer-events:none;padding-left:40px'>x</a>", [(10., "#r"), (45., "#r")]),
        (
            "<a style='pointer-events:none;padding-left:40px'><b id=b style='pointer-events:auto;padding-left:20px'>x</b></a>",
            [(10., "#r"), (50., "#b")],
        ),
        (
            "<a style='visibility:hidden;padding-left:40px'><b id=b style='visibility:visible;padding-left:20px'>x</b></a>",
            [(10., "#r"), (50., "#b")],
        ),
        (
            "<a style='visibility:hidden;padding-left:40px'><b id=b style='visibility:visible;padding-left:20px'>x</b></a>",
            [(20., "#r"), (65., "#b")],
        ),
        (
            "<a style='visibility:hidden'><i style='display:inline-block;width:20px;height:20px'></i><i id=b
                style='display:inline-block;visibility:visible;width:20px;height:20px'></i></a>",
            [(10., "#r"), (30., "#b")],
        ),
    ] {
        let harness = load(&format!("<div id=r>{html}</div>"));
        for (x, id) in hits {
            let doc = harness.base();
            let mut hit = doc.get_node(harness.hit_node(x, 10.)).unwrap();
            while hit.is_anonymous() || hit.element_data().is_none() {
                hit = doc.get_node(hit.parent.unwrap()).unwrap();
            }
            assert_eq!(hit.id, harness.node(id), "{x} in {html}");
        }
    }
}

/// The dark pixels in each of the first six characters, where a line under them is and above that
fn ink(html: &str) -> [[usize; 6]; 2] {
    let mut harness = load(html);
    let image = render_to_buffer::<VelloCpuImageRenderer, _>(
        |scene| paint_scene(scene, &mut harness.base_mut(), 1.0, 200, 40, 0, 0),
        200,
        40,
    );
    let advance = harness.layout_rect("#m").width / 6.0;
    let count = |k: usize, ys: std::ops::Range<usize>| {
        let xs = (advance * k as f32).round() as usize + 1..(advance * (k + 1) as f32) as usize - 1;
        ys.flat_map(|y| xs.clone().map(move |x| (y * 200 + x) * 4))
            .filter(|&i| image[i + 3] > 160 && image[i] < 90)
            .count()
    };
    [0..16, 17..20].map(|ys| std::array::from_fn(|k| count(k, ys.clone())))
}

#[test]
fn hidden_text_is_neither_painted_nor_decorated() {
    let style = "<style>u, a { text-decoration: underline 2px; text-underline-offset: 3px; text-shadow: 0 0 black }
        #m { position: absolute; visibility: hidden } .h { visibility: hidden } .v { visibility: visible }</style>
        <span id=m>ABCDEF</span>";
    for (html, wanted) in [
        ("<u>ABCDEF</u>", [true; 6]),
        (
            "<u>AB<span class=h>CD</span>EF</u>",
            [true, true, false, false, true, true],
        ),
        (
            "<span class=h><u>AB<b class=v>CD</b>EF</u></span>",
            [false, false, true, true, false, false],
        ),
        (
            "<a class=h>AB<b class=v>CD</b>EF</a>",
            [false, false, true, true, false, false],
        ),
        ("<a class=h>ABCDEF</a>", [false; 6]),
    ] {
        let ink = ink(&format!("{style}<div>{html}</div>"));
        assert_eq!(
            ink.map(|line| line.map(|count| count > 0)),
            [wanted; 2],
            "{html} {ink:?}"
        );
    }
}

#[test]
fn hidden_inline_boxes_are_not_painted() {
    let red_and_dark = |html: &str| {
        let mut harness = load(html);
        let image = render_to_buffer::<VelloCpuImageRenderer, _>(
            |scene| paint_scene(scene, &mut harness.base_mut(), 1.0, 200, 40, 0, 0),
            200,
            40,
        );
        let count = |wanted: fn(&[u8]) -> bool| image.chunks(4).filter(|p| wanted(p)).count();
        [
            count(|p| p[..3] == [255, 0, 0]),
            count(|p| p[3] > 160 && p[0] < 90 && p[1] < 90),
        ]
    };
    let html = |style: &str, inner: &str| {
        format!(
            "<div><a style='border:3px solid red;padding:0 9px;background:red;box-shadow:0 0 0 2px red;{style}'>AB{inner}</a></div>"
        )
    };
    assert!(red_and_dark(&html("", ""))[0] > 0);
    for style in ["visibility:hidden", "visibility:collapse"] {
        assert_eq!(red_and_dark(&html(style, "")), [0, 0], "{style}");
        let [red, dark] = red_and_dark(&html(
            style,
            "<b style='visibility:visible;border-left:9px solid red'>C</b>",
        ));
        assert!(red > 0 && dark > 0, "{style} {red} {dark}");
    }
}
