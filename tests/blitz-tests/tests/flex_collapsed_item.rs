//! `visibility: collapse` on a flex item (css-flexbox-1 §4.4): the item takes no space in the main
//! axis, and leaves a strut that keeps the cross size of its line.

use blitz_dom::{QualName, ns};
use blitz_test_harness::Harness;
use std::fmt::Write as _;
use std::time::{Duration, Instant};

const STYLE: &str = "<!DOCTYPE html><style>
    body { margin: 0; line-height: 10px; font-size: 10px }
    .f { display: flex }
    .c { visibility: collapse }
    .v { visibility: visible }
    .i { display: inline-block; width: 40px; height: 10px; vertical-align: top }
</style>";

fn page(body: &str) -> Harness {
    Harness::from_html(&format!("{STYLE}{body}"))
}

#[track_caller]
fn assert_rect(harness: &Harness, selector: &str, expected: [f32; 4]) {
    let rect = harness.layout_rect(selector);
    let rect = [rect.x, rect.y, rect.width, rect.height];
    assert_eq!(rect, expected, "{selector}");
}

/// The box of every element with an id, in document order
fn boxes(harness: &Harness) -> String {
    let doc = harness.base();
    let mut out = String::new();
    for id in harness.query_all("[id]") {
        let node = doc.get_node(id).unwrap();
        let name = node.element_data().unwrap().id.as_ref().unwrap();
        let rect = doc.get_client_bounding_rect(id);
        writeln!(out, "{} {rect:?}", &**name).unwrap();
    }
    out
}

fn set(harness: &mut Harness, selector: &str, attr: &str, value: &str) {
    let node = harness.node(selector);
    let name = QualName::new(None, ns!(), attr.into());
    harness.base_mut().mutate().set_attribute(node, name, value);
    harness.pump();
}

#[test]
fn strut_keeps_the_cross_size_of_the_line() {
    let harness = page(
        r#"<div id="alone" class="f" style="float:left">
            <div id="only" class="c" style="width:20px;height:40px"></div>
        </div>
        <div id="row" class="f" style="clear:both;width:200px;gap:10px">
            <div id="a" style="width:20px;height:10px"></div>
            <div class="c" style="width:100px;height:40px"></div>
            <div id="b" style="flex:1"></div>
            <div class="c" style="width:100px;height:20px"></div>
        </div>
        <div id="column" class="f" style="float:left;flex-direction:column">
            <div class="c" style="width:70px;height:20px"></div>
            <div id="d" style="width:20px;height:10px"></div>
        </div>
        <div id="rtl" class="f" style="clear:both;width:200px;direction:rtl;flex-direction:row-reverse">
            <div class="c" style="width:70px;height:30px"></div>
            <div id="e" style="width:20px;height:10px"></div>
        </div>"#,
    );
    assert_rect(&harness, "#alone", [0., 0., 0., 40.]);
    assert_rect(&harness, "#only", [0., 0., 0., 0.]);
    assert_rect(&harness, "#row", [0., 40., 200., 40.]);
    assert_rect(&harness, "#a", [0., 40., 20., 10.]);
    // The gaps beside the collapsed items are gone as well
    assert_rect(&harness, "#b", [30., 40., 170., 40.]);
    assert_rect(&harness, "#column", [0., 80., 70., 10.]);
    assert_rect(&harness, "#d", [0., 80., 20., 10.]);
    assert_rect(&harness, "#rtl", [0., 90., 200., 30.]);
    assert_rect(&harness, "#e", [0., 90., 20., 10.]);
}

#[test]
fn strut_size_comes_from_the_stretched_line_that_the_item_would_be_in() {
    let harness = page(
        r#"<div id="stretch" class="f" style="flex-wrap:wrap;width:25px;height:60px">
            <div id="a" style="width:25px;height:10px"></div>
            <div class="c" style="width:10px"></div>
            <div id="b" style="width:10px;height:30px"></div>
        </div>
        <div id="wrap" class="f" style="flex-wrap:wrap;width:30px;margin-top:40px">
            <div id="d" style="width:30px;height:20px"></div>
            <div class="c" style="width:15px;height:25px"></div>
            <div id="e" style="width:15px;height:40px"></div>
        </div>
        <div id="gaps" class="f" style="flex-wrap:wrap;width:50px;gap:10px;line-height:0">
            <div style="width:20px;height:5px"></div>
            <div class="c" style="width:20px"></div>
            <div id="m" style="width:20px;height:5px"></div>
        </div>
        <div id="reverse" class="f" style="flex-wrap:wrap-reverse;width:30px">
            <div class="c" style="width:30px;height:25px"></div>
            <div id="g" style="width:30px;height:20px"></div>
            <div id="h" style="width:15px;height:10px"></div>
        </div>
        <div id="baseline" class="f" style="align-items:baseline;width:50px">
            <div class="c" style="padding-top:15px">x</div>
            <div id="k" style="padding-bottom:20px">x</div>
        </div>"#,
    );
    // Both lines were stretched by 10px, so the strut is 40px. It ends up in the first line.
    assert_rect(&harness, "#a", [0., 0., 25., 10.]);
    assert_rect(&harness, "#b", [0., 40., 10., 30.]);
    // The strut of 40px comes from the line with the taller item
    assert_rect(&harness, "#wrap", [0., 100., 30., 80.]);
    assert_rect(&harness, "#e", [0., 140., 15., 40.]);
    // The items stay on one line, as there is no gap for the collapsed one
    assert_rect(&harness, "#m", [30., 180., 20., 5.]);
    assert_rect(&harness, "#reverse", [0., 185., 30., 35.]);
    assert_rect(&harness, "#g", [0., 200., 30., 20.]);
    assert_rect(&harness, "#h", [0., 185., 15., 10.]);
    // The collapsed item is part of the baseline alignment that the line gets its size from
    assert_rect(&harness, "#baseline", [0., 220., 50., 45.]);
    assert_eq!(harness.layout_rect("#k").y, 220.0);
}

#[test]
fn only_flex_items_collapse() {
    let harness = page(
        r#"<div class="f" style="position:relative;width:200px">
            <div id="a" class="c" style="position:absolute;width:50px;height:30px"></div>
            <div id="b" style="width:20px;height:10px"></div>
        </div>
        <div><div id="d" class="c" style="width:20px;height:10px"></div></div>
        <div style="display:grid"><div id="e" class="c" style="height:10px"></div></div>
        <div id="g" style="height:10px"></div>"#,
    );
    assert_rect(&harness, "#a", [0., 0., 50., 30.]);
    assert_rect(&harness, "#b", [0., 0., 20., 10.]);
    assert_rect(&harness, "#d", [0., 10., 20., 10.]);
    assert_rect(&harness, "#e", [0., 20., 800., 10.]);
    assert_rect(&harness, "#g", [0., 30., 800., 10.]);

    // Their visible descendants are rendered
    let harness = page(
        r#"<div class="f" style="position:relative;width:200px;height:30px">
            <div class="c" style="position:absolute"><div id="a" class="v" style="position:relative;z-index:1;width:20px;height:20px"></div></div>
        </div>
        <div style="display:grid"><div class="c"><div id="b" class="v" style="position:relative;z-index:1;width:20px;height:20px"></div></div></div>"#,
    );
    assert_eq!(harness.hit_node(5., 5.), harness.node("#a"));
    assert_eq!(harness.hit_node(5., 35.), harness.node("#b"));
}

const CHANGE: &str = r#"<div id="f" class="f" style="width:300px;gap:10px">
        <div id="a" class="A" style="width:50px">
            <div id="a1" class="v" style="width:30px;height:35px"><div id="a2" style="height:5px"></div></div>
        </div>
        <div id="b" style="flex:1"><span class="i"></span><span class="i"></span><span class="i"></span></div>
        <div id="d" class="D" style="width:60px;height:20px"></div>
    </div>
    <div id="after" style="height:10px"></div>"#;

#[test]
fn a_change_gives_the_layout_of_a_fresh_document() {
    let with = |a: &str, d: &str| {
        CHANGE
            .replace(r#"class="A""#, &format!(r#"class="{a}""#))
            .replace(r#"class="D""#, &format!(r#"class="{d}""#))
    };
    let mut harness = page(&with("", ""));
    let check = |harness: &Harness, body: String, width: u32| {
        let mut fresh = page(&body);
        fresh.set_viewport_size(width, 600);
        fresh.pump();
        assert_eq!(boxes(harness), boxes(&fresh), "{body}");
    };
    check(&harness, with("", ""), 800);
    set(&mut harness, "#a", "class", "c");
    check(&harness, with("c", ""), 800);
    set(&mut harness, "#d", "class", "c");
    check(&harness, with("c", "c"), 800);
    set(&mut harness, "#a", "class", "");
    check(&harness, with("", "c"), 800);
    let taller = with("", "c").replace("height:20px", "height:90px");
    set(&mut harness, "#d", "style", "width:60px;height:90px");
    check(&harness, taller.clone(), 800);
    let node = harness.node("#d");
    harness.base_mut().mutate().remove_node(node);
    harness.pump();
    let removed = taller.replace(
        r#"<div id="d" class="c" style="width:60px;height:90px"></div>"#,
        "",
    );
    check(&harness, removed, 800);

    // The whole container inherits the value, so its text and generated items are collapsed too
    let html = |class: &str| {
        format!(
            r#"<style>#g::before {{ content: ""; width: 20px; height: 30px }}</style>
            <div id="g" class="f {class}" style="width:50%">text<b id="h">b</b></div>
            <div id="after" style="height:10px"></div>"#
        )
    };
    let mut harness = page(&html(""));
    set(&mut harness, "#g", "class", "f c");
    check(&harness, html("c"), 800);
    harness.set_viewport_size(400, 600);
    harness.pump();
    check(&harness, html("c"), 400);
    assert_rect(&harness, "#g", [0., 0., 200., 30.]);
    set(&mut harness, "#g", "class", "f");
    check(&harness, html(""), 400);
}

#[test]
fn a_collapsed_item_is_not_hit() {
    let body = r#"<div class="f" style="width:300px;height:50px">
            <div id="a" class="c" style="width:50px"><div id="a1" style="height:20px"></div></div>
            <div id="b" style="width:100px"></div>
        </div>"#;
    let mut harness = page(body);
    assert_eq!(harness.hit_node(5., 5.), harness.node("#b"));
    set(&mut harness, "#a", "class", "");
    assert_eq!(harness.hit_node(5., 5.), harness.node("#a1"));
    assert_eq!(harness.hit_node(60., 5.), harness.node("#b"));
    set(&mut harness, "#a", "class", "c");
    assert_eq!(harness.hit_node(5., 5.), harness.node("#b"));
}

#[test]
fn nothing_of_a_collapsed_item_is_hit() {
    // The visible descendants are not rendered either, wherever they are
    let body = r#"<div class="f" style="width:300px;height:50px">
            <div id="a" class="c" style="width:50px">
                <div id="a1" class="v" style="width:30px;height:30px"><div id="a2" style="height:20px"></div></div>
                <div id="a3" class="v" style="position:absolute;left:200px;top:0;width:30px;height:30px"></div>
                <div id="a4" class="v" style="position:relative;z-index:1;width:30px;height:20px"></div>
            </div>
            <div id="b" style="width:100px"></div>
        </div>"#;
    let mut harness = page(body);
    for (x, y) in [(5., 5.), (5., 40.), (90., 5.)] {
        assert_eq!(harness.hit_node(x, y), harness.node("#b"), "{x} {y}");
    }
    assert_ne!(harness.hit_node(210., 5.), harness.node("#a3"));
    set(&mut harness, "#a", "class", "");
    assert_eq!(harness.hit_node(5., 5.), harness.node("#a2"));
    assert_eq!(harness.hit_node(5., 25.), harness.node("#a1"));
    assert_eq!(harness.hit_node(5., 40.), harness.node("#a4"));
    assert_eq!(harness.hit_node(210., 5.), harness.node("#a3"));
    assert_eq!(harness.hit_node(60., 5.), harness.node("#b"));
    set(&mut harness, "#a", "class", "c");
    assert_eq!(harness.hit_node(5., 5.), harness.node("#b"));
    assert_ne!(harness.hit_node(210., 5.), harness.node("#a3"));
}

#[test]
fn nested_and_long_containers_stay_fast() {
    for container in [
        "",
        "flex-wrap:wrap",
        "flex-direction:column",
        "align-items:baseline",
        "display:inline-flex",
        "flex-flow:column wrap;align-items:start",
    ] {
        let mut html = String::new();
        for level in 0..25 {
            write!(
                html,
                r#"<div class="f" style="{container}"><div class="c" style="flex:{level} 1 {level}px;height:9px">x</div><div style="flex:1">x"#
            )
            .unwrap();
        }
        let start = Instant::now();
        page(&html);
        let time = start.elapsed();
        println!("nested {container:?} {time:?}");
        assert!(time < Duration::from_secs(5), "{container}: {time:?}");
    }

    // Out-of-flow children are not laid out as collapsed items as well
    let mut html = String::new();
    for _ in 0..25 {
        html += r#"<div class="f c" style="position:absolute;width:90%;padding:1px">x"#;
    }
    let start = Instant::now();
    page(&html);
    let time = start.elapsed();
    println!("nested out of flow {time:?}");
    assert!(time < Duration::from_secs(5), "out of flow: {time:?}");

    let item = |i: usize| {
        let class = if i % 2 == 0 { "c" } else { "" };
        format!(r#"<div class="{class}" style="width:30px;height:9px"></div>"#)
    };
    let items: String = (0..20_000).map(item).collect();
    for wrap in ["nowrap", "wrap"] {
        let start = Instant::now();
        page(&format!(
            r#"<div class="f" style="flex-wrap:{wrap}">{items}</div>"#
        ));
        let time = start.elapsed();
        println!("20,000 items {wrap} {time:?}");
        assert!(time < Duration::from_secs(10), "{wrap}: {time:?}");
    }
}
