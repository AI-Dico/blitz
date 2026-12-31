//! Stacking contexts, containing blocks and sticky positions of table rows and row groups, which
//! have no box of their own. The expected values are Chrome's.

use blitz_dom::ScrollBehavior;
use blitz_test_harness::Harness;

const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const LIME: [u8; 3] = [0, 255, 0];

fn page(body: &str) -> Harness {
    Harness::from_html(&format!(
        "<!DOCTYPE html><style>html{{background:white}}body{{margin:0}}table{{border-spacing:0}}td{{padding:0;width:80px;height:40px}}i{{position:absolute;inset:0}}</style>{body}"
    ))
}

fn pixel(h: &mut Harness, x: usize, y: usize) -> [u8; 3] {
    let pixels = anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |scene| blitz_paint::paint_scene(scene, &mut h.base_mut(), 1., 200, 200, 0, 0),
        200,
        200,
    );
    pixels[(y * 200 + x) * 4..][..3].try_into().unwrap()
}

/// What is painted at a point has to be what is hit there.
#[track_caller]
fn assert_top(body: &str, points: &[(usize, usize, [u8; 3], &str)]) {
    // In a stacking context, in a static box, and in a scroll container; and in a table that is
    // positioned itself, which holds the lists then
    let positioned = body.replacen("<table>", "<table style='position:relative'>", 1);
    for body in [
        body.to_string(),
        format!("<div>{body}"),
        format!("<div style='position:relative'>{body}"),
        format!("<div style='overflow:auto'>{body}"),
        positioned,
    ] {
        let mut h = page(&body);
        for &(x, y, colour, target) in points {
            assert_eq!(pixel(&mut h, x, y), colour, "at {x},{y}: {body}");
            let hit = h.hit_node(x as f32, y as f32);
            assert_eq!(hit, h.node(target), "at {x},{y}: {body}");
        }
    }
}

/// `table` with `style` on its first row, and then on its first row group
fn on_row_and_group(style: &str, cells: &str, rest: &str) -> [String; 2] {
    ["tr", "tbody"].map(|part| {
        let of = |tag: &str| if tag == part { style } else { "" };
        format!(
            "<table><tbody style='{}'><tr style='{}'>{cells}</tr></tbody><tbody>{rest}</tbody></table>",
            of("tbody"),
            of("tr")
        )
    })
}

const CELL: &str = "<td id=c style='background:blue'>";

#[test]
fn an_absolute_box_is_above_the_cells_of_its_row() {
    for position in [
        "position:relative",
        "position:relative;z-index:0",
        "position:relative;z-index:1",
        "position:sticky;top:0",
        "position:sticky;top:0;z-index:2",
    ] {
        for second in ["", "position:relative"] {
            let cells = format!(
                "{CELL}<i id=i style='background:red;width:160px'></i></td><td id=d style='background:lime;{second}'></td>"
            );
            // Later in tree order, and on the same level if it is positioned
            let last = if second.is_empty() {
                (100, 10, RED, "#i")
            } else {
                (100, 10, LIME, "#d")
            };
            for body in on_row_and_group(position, &cells, "") {
                assert_top(&body, &[(10, 10, RED, "#i"), last]);
            }
        }
        for body in on_row_and_group(
            position,
            &format!("{CELL}<i id=i style='background:red;z-index:-1'></i></td>"),
            "",
        ) {
            if position.contains("z-index") || position.contains("sticky") {
                assert_top(&body, &[(10, 10, BLUE, "#c")]);
            }
        }
    }
}

#[test]
fn a_row_with_a_negative_z_index_keeps_its_content_in_order() {
    let cells = format!("{CELL}<i id=i style='background:red'></i></td>");
    for body in on_row_and_group("position:relative;z-index:-1", &cells, "") {
        assert_eq!(pixel(&mut page(&body), 10, 10), RED, "{body}");
        let on_white = format!("<div style='background:white'>{body}</div>");
        assert_eq!(pixel(&mut page(&on_white), 10, 10), [255; 3], "{body}");
    }
}

#[test]
fn a_row_with_a_z_index_contains_those_of_its_content() {
    let cells = format!("{CELL}<i id=i style='background:red;z-index:5;height:80px'></i></td>");
    let next = "<tr><td id=d style='position:relative;z-index:3;background:lime'></td></tr>";
    for body in on_row_and_group("position:relative;z-index:1", &cells, next) {
        assert_top(&body, &[(10, 10, RED, "#i"), (10, 50, LIME, "#d")]);
    }
    for body in on_row_and_group("position:relative", &cells, next) {
        assert_top(&body, &[(10, 10, RED, "#i"), (10, 50, RED, "#i")]);
    }
    // On the same level the later one is above.
    let cells = cells.replace("z-index:5;", "");
    let next_auto = next.replace("z-index:3;", "");
    for position in ["position:relative", "position:relative;z-index:0"] {
        for body in on_row_and_group(position, &cells, &next_auto) {
            assert_top(&body, &[(10, 10, RED, "#i"), (10, 50, LIME, "#d")]);
        }
    }
    // The outer stacking context counts.
    let body = format!(
        "<table><tbody style='position:relative;z-index:1'><tr style='position:relative;z-index:5'>{cells}</tr></tbody><tbody>{next}</tbody></table>"
    );
    assert_top(&body, &[(10, 10, RED, "#i"), (10, 50, LIME, "#d")]);
    let body = format!(
        "<table><tr style='position:relative;z-index:1'><td id=c style='background:blue;position:relative;z-index:2'><i id=i style='background:red'></i></td></tr></table>"
    );
    assert_top(&body, &[(10, 10, RED, "#i")]);
}

#[test]
fn content_of_any_stacking_level_is_above_its_static_cell() {
    for position in [
        "position:relative",
        "position:relative;z-index:1",
        "position:sticky;top:0",
    ] {
        for style in [
            "",
            "isolation:isolate",
            "opacity:0.999",
            "transform:translate(0)",
            "position:relative",
            "position:relative;z-index:1",
        ] {
            let cells = format!(
                "{CELL}<div id=i style='width:80px;height:40px;{style};background:red'></div></td>"
            );
            for body in on_row_and_group(position, &cells, "") {
                // `opacity` blends a little of the cell in.
                let mut h = page(&body);
                let [r, g, b] = pixel(&mut h, 10, 10);
                assert!(r > 250 && g < 5 && b < 5, "{body}");
                assert_eq!(h.hit_node(10., 10.), h.node("#i"), "{body}");
            }
        }
        let cells = format!(
            "{CELL}<div id=i style='width:80px;height:40px;position:relative;z-index:-1;background:red'></div></td>"
        );
        for body in on_row_and_group(position, &cells, "") {
            if position != "position:relative" {
                assert_top(&body, &[(10, 10, BLUE, "#c")]);
            }
        }
    }
}

/// CSS Grid 6.5: painting uses the order-modified document order.
#[test]
fn a_box_beside_items_does_not_undo_their_order() {
    for item in [
        "isolation:isolate",
        "position:relative",
        "position:relative;z-index:1",
        "z-index:1",
    ] {
        for display in ["grid", "flex"] {
            for (beside, contents) in [
                ("", ""),
                ("<i id=i style='inset:auto;width:1px;height:1px'></i>", ""),
                (
                    "<i id=i style='inset:auto;width:1px;height:1px'></i>",
                    "display:contents",
                ),
            ] {
                let item = format!("width:60px;height:60px;margin-right:-60px;{item}");
                let (open, close) = match contents {
                    "" => ("", ""),
                    _ => ("<u style='display:contents'>", "</u>"),
                };
                assert_top(
                    &format!(
                        "<style>b{{grid-area:1/1;{item}}}</style><div style='position:relative'><div style='display:{display};width:60px;height:60px'>{open}<b id=x style='order:1;background:red'></b>{close}<b id=y style='background:blue'></b>{beside}</div></div>"
                    ),
                    &[(30, 30, RED, "#x")],
                );
            }
        }
    }
}

fn rect(h: &Harness, selector: &str) -> [f64; 4] {
    let r = h.base().get_client_bounding_rect(h.node(selector)).unwrap();
    [r.x, r.y, r.width, r.height]
}

#[test]
fn the_containing_row_can_be_around_an_inner_table() {
    let small = "inset:auto;left:0;top:0;width:10px;height:10px";
    let inner = |style: &str| {
        format!("<table><tr><td><i id=i style='{small};{style}'></i></td></tr></table>")
    };
    let around = |table: &str| {
        format!("<div style='position:relative'><div style='height:40px'></div>{table}</div>")
    };
    for part in ["tr", "tbody"] {
        for (position, style) in [
            ("position:relative", ""),
            ("position:sticky;top:0", ""),
            ("transform:translate(0)", ""),
            ("transform:translate(0)", "position:fixed"),
        ] {
            let of = |tag: &str| if tag == part { position } else { "" };
            for depth in [1, 2] {
                let mut content = inner(style);
                for _ in 1..depth {
                    content = format!("<table><tr><td>{content}</td></tr></table>");
                }
                let h = page(&around(&format!(
                    "<table><tbody style='{}'><tr style='{}'><td>{content}</td></tr></tbody></table>",
                    of("tbody"),
                    of("tr")
                )));
                assert_eq!(
                    rect(&h, "#i"),
                    [0., 40., 10., 10.],
                    "{part} {position} {style} {depth}"
                );
            }
        }
    }
    // The nearest one counts.
    let spacer = "<p style='margin:0;height:5px'></p>";
    for table in [
        "<table><tr style='position:relative'>",
        "<table style='position:relative'><tr>",
    ] {
        let h = page(&around(&format!(
            "<table><tr style='position:relative'><td>{spacer}{table}<td><i id=i style='{small}'></i></td></tr></table></td></tr></table>"
        )));
        assert_eq!(rect(&h, "#i"), [0., 45., 10., 10.], "{table}");
    }
}

#[test]
fn relative_cells_and_spans_do_not_change_the_place_of_a_sticky_row() {
    let scrolled = |body: &str, x: f64, y: f64| {
        let mut h = page(body);
        let s = h.node("#s");
        h.base_mut().scroll_to(s, x, y, ScrollBehavior::Instant);
        h
    };
    let cell = "<td id=c style='position:relative;top:10px;height:20px'></td>";
    let in_scroller = |parts: &str| {
        format!(
            "<div id=s style='height:80px;overflow:auto'><table>{parts}<tr><td style='height:300px'></td></tr></table></div>"
        )
    };
    for (parts, row, cell) in [
        (
            format!("<tr id=r style='position:sticky;top:0'>{cell}</tr>"),
            0.,
            10.,
        ),
        (
            format!("<tbody id=r style='position:sticky;top:0'><tr>{cell}</tr></tbody>"),
            0.,
            10.,
        ),
        (
            format!(
                "<tbody id=r style='position:sticky;top:0'><tr style='position:relative;top:7px'>{cell}</tr></tbody>"
            ),
            0.,
            17.,
        ),
        (
            format!(
                "<tbody style='position:relative;top:7px'><tr id=r style='position:sticky;top:0'>{cell}</tr></tbody>"
            ),
            0.,
            10.,
        ),
    ] {
        let h = scrolled(&in_scroller(&parts), 0., 50.);
        assert_eq!(rect(&h, "#r"), [0., row, 80., 20.], "{parts}");
        assert_eq!(rect(&h, "#c"), [0., cell, 80., 20.], "{parts}");
    }
    let h = scrolled(
        "<div id=s style='width:100px;height:80px;overflow:auto'><table><tr id=r style='position:sticky;left:0'><td id=c style='position:relative;left:9px;height:20px'></td></tr><tr><td><p style='width:400px'></p></td></tr></table></div>",
        50.,
        0.,
    );
    // The row is as wide as the table, so it cannot move.
    assert_eq!((rect(&h, "#r")[0], rect(&h, "#c")[0]), (-50., -41.));
    // An absolute box in a relative row moves with the sticky group around it.
    let h = scrolled(
        &in_scroller(
            "<tbody id=r style='position:sticky;top:0'><tr style='position:relative;top:7px'><td id=c style='height:20px'><i id=i></i></td></tr></tbody>",
        ),
        0.,
        50.,
    );
    assert_eq!(rect(&h, "#r"), [0., 0., 80., 20.]);
    for selector in ["#c", "#i"] {
        assert_eq!(rect(&h, selector), [0., 7., 80., 20.], "{selector}");
    }
    // A cell that spans rows is not part of the height of its first one.
    let h = scrolled(
        "<div id=s style='height:80px;overflow:auto'><table><tr><td style='height:200px'></td><td></td></tr><tr id=r style='position:sticky;bottom:0'><td id=c rowspan=2 style='height:20px'></td><td id=d style='height:20px'></td></tr><tr><td style='height:30px'></td></tr></table></div>",
        0.,
        5.,
    );
    assert_eq!(rect(&h, "#r"), [0., 60., 160., 20.]);
    assert_eq!(rect(&h, "#c"), [0., 60., 80., 50.]);
}

#[test]
fn sticky_rows_in_other_directions_and_nested_tables() {
    let check = |body: &str, scroll: (f64, f64), expected: &[(&str, [f64; 4])]| {
        let mut h = page(body);
        let s = h.node("#s");
        h.base_mut()
            .scroll_to(s, scroll.0, scroll.1, ScrollBehavior::Instant);
        for &(selector, value) in expected {
            assert_eq!(rect(&h, selector), value, "{selector}: {body}");
        }
    };
    check(
        "<div id=s style='width:300px;height:80px;overflow:auto'><table dir=rtl><tr id=r style='position:sticky;top:0'><td id=c colspan=2 style='position:relative;top:10px;left:5px;height:20px'></td><td id=d style='position:relative;right:3px;height:20px'></td></tr><tr><td style='height:300px'></td><td></td><td></td></tr></table></div>",
        (0., 50.),
        &[
            ("#r", [0., 0., 240., 20.]),
            ("#c", [85., 10., 160., 20.]),
            ("#d", [-3., 0., 80., 20.]),
        ],
    );
    // Only with the `writing-mode` feature of blitz-dom
    let h = page(
        "<div id=x style='writing-mode:vertical-lr;width:9px;height:50px'><p id=y style='margin:0;width:5px'></p></div>",
    );
    let is_vertical = rect(&h, "#y")[3] == 50.;
    for (mode, x) in [("vertical-rl", 60.), ("vertical-lr", 0.)] {
        if !is_vertical {
            continue;
        }
        check(
            &format!(
                "<div id=s style='width:80px;height:100px;overflow:auto;writing-mode:{mode}'><table><tr id=r style='position:sticky;left:0;right:0'><td id=c style='position:relative;left:10px;top:4px;width:auto;height:auto'><div style='width:20px;height:40px'></div></td></tr><tr><td style='width:auto;height:auto'><div style='width:300px;height:40px'></div></td></tr></table></div>"
            ),
            (if x == 0. { 50. } else { -50. }, 0.),
            &[("#r", [x, 0., 20., 40.]), ("#c", [x + 10., 4., 20., 40.])],
        );
    }
    let corner = "<i id=i style='inset:auto;left:0;top:0;width:10px;height:10px'></i>";
    let nested = |group: &str, row: &str, inner: &str| {
        format!(
            "<div id=s style='height:80px;overflow:auto'><table><tbody style='{group}'><tr style='{row}'><td><p style='margin:0;height:5px'></p><table><tr id=r style='{inner}'><td style='height:20px'>{corner}</td></tr><tr><td style='height:20px'></td></tr></table></td></tr></tbody><tr><td style='height:300px'></td></tr></table></div>"
        )
    };
    // The box moves with the outer row, which contains it,
    check(
        &nested("", "position:sticky;top:0", ""),
        (0., 50.),
        &[("#r", [0., 5., 80., 20.]), ("#i", [0., 0., 10., 10.])],
    );
    // and with the inner one if that does, up to the end of the inner table.
    check(
        &nested("position:sticky;top:4px", "", "position:sticky;top:30px"),
        (0., 50.),
        &[("#r", [0., 29., 80., 20.]), ("#i", [0., 29., 10., 10.])],
    );
}

#[test]
fn many_sticky_rows_with_absolute_boxes_take_linear_time() {
    let row = "<tr style='position:sticky;top:0'><td style='height:20px'><i></i></td></tr>";
    let stray = "<u style='display:table-row;position:sticky;top:0'><s style='display:table-cell;height:20px'><i></i></s></u>";
    for (open, row, close) in [("<table>", row, "</table>"), ("<div>", stray, "</div>")] {
        let time = |count: usize| {
            let start = std::time::Instant::now();
            let mut h = page(&format!("{open}{}{close}", row.repeat(count)));
            h.set_viewport_size(700, 500);
            h.pump();
            start.elapsed()
        };
        let (small, large) = (time(2_500), time(10_000));
        println!("{open}: 2,500 sticky rows {small:?}, 10,000 {large:?}");
        assert!(large < small * 8, "{open}: {small:?}, {large:?}");
    }
}

/// Styles are changed and removed again; each state has to look like a fresh document.
#[test]
fn stacking_changes_match_a_fresh_document() {
    use blitz_dom::{QualName, local_name, ns};
    let html = |g: &str, r: &str, c: &str, i: &str| {
        format!(
            "<table><tbody id=g style='{g}'><tr id=r style='{r}'><td id=c style='background:blue;{c}'><i id=i style='background:red;width:120px;height:60px;{i}'></i></td><td id=d style='background:lime'></td></tr><tr><td style='background:yellow;position:relative'></td></tr></tbody><tbody><tr><td style='background:cyan;position:relative;z-index:1;top:-20px'></td></tr></tbody></table>"
        )
    };
    let states = [
        ("", "", "", ""),
        ("position:relative", "", "", ""),
        ("position:relative;z-index:2", "", "", "z-index:3"),
        (
            "position:relative;z-index:2",
            "position:relative;z-index:-1",
            "",
            "z-index:3",
        ),
        (
            "position:sticky;top:0",
            "position:relative",
            "",
            "z-index:-1",
        ),
        ("", "position:relative;z-index:-1", "position:relative", ""),
        ("", "position:relative", "opacity:0.5", "z-index:2"),
        ("", "", "position:relative;z-index:0", "z-index:-1"),
        ("", "", "", ""),
    ];
    let mut h = page(&html("", "", "", ""));
    for (g, r, c, i) in states {
        for (part, style) in [
            ("#g", g.to_string()),
            ("#r", r.to_string()),
            ("#c", format!("background:blue;{c}")),
            ("#i", format!("background:red;width:120px;height:60px;{i}")),
        ] {
            let id = h.node(part);
            let name = QualName::new(None, ns!(), local_name!("style"));
            h.base_mut().mutate().set_attribute(id, name, &style);
        }
        h.pump();
        let mut fresh = page(&html(g, r, c, i));
        for x in (5..200).step_by(30) {
            for y in (5..130).step_by(10) {
                let state = format!("{x},{y}: {g} | {r} | {c} | {i}");
                let hit = |h: &Harness| h.hit(x as f32, y as f32).map(|hit| hit.node_id);
                assert_eq!(hit(&h), hit(&fresh), "{state}");
            }
        }
        let paint = |h: &mut Harness| {
            [
                (10, 10),
                (100, 10),
                (100, 50),
                (10, 50),
                (10, 70),
                (10, 110),
            ]
            .map(|(x, y)| pixel(h, x, y))
        };
        assert_eq!(paint(&mut h), paint(&mut fresh), "{g} | {r} | {c} | {i}");
    }
}
