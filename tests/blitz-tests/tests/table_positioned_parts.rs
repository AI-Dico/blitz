//! `position: relative` and `sticky` on table parts, most of which have no box of their own.

use blitz_dom::{QualName, ScrollBehavior, local_name, ns};
use blitz_test_harness::Harness;

type Rect = (f64, f64, f64, f64);

fn page(body: &str) -> String {
    format!(
        "<!DOCTYPE html><style>html{{background:white}}body{{margin:0}}td,th{{padding:0}}td>div,th>div{{width:50px;height:20px}}.a{{position:absolute;inset:0}}</style>{body}"
    )
}

fn rect(h: &Harness, selector: &str) -> Rect {
    let r = h.base().get_client_bounding_rect(h.node(selector)).unwrap();
    (r.x, r.y, r.width, r.height)
}

fn set_style(h: &mut Harness, selector: &str, value: &str) {
    let id = h.node(selector);
    h.base_mut().mutate().set_attribute(
        id,
        QualName::new(None, ns!(), local_name!("style")),
        value,
    );
    h.pump();
}

fn pixel(h: &mut Harness, x: usize, y: usize) -> [u8; 3] {
    let pixels = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |scene| blitz_paint::paint_scene(scene, &mut h.base_mut(), 1., 400, 400, 0, 0),
        400,
        400,
    );
    pixels[(y * 400 + x) * 4..][..3].try_into().unwrap()
}

const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const WHITE: [u8; 3] = [255; 3];

/// All expected numbers in this file are Chrome's.
#[test]
fn percentages_refer_to_the_part_around() {
    let h = Harness::from_html(&page(
        "<table style='border-spacing:10px;height:200px;width:300px'><caption id=cap style='position:relative;top:10%;left:10%;height:20px'></caption>
        <thead id=h><tr><th><div></div></th><th><div></div></th></tr></thead>
        <tbody id=b style='position:relative;top:10%;left:10%'><tr id=r style='position:relative;top:10%;left:10%'><td id=c1 style='position:relative;top:10%;left:10%'><div></div></td><td id=c2><div></div></td></tr>
        <tr id=r2><td id=c3><div></div></td><td></td></tr></tbody></table>
        <table style='border:10px solid;padding:20px;border-spacing:10px;width:400px;height:200px;box-sizing:border-box'><tbody style='position:relative;left:10%;top:10%'><tr><td id=d><div></div></table>
        <table style='border-spacing:0;height:100px;width:100px'><tbody style='position:relative;height:50px'><tr style='top:10%;position:relative;height:50px'><td id=e style='top:10%;position:relative;'><div></div></table>",
    ));
    assert_eq!(rect(&h, "#cap"), (30., 20., 300., 20.));
    let x = |selector: &str| rect(&h, selector).0;
    assert_eq!((x("#c1"), x("#c2"), x("#c3")), (96., 213., 40.));
    // Only the height of the table is definite.
    let y = |selector: &str| rect(&h, selector).1;
    let head = rect(&h, "#h");
    let row = head.1 + head.3 + 10. + 20.;
    assert_eq!((y("#c1"), y("#c2")), (row, row));
    assert_eq!(rect(&h, "#d"), (74., 274., 320., 120.));
    assert_eq!(rect(&h, "#e"), (0., 430., 100., 100.));
}

#[test]
fn direction_of_the_table_decides_which_inset_counts() {
    let h = Harness::from_html(&page(
        "<table dir=rtl style='border-spacing:10px;width:300px'><tbody id=b dir=ltr style='position:relative;left:5px;right:20px'><tr id=r style='position:relative;left:5px;right:7px;bottom:3px'><td id=c1 dir=ltr style='position:relative;left:4px;right:30px'><div></div></td><td id=c2><div></div></td></tr></tbody></table>",
    ));
    assert_eq!(rect(&h, "#b"), (-10., 10., 280., 20.));
    assert_eq!(rect(&h, "#r"), (-17., 7., 280., 20.));
    assert_eq!(rect(&h, "#c1"), (98., 7., 135., 20.));
    assert_eq!(rect(&h, "#c2"), (-17., 7., 135., 20.));
}

#[test]
fn insets_are_physical_in_vertical_tables() {
    let h = Harness::from_html(&page(
        "<table style='border-spacing:0;writing-mode:vertical-rl'><tbody id=b style='position:relative;left:3px;top:5px'><tr id=r style='position:relative;right:10px'><td id=c style='position:relative;bottom:7px'><div></div></td><td><p id=a class=a style='margin:0'></p></td></tr></table>",
    ));
    assert_eq!(rect(&h, "#b"), (3., 5., 50., 20.));
    assert_eq!(rect(&h, "#r"), (-7., 5., 50., 20.));
    assert_eq!(rect(&h, "#c"), (-7., -2., 50., 20.));
    assert_eq!(rect(&h, "#a"), (-7., 5., 50., 20.));
}

#[test]
fn positioned_rows_and_groups_contain_absolute_boxes() {
    let h = Harness::from_html(&page(
        "<table style='border-spacing:10px'><tbody style='position:relative;top:5px'>
        <tr id=r3><td rowspan=2><div></div></td><td><div></div><p id=x3 class=a style='margin:0'></p></td></tr>
        <tr style='position:relative;left:3px' id=r4><td><div></div><p id=x4 class=a style='margin:0'></p></td></tr>
        <tr id=r5><td style='position:relative;top:1px;height:10px'><p id=x5 class=a style='margin:0'></p></td></tr></tbody></table>",
    ));
    assert_eq!(rect(&h, "#r3"), (10., 15., 110., 20.));
    assert_eq!(rect(&h, "#r4"), (13., 45., 110., 20.));
    assert_eq!(rect(&h, "#x4"), (13., 45., 110., 20.));
    assert_eq!(rect(&h, "#x3"), (10., 15., 110., 70.));
    assert_eq!(rect(&h, "#x5"), (10., 76., 50., 10.));
    assert_eq!(h.hit_node(15., 60.), h.node("#x4"));
}

/// Without insets, an absolutely positioned box is where it would be in its cell.
#[test]
fn static_positions_follow_the_cell() {
    let h = Harness::from_html(&page(
        "<div style='height:30px'></div><table style='border-spacing:10px'><caption style='height:15px'></caption><tr style='position:relative;top:5px'><td><div></div></td><td style='position:relative;left:3px'><div></div></td><td><div></div><i id=x style='position:absolute;width:4px;height:4px'></i></td></tr><tr><td></td><td style='position:static'><i id=y style='position:absolute;width:4px;height:4px'></i></td></tr></table>",
    ));
    assert_eq!(rect(&h, "#x"), (130., 80., 4., 4.));
    assert_eq!(rect(&h, "#y"), (70., 85., 4., 4.));
}

#[test]
fn shifted_cells_count_as_scrollable_overflow() {
    let h = Harness::from_html(&page(
        "<div id=s style='overflow:auto;width:100px;height:100px'><table style='border-spacing:0'><tbody><tr style='position:relative;left:200px;top:300px'><td><div></div></table></div>
        <div id=t style='overflow:auto;width:100px;height:100px'><table style='border-spacing:0'><tbody><tr><td style='position:relative;left:200px;top:300px'><div></div></table></div>",
    ));
    for selector in ["#s", "#t"] {
        let base = h.base();
        let node = base.get_node(h.node(selector)).unwrap();
        assert_eq!((node.scroll_width(), node.scroll_height()), (250., 320.));
    }
}

const COLOURS: &str = "<div style='height:5px'></div><table style='border-spacing:4px'><tbody id=b style='background:red'><tr id=r><td id=c><div></div></td><td id=d><div></div></td></tr></tbody></table>";

#[test]
fn backgrounds_move_with_the_part_and_leave_nothing_behind() {
    for part in ["#b", "#r"] {
        let mut h = Harness::from_html(&page(COLOURS));
        let background = if part == "#b" { "background:red;" } else { "" };
        set_style(
            &mut h,
            part,
            &format!("{background}position:relative;top:50px"),
        );
        assert_eq!(pixel(&mut h, 20, 20), WHITE, "{part}");
        assert_eq!(pixel(&mut h, 20, 70), RED, "{part}");
        assert_eq!(h.hit_node(20., 70.), h.node("#c div"));
        set_style(&mut h, part, background);
        assert_eq!(pixel(&mut h, 20, 20), RED, "{part}");
        assert_eq!(rect(&h, "#c"), (4., 9., 50., 20.));
    }
}

#[test]
fn collapsed_borders_move_with_the_row_group() {
    let mut h = Harness::from_html(&page(
        "<style>td{border:4px solid blue}</style><table style='border-collapse:collapse'><tbody style='position:relative;top:50px'><tr><td><div></div></td></tr></tbody></table>",
    ));
    assert_eq!(pixel(&mut h, 30, 1), WHITE);
    assert_eq!(pixel(&mut h, 30, 52), BLUE);
    assert_eq!(pixel(&mut h, 1, 60), BLUE);
    // The engine adds the border to the cell as well.
    assert_eq!(pixel(&mut h, 30, 84), BLUE);
}

#[test]
fn positioned_rows_stack_by_their_z_index() {
    let html = |z: &str| {
        page(&format!(
            "<table style='border-spacing:0'><tr style='position:relative;top:20px;{z}'><td style='background:red'><div></div></td></tr><tr><td style='position:relative;z-index:1;background:blue'><div></div></td></tr></table>"
        ))
    };
    assert_eq!(pixel(&mut Harness::from_html(&html("")), 10, 30), BLUE);
    let mut h = Harness::from_html(&html("z-index:2"));
    assert_eq!(pixel(&mut h, 10, 30), RED);
    assert_eq!(h.hit_node(10., 30.), h.node("tr:first-child td div"));
}

/// CSS 2.1 Appendix E: tree order, also between a box lifted out of a static box and an absolutely
/// positioned box beside it.
#[test]
fn positioned_boxes_of_one_level_paint_in_tree_order() {
    let mut h = Harness::from_html(&page(
        "<div style='position:relative'><div><div class=a style='background:red;height:20px;width:50px'></div><div><div style='position:relative;background:blue;height:20px;width:50px'></div></div></div></div>",
    ));
    assert_eq!(pixel(&mut h, 10, 10), BLUE);
}

/// A change has to end in the layout of a document that had the style from the start.
#[test]
fn changes_match_a_fresh_document() {
    let html = |g: &str, r: &str, c: &str| {
        page(&format!(
            "<table style='width:50%;border-spacing:2px'><caption id=cap>c</caption><tbody id=g style='{g}'><tr id=r style='{r}'><td id=c style='{c}'><div></div><i id=a class=a></i></td><td id=d><div></div></td></tr><tr id=q><td id=e><div></div></td></tr></tbody></table>"
        ))
    };
    let states = [
        ("", "", ""),
        ("position:relative;left:10%", "", ""),
        (
            "position:relative;left:20%",
            "position:relative;top:3px",
            "",
        ),
        (
            "",
            "position:relative;top:9px",
            "position:relative;left:5px",
        ),
        ("transform:translate(0)", "", "position:relative;left:10%"),
        ("position:sticky;top:0", "position:relative;left:4px", ""),
        ("", "", "position:relative"),
        ("", "", ""),
    ];
    let mut h = Harness::from_html(&html("", "", ""));
    for (g, r, c) in states {
        set_style(&mut h, "#g", g);
        set_style(&mut h, "#r", r);
        set_style(&mut h, "#c", c);
        for width in [700, 500] {
            h.set_viewport_size(width, 600);
            h.pump();
            let mut fresh = Harness::from_html(&html(g, r, c));
            fresh.set_viewport_size(width, 600);
            fresh.pump();
            for part in ["#g", "#r", "#q", "#c", "#d", "#e", "#a"] {
                let state = format!("{part} {g} | {r} | {c} at {width}");
                assert_eq!(rect(&h, part), rect(&fresh, part), "{state}");
                let offsets = |h: &Harness| {
                    let r = h.base().offset_rect(h.node(part)).unwrap();
                    (r.x, r.y, r.width, r.height)
                };
                assert_eq!(offsets(&h), offsets(&fresh), "{state}");
            }
        }
    }
}

fn scrolled(body: &str, x: f64, y: f64) -> Harness {
    let mut h = Harness::from_html(&page(body));
    let s = h.node("#s");
    h.base_mut().scroll_to(s, x, y, ScrollBehavior::Instant);
    h
}

#[test]
fn sticky_header_takes_its_borders_backgrounds_and_absolute_boxes_along() {
    let mut h = scrolled(
        "<style>th,td{border:4px solid blue}</style><div id=s style='height:100px;overflow:hidden'><table style='border-collapse:collapse'><thead id=h style='position:sticky;top:10px;background:red'><tr id=r><th><div></div><i id=a class=a></i></th></tr></thead><tbody><tr><td style='height:500px'></td></tr></tbody></table></div>",
        0.,
        12.,
    );
    assert_eq!(rect(&h, "#a").1, 10.);
    assert_eq!(rect(&h, "#a"), rect(&h, "#r"));
    assert_eq!(pixel(&mut h, 30, 20), RED);
    // Where the header was laid out
    assert_eq!(pixel(&mut h, 30, 2), WHITE);
    assert_eq!(pixel(&mut h, 30, 8), BLUE);
    assert_eq!(pixel(&mut h, 30, 40), BLUE);
}

#[test]
fn sticky_header_stacks_by_its_z_index() {
    let mut h = scrolled(
        "<div id=s style='height:100px;overflow:hidden'><table style='border-spacing:0'><thead style='position:sticky;top:0;z-index:2'><tr><th style='background:red'><div></div></th></tr></thead><tbody><tr><td style='height:500px;position:sticky;left:0;z-index:1;background:blue'></td></tr></tbody></table></div>",
        0.,
        100.,
    );
    assert_eq!(pixel(&mut h, 10, 10), RED);
}

#[test]
fn sticky_row_in_a_relative_group_and_relative_row_in_a_sticky_group() {
    let body = |group: &str, row: &str| {
        format!(
            "<div id=s style='height:100px;overflow:hidden'><table style='border-spacing:0'><tbody id=g style='{group}'><tr id=r style='{row}'><td id=c><div></div></td></tr><tr><td style='height:500px'></td></tr></tbody></table></div>"
        )
    };
    let h = scrolled(
        &body("position:relative;top:30px", "position:sticky;top:5px"),
        0.,
        100.,
    );
    assert_eq!(rect(&h, "#c"), (0., 5., 50., 20.));
    let h = scrolled(
        &body("position:relative;top:30px", "position:sticky;top:5px"),
        0.,
        10.,
    );
    assert_eq!(rect(&h, "#c"), (0., 20., 50., 20.));
    let h = scrolled(
        &body("position:sticky;bottom:5px", "position:relative;left:7px"),
        0.,
        0.,
    );
    assert_eq!(rect(&h, "#c").0, 7.);
}

/// Nested tables with a positioned group, row and cell at every level.
#[test]
fn nested_positioned_tables_are_laid_out_once_per_level() {
    let nested = |depth: usize| {
        let open = "<table style='border-spacing:0'><caption style='position:relative;top:1px'></caption><tbody style='position:relative;left:1px'><tr style='position:relative;top:1px'><td style='position:relative;left:1px'><i class=a></i>";
        let close = "</td></tr></tbody></table>";
        page(&format!(
            "{}<div id=x></div>{}",
            open.repeat(depth),
            close.repeat(depth)
        ))
    };
    let start = std::time::Instant::now();
    let h = Harness::from_html(&nested(25));
    println!("25 nested tables: {:?}", start.elapsed());
    assert_eq!(rect(&h, "#x"), (50., 25., 50., 20.));
    assert!(start.elapsed().as_secs() < 5);
}

#[test]
fn many_positioned_rows_take_linear_time() {
    let time = |count: usize| {
        let row = "<tr style='position:relative;top:1px'><td><div></div><i class=a></i></td></tr>";
        let html = page(&format!(
            "<table style='border-spacing:0'>{}</table>",
            row.repeat(count)
        ));
        let start = std::time::Instant::now();
        let mut h = Harness::from_html(&html);
        h.pump();
        start.elapsed()
    };
    let (small, large) = (time(5_000), time(20_000));
    println!("5,000 rows: {small:?}, 20,000 rows: {large:?}");
    assert!(large < small * 12);
}
