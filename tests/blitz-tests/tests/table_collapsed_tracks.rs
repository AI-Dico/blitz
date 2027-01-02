//! `visibility: collapse` on table rows, columns and their groups (CSS 2.1 17.5.5): the tracks take
//! no space and are not painted, but count for the sizes of the others.

use blitz_dom::{NodeId, QualName, ns};
use blitz_test_harness::Harness;
use std::time::{Duration, Instant};

type Rect = (f64, f64, f64, f64);

const STYLE: &str = "<!DOCTYPE html><style>html{background:white}body{margin:0;font:10px/10px sans-serif}table{border-spacing:10px}td{padding:0}td>div{width:50px;height:20px}.c{visibility:collapse}.v{visibility:visible}</style>";

fn page(body: &str) -> Harness {
    Harness::from_html(&format!("{STYLE}{body}"))
}

fn rect_of(h: &Harness, id: NodeId) -> Rect {
    let r = h.base().get_client_bounding_rect(id).unwrap();
    (r.x, r.y, r.width, r.height)
}

fn rect(h: &Harness, selector: &str) -> Rect {
    rect_of(h, h.node(selector))
}

#[track_caller]
fn assert_rects(h: &Harness, expected: &[(&str, Rect)]) {
    for &(selector, expected) in expected {
        assert_eq!(rect(h, selector), expected, "{selector}");
    }
}

fn paint(h: &mut Harness) -> Vec<u8> {
    anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |scene| blitz_paint::paint_scene(scene, &mut h.base_mut(), 1., 400, 400, 0, 0),
        400,
        400,
    )
}

#[track_caller]
fn assert_pixels(h: &mut Harness, expected: &[((usize, usize), [u8; 3])]) {
    let pixels = paint(h);
    for &((x, y), color) in expected {
        let found: [u8; 3] = pixels[(y * 400 + x) * 4..][..3].try_into().unwrap();
        assert_eq!(found, color, "at {x}, {y}");
    }
}

fn set(h: &mut Harness, id: NodeId, attr: &str, value: &str) {
    let name = QualName::new(None, ns!(), attr.into());
    h.base_mut().mutate().set_attribute(id, name, value);
}

const RED: [u8; 3] = [255, 0, 0];
const LIME: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const WHITE: [u8; 3] = [255; 3];

// All expected rectangles in this file are Chrome's.

#[test]
fn rows_take_no_space() {
    let h = page(
        "<table id=t><tr id=r1><td id=a><div></div><td id=b><div></div><tr id=r2 class=c><td id=c><div style='height:30px;width:80px'></div><td id=d><div></div><tr id=r3><td id=e><div></div><td><div></div></table>
        <table id=u><tr id=u1 class=c><td><div></div><tr id=u2><td><div></div></table>
        <table id=v><tbody id=g class=c><tr class=v id=v1><td id=va><div></div><tr id=v2><td><div></div></table>
        <div id=w class=c style='display:table'><div style='display:table-cell' id=wa><div style='height:20px;width:30px'></div></div></div>
        <div id=x></div>",
    );
    assert_rects(
        &h,
        &[
            ("#t", (0., 0., 160., 70.)),
            ("#r1", (10., 10., 140., 20.)),
            ("#a", (10., 10., 80., 20.)),
            ("#b", (100., 10., 50., 20.)),
            ("#r2", (10., 30., 140., 0.)),
            ("#c", (10., 30., 80., 0.)),
            ("#d", (100., 30., 50., 0.)),
            ("#r3", (10., 40., 140., 20.)),
            ("#e", (10., 40., 80., 20.)),
            ("#u", (0., 70., 70., 40.)),
            ("#u1", (10., 80., 50., 0.)),
            ("#u2", (10., 80., 50., 20.)),
            // The rows of a collapsed group are collapsed, whatever their own `visibility` is
            ("#v", (0., 110., 70., 20.)),
            ("#g", (10., 120., 50., 0.)),
            ("#v1", (10., 120., 50., 0.)),
            ("#va", (10., 120., 50., 0.)),
            ("#v2", (10., 120., 50., 0.)),
            // An anonymous row inherits it
            ("#w", (0., 130., 30., 0.)),
            ("#wa", (0., 130., 30., 0.)),
            ("#x", (0., 130., 800., 0.)),
        ],
    );
}

#[test]
fn columns_take_no_space() {
    let h = page(
        "<table id=t><col><col class=c><col><tr id=r1><td id=a><div></div><td id=b><div style='height:60px'></div><td id=c><div></div><tr id=r2><td id=d colspan=2><div></div><td id=e><div></div><tr><td id=f><td id=g colspan=2><div></div></table>
        <table id=u dir=rtl><col><col class=c><col><tr id=ur><td id=ua><div></div><td id=ub><div></div><td id=uc><div></div><tr><td id=ud colspan=2><div></div><td id=ue><div></div></table>
        <table id=v><colgroup class=c><col class=v><col></colgroup><col><tr><td id=va><div></div><td id=vb><div></div><td id=vc><div></div></table>
        <table id=w><colgroup class=c span=2></colgroup><tr><td id=wa><div></div><td id=wb><div></div><td id=wc><div></div></table>
        <table id=x><col class=c><col class=c><tr><td><div></div><td id=xb><div></div></table>",
    );
    assert_rects(
        &h,
        &[
            ("#t", (0., 0., 130., 140.)),
            ("#r1", (10., 10., 110., 60.)),
            ("#a", (10., 10., 50., 60.)),
            ("#b", (60., 10., 0., 60.)),
            ("#c", (70., 10., 50., 60.)),
            ("#d", (10., 80., 50., 20.)),
            ("#e", (70., 80., 50., 20.)),
            ("#g", (60., 110., 60., 20.)),
            ("#u", (0., 140., 130., 70.)),
            ("#ur", (10., 150., 110., 20.)),
            ("#ua", (70., 150., 50., 20.)),
            ("#ub", (70., 150., 0., 20.)),
            ("#uc", (10., 150., 50., 20.)),
            ("#ud", (70., 180., 50., 20.)),
            ("#ue", (10., 180., 50., 20.)),
            // Columns only inherit it from their group
            ("#v", (0., 210., 130., 40.)),
            ("#va", (10., 220., 50., 20.)),
            ("#vb", (60., 220., 0., 20.)),
            // A group without columns stands for as many as its `span`
            ("#w", (0., 250., 70., 40.)),
            ("#wb", (10., 260., 0., 20.)),
            ("#wc", (10., 260., 50., 20.)),
            ("#x", (0., 290., 20., 40.)),
            ("#xb", (10., 300., 0., 20.)),
        ],
    );
}

#[test]
fn right_to_left_and_positioned_tables() {
    let h = page(
        "<table id=t style='position:relative'><col><col class=c><tr><td><div></div><i id=x style='position:absolute;right:0;bottom:0;width:5px;height:5px'></i><td><div></div><tr class=c><td><div></div></table>
        <table id=y style='width:200px' dir=rtl><caption id=cap><div style='height:10px'></div></caption><col class=c><tr><td id=e><div></div><td id=f><div></div></table>
        <div style='display:flex;width:300px;direction:rtl'><table id=z><col class=c><tr><td><div></div><td id=g><div></div></table></div>",
    );
    assert_rects(
        &h,
        &[
            ("#t", (0., 0., 70., 40.)),
            ("#x", (65., 35., 5., 5.)),
            ("#y", (0., 40., 105., 50.)),
            ("#cap", (0., 40., 105., 10.)),
            ("#e", (95., 60., 0., 20.)),
            ("#f", (10., 60., 85., 20.)),
            // A flex container keeps the width that it has given the table
            ("#z", (170., 90., 130., 40.)),
            ("#g", (240., 100., 50., 20.)),
        ],
    );
}

#[test]
fn rows_of_vertical_tables_take_no_width() {
    let h = page(
        "<div style='writing-mode:vertical-lr;height:30px;width:9px'><p id=p style='margin:0;width:5px'></p></div>
        <table id=v style='writing-mode:vertical-rl'><col><col class=c><tr id=r1><td id=a><div></div><td id=b><div></div><tr id=r2 class=c><td><div></div><tr id=r3><td id=c><div></div><td></table>",
    );
    // Only with the `writing-mode` feature of blitz-dom
    if rect(&h, "#p").3 != 30. {
        return;
    }
    assert_rects(
        &h,
        &[
            ("#v", (0., 30., 130., 40.)),
            ("#r1", (70., 40., 50., 20.)),
            ("#a", (70., 40., 50., 20.)),
            ("#b", (70., 60., 50., 0.)),
            ("#r2", (70., 40., 0., 20.)),
            ("#c", (10., 40., 50., 20.)),
        ],
    );
}

#[test]
fn spanning_cells_lose_the_collapsed_rows() {
    let h = page(
        "<table id=t><tr id=r1><td id=a rowspan=3><div style='height:80px'></div><td><div></div><tr id=r2 class=c><td><div></div><tr id=r3><td><div></div></table>
        <table id=u><tr class=c><td id=ua rowspan=2><div style='height:70px'></div><td><div></div><tr id=u2><td id=uc><div></div></table>
        <table id=v><tr><td id=va rowspan=2 style='vertical-align:bottom'><div id=vd style='height:10px'></div><td><div></div><tr class=c><td><div></div></table>",
    );
    assert_rects(
        &h,
        &[
            ("#t", (0., 0., 130., 70.)),
            ("#a", (10., 10., 50., 50.)),
            ("#r2", (10., 30., 110., 0.)),
            ("#r3", (10., 40., 110., 20.)),
            // A cell goes with the row that it starts in
            ("#u", (0., 70., 130., 50.)),
            ("#ua", (10., 80., 50., 0.)),
            ("#uc", (70., 80., 50., 30.)),
            // The content is laid out in the box that is left
            ("#va", (10., 130., 50., 20.)),
            ("#vd", (10., 140., 50., 10.)),
        ],
    );
}

#[test]
fn sizes_of_the_table_are_for_all_tracks() {
    let h = page(
        "<table id=t style='height:150px;width:200px;border-spacing:0'><col style='width:100px'><col class=c><tr><td id=a>x<td><tr class=c><td>x<td><tr><td id=b>x<td></table>
        <table id=u style='table-layout:fixed;width:400px'><col style='width:100px'><col class=c style='width:50px'><col><tr id=r1><td id=ua><td id=ub><td id=uc><div></div></table>
        <table id=v style='height:100px;width:210px'><caption id=cap><div style='height:15px'></div></caption><col style='width:80px'><col class=c><tr><td id=va><div></div><td><div></div><tr class=c><td><div></div></table>
        <table id=w style='min-height:90px;width:50%'><col style='width:25%'><col class=c style='width:75%'><tr><td style='width:25%'><div></div><td><div></div><tr class=c><td><div></div></table>",
    );
    assert_rects(
        &h,
        &[
            ("#t", (0., 0., 100., 100.)),
            ("#a", (0., 0., 100., 50.)),
            ("#b", (0., 50., 100., 50.)),
            ("#u", (0., 100., 340., 40.)),
            ("#ua", (10., 110., 100., 20.)),
            ("#ub", (110., 110., 0., 20.)),
            ("#uc", (120., 110., 210., 20.)),
            ("#v", (0., 140., 100., 70.)),
            ("#cap", (0., 140., 100., 15.)),
            ("#va", (10., 165., 80., 35.)),
        ],
    );
    assert_eq!(rect(&h, "#w").3, 50.);
}

#[test]
fn parents_measure_what_they_lay_out() {
    const TABLE: &str =
        "<col><col class=c><tr><td><div></div><td><div></div><tr class=c><td><div></div></table>";
    let h = page(&format!(
        "<div style='float:left' id=f><table id=t1>{TABLE}</div>
        <div style='clear:left;display:flow-root;width:300px' id=g><table id=t2 style='float:right'>{TABLE}</div>
        <div style='width:300px'><table id=t3 style='margin:auto'>{TABLE}</div>
        <div style='width:300px;display:flex' id=x><table id=t4>{TABLE}<div id=x1 style='width:20px'></div></div>
        <div style='width:300px;height:100px;display:flex;align-items:flex-end'><table id=t5 style='height:80px'>{TABLE}</div>
        <div style='position:relative;height:100px;width:300px'><table id=t6 style='position:absolute;inset:0;margin:auto;height:90px;width:200px'>{TABLE}<table id=t7 style='position:absolute;right:0;bottom:0'>{TABLE}</div>
        <div style='width:120px' id=i><table style='display:inline-table;vertical-align:top' id=t8>{TABLE}<i style='display:inline-block;width:40px;height:10px;vertical-align:top' id=i1></i></div>
        <div style='float:left' id=j><table style='display:inline-table;vertical-align:top' id=t9>{TABLE}</div>
        <table style='clear:left;border-spacing:0'><tr><td id=k><table>{TABLE}<td id=k1><div></div></table>"
    ));
    assert_rects(
        &h,
        &[
            // The width of the content of a parent is that of all columns
            ("#f", (0., 0., 130., 40.)),
            ("#t1", (0., 0., 70., 40.)),
            ("#g", (0., 40., 300., 40.)),
            ("#t2", (230., 40., 70., 40.)),
            ("#t3", (115., 80., 70., 40.)),
            ("#x", (0., 120., 300., 40.)),
            ("#t4", (0., 120., 130., 40.)),
            ("#x1", (130., 120., 20., 40.)),
            ("#t5", (0., 215., 130., 45.)),
            ("#t6", (50., 285., 200., 50.)),
            ("#t7", (170., 320., 130., 40.)),
            ("#i", (0., 360., 120., 40.)),
            ("#i1", (70., 360., 40., 10.)),
            ("#t8", (0., 360., 70., 40.)),
            ("#j", (0., 400., 130., 40.)),
            ("#k", (0., 440., 130., 40.)),
            ("#k1", (130., 440., 50., 40.)),
        ],
    );
}

#[test]
fn first_row_gives_the_baseline() {
    let h = page(
        "<div style='line-height:30px'><b id=a style='display:inline-block;width:5px;height:5px'></b><table style='display:inline-table;border-spacing:0;line-height:10px' id=t><tr><td style='height:20px;vertical-align:baseline'><b style='display:inline-block;width:5px;height:12px'></b></td></tr><tr class=c><td style='height:50px'></table></div>",
    );
    // The bottom of the box in the first row is on the line
    assert_eq!(rect(&h, "#a").1 + 5.0, rect(&h, "#t").1 + 12.0);
    // Also if that row is collapsed
    let h = page(
        "<div style='line-height:30px'><b id=a style='display:inline-block;width:5px;height:5px'></b><table style='display:inline-table;border-spacing:0;line-height:10px' id=t><tr class=c><td style='height:50px;vertical-align:baseline'><b style='display:inline-block;width:5px;height:12px'></b><tr><td style='height:20px'></table></div>",
    );
    assert_eq!(rect(&h, "#t").3, 20.0);
    assert_eq!(rect(&h, "#a").1 + 5.0, rect(&h, "#t").1 + 12.0);
}

/// With `vertical-align: last baseline` that of the last column counts, of the cells that end in the row.
#[test]
fn last_row_gives_the_last_baseline() {
    let offset = |above: &str, below: &str| {
        let bar =
            |height| format!("<b style='display:inline-block;width:5px;height:{height}px'></b>");
        let h = page(&format!(
            "<div style='line-height:60px'><b id=a style='display:inline-block;width:5px;height:5px'></b><table style='display:inline-table;line-height:10px;vertical-align:last baseline' id=t>{above}<tr><td rowspan=2 style='vertical-align:top'>{}<td><tr><td style='vertical-align:top;height:40px'>{}{below}</table></div>",
            bar(12),
            bar(14),
        ));
        rect(&h, "#a").1 + 5.0 - rect(&h, "#t").1
    };
    // Below the spacing, an empty row, and the spacing again
    assert_eq!(offset("", ""), 34.0);
    assert_eq!(offset("<tr class=c><td><div></div>", ""), 34.0);
    // A collapsed row counts too, as in Chrome. It starts where the one before it ends.
    assert_eq!(offset("", "<tr class=c><td colspan=2><div></div>"), 60.0);
}

#[test]
fn nothing_of_a_collapsed_cell_is_rendered() {
    let mut h = page(
        "<table><tr><td><div></div><tr class=c style='background:red'><td class=v style='background:red'><div style='position:relative;z-index:1;background:red;height:60px' id=x></div>
        <tr class=c style='position:relative'><td><div class=v style='position:absolute;left:100px;top:0;background:red'></div><div class=v style='background:red'></div></table>
        <table style='position:absolute;left:200px'><tr class=c><td rowspan=2 class=v style='border:5px solid red'><div></div><td><tr><td><div style='height:60px'></div></table>
        <table style='border-spacing:0'><col class=c><tr><td style='background:red'><div style='position:relative;background:red' id=y>text</div><td style='background:lime' id=z><div></div></table>",
    );
    assert_pixels(
        &mut h,
        &[
            ((15, 35), WHITE),
            ((15, 15), WHITE),
            ((110, 40), WHITE),
            ((212, 53), WHITE),
            ((1, 45), LIME),
            ((45, 45), LIME),
            ((55, 45), WHITE),
        ],
    );
    assert_ne!(h.hit_node(15., 35.), h.node("#x"));
    assert_eq!(h.hit_node(5., 45.), h.node("#z div"));
}

#[test]
fn spanning_cells_are_clipped() {
    let mut h = page(
        "<table id=t><col><col class=c><tr><td colspan=2 style='background:blue'><div style='width:110px;position:relative;background:red' id=x></div><tr><td><div></div><td><div></div></table>
        <table><tr><td rowspan=2 style='background:blue;vertical-align:top'><div style='height:60px;background:red' id=y></div><td><div style='height:30px'></div><tr class=c><td><div></div></table>",
    );
    assert_pixels(
        &mut h,
        &[
            ((15, 15), RED),
            ((55, 15), RED),
            ((65, 15), WHITE),
            ((90, 15), WHITE),
            ((15, 85), RED),
            ((15, 125), WHITE),
        ],
    );
    assert_eq!(h.hit_node(55., 15.), h.node("#x"));
    let hit = |x, y| h.hit(x, y).map(|hit| hit.node_id);
    assert_ne!(hit(75., 15.), Some(h.node("#x")));
    assert_eq!(h.hit_node(15., 85.), h.node("#y"));
    assert_ne!(hit(15., 125.), Some(h.node("#y")));
}

/// A table looks like one without the hidden tracks.
#[test]
fn collapsed_borders_follow_the_visible_tracks() {
    let cell = |css: &str| format!("<td style='{css}'><div></div>");
    for dir in ["ltr", "rtl"] {
        let table = format!("<table id=t dir={dir} style='border-collapse:collapse'>");
        let check = |hidden: &str, visible: &str| {
            let mut h = page(&format!("{table}{hidden}</table>"));
            let mut visible = page(&format!("{table}{visible}</table>"));
            assert_eq!(rect(&h, "#t"), rect(&visible, "#t"), "{dir}: {hidden}");
            assert!(paint(&mut h) == paint(&mut visible), "{dir}: {hidden}");
        };
        let [red, lime, blue] = ["red", "lime", "blue"]
            .map(|color| cell(&format!("border:4px solid;background:{color}")));
        check(
            &format!(
                "<col class=c><col><col class=c><col><col class=c><tr class=c>{red}{red}{red}{red}{red}<tr>{red}{lime}{red}{blue}{red}<tr class=c>"
            ),
            &format!("<tr>{lime}{blue}"),
        );
        check(
            &format!("<col><col class=c><tr>{lime}{red}"),
            &format!("<tr>{lime}"),
        );
        // The backgrounds of the tracks reach into the borders between them
        let clear = cell("border:6px solid transparent");
        let [lime, blue] =
            ["lime", "blue"].map(|color| format!("<col style='background:{color}'>"));
        let hidden = "<col class=c style='background:red'>";
        check(
            &format!(
                "{hidden}{lime}{hidden}{blue}{hidden}<tr class=c>{clear}<tr>{0}<tr class=c>{clear}",
                clear.repeat(5)
            ),
            &format!("{lime}{blue}<tr>{clear}{clear}"),
        );
        check(
            &format!(
                "<tr class=c>{clear}<tr style='background:lime'>{clear}<tr style='background:blue'>{clear}<tr class=c>{clear}"
            ),
            &format!("<tr style='background:lime'>{clear}<tr style='background:blue'>{clear}"),
        );
    }
}

#[test]
fn backgrounds_of_tracks_are_behind_what_is_left_of_a_cell() {
    let mut h = page(
        "<table><col style='background:lime'><col class=c style='background:red'><tr><td colspan=2><div></div><tr style='background:blue'><td rowspan=2><div></div><td><div></div><tr class=c style='background:red'><td></table>",
    );
    assert_pixels(
        &mut h,
        &[
            ((15, 15), LIME),
            ((65, 15), WHITE),
            ((15, 45), BLUE),
            ((65, 45), WHITE),
            ((15, 65), WHITE),
        ],
    );
}

#[test]
fn collapsed_tracks_do_not_overflow() {
    let h = page(
        "<div id=s style='overflow:auto;width:100px;height:60px'><table style='border-spacing:0'><tr><td><div></div><td rowspan=2><div style='height:30px'></div><tr class=c><td><div style='height:300px'></div></table></div>",
    );
    let base = h.base();
    let scroller = base.get_node(h.node("#s")).unwrap();
    assert_eq!(scroller.scroll_height(), 60.0);
}

/// Collapsing each part, and showing it again, ends in the layout and the picture of a fresh parse.
#[test]
fn changes_match_a_fresh_parse() {
    for style in [
        "",
        "border-collapse:collapse",
        "table-layout:fixed;width:200px;height:200px",
    ] {
        let body = format!(
            "<div id=root><table style='{style}'><caption>top</caption><colgroup><col style='background:blue'></col></colgroup><colgroup><col></col><col></col></colgroup><tbody><tr><td rowspan='3' style='border:2px solid'><div style='height:90px;background:red'><i style='position:relative'>m</i></div></td><td colspan='2'><div style='width:120px;background:lime'><i style='position:relative'>m</i></div></td></tr><tr><td><div class='v'>m</div></td><td><div>m</div></td></tr></tbody><tbody style='position:relative'><tr><td><div>m</div></td><td rowspan='2'><div style='height:60px;position:relative;background:lime'>m</div></td><td><p style='position:absolute;left:5px;margin:0'>m</p></td></tr><tr><td><div>m</div></td></tr></tbody></table><p>after</p></div>"
        );
        let parts = "#root table, #root colgroup, #root col, #root tbody, #root tr, #root td";
        let mut h = page(&body);
        let boxes = |h: &Harness| -> Vec<Rect> {
            let ids = h.query_all("#root *");
            ids.into_iter().map(|id| rect_of(h, id)).collect()
        };
        let initial = (boxes(&h), paint(&mut h));
        for (index, id) in h.query_all(parts).into_iter().enumerate() {
            set(&mut h, id, "class", "c");
            h.pump();
            let mut fresh = page(&body);
            let twin = fresh.query_all(parts)[index];
            set(&mut fresh, twin, "class", "c");
            let markup = fresh
                .base()
                .get_node(fresh.node("#root"))
                .unwrap()
                .outer_html();
            let mut fresh = page(&markup);
            assert_eq!(boxes(&h), boxes(&fresh), "{style}: {index} collapsed");
            assert!(
                paint(&mut h) == paint(&mut fresh),
                "{style}: {index} painted"
            );
            set(&mut h, id, "class", "");
            h.pump();
            assert_eq!(boxes(&h), initial.0, "{style}: {index} shown");
            assert!(paint(&mut h) == initial.1, "{style}: {index} painted again");
        }
    }
}

/// What is in a hidden track still counts, for the parents that measure the table too.
#[test]
fn content_changes_match_a_fresh_parse() {
    for parent in [
        "width:300px",
        "float:left",
        "display:flex",
        "display:flex;flex-direction:column",
        "display:grid;justify-items:end",
        "position:absolute;right:0",
        "direction:rtl",
    ] {
        let body = |hidden: u32, shown: u32| {
            format!(
                "<div style='{parent}'><table id=t><col></col><col class='c'></col><tbody><tr><td><div id=a style='height:{shown}px'></div></td><td><div></div></td></tr><tr class='c'><td rowspan=2><div id=b style='width:{hidden}px'></div></td></tr><tr><td colspan=2>text</td></tr></tbody></table><i>after</i></div>"
            )
        };
        let boxes = |h: &Harness| -> Vec<Rect> {
            let ids = h.query_all("body *");
            ids.into_iter().map(|id| rect_of(h, id)).collect()
        };
        let mut h = page(&body(50, 20));
        for (hidden, shown) in [(90, 20), (90, 70), (10, 5)] {
            let (a, b) = (h.node("#a"), h.node("#b"));
            set(&mut h, b, "style", &format!("width:{hidden}px"));
            set(&mut h, a, "style", &format!("height:{shown}px"));
            h.pump();
            let fresh = page(&body(hidden, shown));
            assert_eq!(boxes(&h), boxes(&fresh), "{parent}: {hidden}, {shown}");
        }
    }
}

fn time(what: &str, limit: Duration, work: impl FnOnce()) {
    let start = Instant::now();
    work();
    let elapsed = start.elapsed();
    eprintln!("{what}: {elapsed:?}");
    assert!(elapsed < limit, "{what} took {elapsed:?}");
}

#[test]
fn long_and_deep_tables_stay_fast() {
    const COUNT: usize = 20_000;
    let rows = "<tr><td rowspan=2>x<td>x<tr class=c><td>x".repeat(COUNT / 2);
    let limit = Duration::from_secs(60);
    let mut long = None;
    time("20,000 rows", limit, || {
        long = Some(page(&format!(
            "<table style='border-spacing:0' id=t>{rows}</table>"
        )));
    });
    let mut h = long.unwrap();
    assert_eq!(rect(&h, "#t").3, 10.0 * (COUNT / 2) as f64);
    time("showing one of them", limit, || {
        let row = h.query_all("tr")[1];
        set(&mut h, row, "class", "");
        h.pump();
    });
    assert_eq!(rect(&h, "#t").3, 10.0 * (COUNT / 2 + 1) as f64);

    // Unoptimized frames are too large for the stack of a test
    let deep = move || {
        for (what, style) in [("25 levels", ""), ("25 flex levels", "display:flex")] {
            let open = format!(
                "<div style='{style}'><table style='border-spacing:0;height:20px'><col><col class=c><tr><td>"
            );
            let close = "<td>x<tr class=c><td>x</table></div>";
            let html = format!("{}<b id=b>x</b>{}", open.repeat(25), close.repeat(25));
            time(what, limit, || assert!(rect(&page(&html), "#b").3 > 0.0));
        }
    };
    let thread = std::thread::Builder::new().stack_size(64 << 20).spawn(deep);
    thread.unwrap().join().unwrap();
}

/// The spans reach past the last column that a table counts, and that its grid has.
#[test]
fn very_many_wide_spans_do_not_panic() {
    for layout in ["fixed", "auto"] {
        let table = |class: &str| {
            let cells = "<td colspan=1000></td>".repeat(66);
            let mut h = page(&format!(
                "<table id=t style='border-spacing:0;table-layout:{layout};width:600px'><col class={class}><tr>{cells}<td id=last>x</table>"
            ));
            paint(&mut h);
            (rect(&h, "#t"), rect(&h, "#last"))
        };
        // The first column is next to nothing of the width
        let (all, collapsed) = (table("v"), table("c"));
        assert!((all.0.2 - 600.).abs() < 1., "{layout}: {:?}", all.0);
        assert!(
            (collapsed.0.2 - all.0.2).abs() < 10.,
            "{layout}: {:?}",
            collapsed.0
        );
        assert_eq!(collapsed.0.3, all.0.3, "{layout}");
        assert!(
            (collapsed.1.0 - all.1.0).abs() < 10.,
            "{layout}: {:?}",
            collapsed.1
        );
    }
}

/// The border of a box is its own where its content is clipped to the padding box.
#[test]
fn clipped_content_takes_no_hits() {
    let cut = "<table style='border-spacing:0;table-layout:fixed;width:160px'><col><col class=c><tr><td colspan=2";
    for (start, end) in [
        (format!("{cut} id=box style='border:10px solid"), "</table>"),
        (
            "<div id=box style='overflow:hidden;width:60px;border:10px solid".to_string(),
            "</div>",
        ),
        (
            "<div id=box style='overflow:clip;display:flow-root;width:60px;border:10px solid"
                .to_string(),
            "</div>",
        ),
    ] {
        for place in [
            "position:relative;left:-10px",
            "margin-left:-10px",
            "float:left;margin-left:-10px",
        ] {
            let mut h = page(&format!(
                "{start}'><p id=x style='margin:0;width:200px;height:30px;background:red;{place}'></p>{end}"
            ));
            assert_pixels(
                &mut h,
                &[((5, 15), [0; 3]), ((15, 15), RED), ((85, 15), WHITE)],
            );
            let hit = |x| h.hit(x, 15.).map(|hit| hit.node_id);
            assert_eq!(hit(5.), Some(h.node("#box")), "{start} {place}");
            assert_eq!(hit(15.), Some(h.node("#x")), "{start} {place}");
            assert_ne!(hit(100.), Some(h.node("#x")), "{start} {place}");
        }
    }
    // The overflow of the root element is that of the viewport
    let h = page(
        "<style>html{overflow:hidden;height:5px}</style><p id=x style='margin:0;height:30px'></p>",
    );
    assert_eq!(h.hit_node(5., 20.), h.node("#x"));
    // A rendered legend is not clipped
    let h = page(
        "<fieldset style='margin:0;padding:0;overflow:hidden;border:10px solid'><legend id=x style='padding:0;height:30px;width:30px'></legend></fieldset>",
    );
    assert_eq!(h.hit_node(15., 3.), h.node("#x"));
}
