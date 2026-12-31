//! Inserting, removing and moving table parts has to end in the layout of a document parsed from
//! the resulting markup, with anonymous table boxes too.

use blitz_dom::{NodeId, QualName, local_name, ns};
use blitz_test_harness::Harness;

fn page(body: &str) -> String {
    document(&format!("<div id=root>{body}</div>"))
}

fn document(root: &str) -> String {
    format!(
        "<!DOCTYPE html><style>html{{background:white}}body{{margin:0;font:10px/10px sans-serif}}td,th,i{{padding:0}}b{{display:inline-block;width:20px;height:10px;background:red}}.cell{{display:table-cell}}.row{{display:table-row}}.group{{display:table-row-group}}.caption{{display:table-caption}}.col{{display:table-column;width:70px}}</style>{root}"
    )
}

/// The serializer closes empty elements like XML, which HTML takes for start tags.
fn as_html(markup: &str) -> String {
    let mut out = String::new();
    for tag in markup.split_inclusive('>') {
        match tag.strip_suffix(" />") {
            Some(start) if !tag.contains("<col ") => {
                let name = start.rsplit('<').next().unwrap();
                let name = name.split(' ').next().unwrap();
                out.push_str(&format!("{start}></{name}>"));
            }
            _ => out.push_str(tag),
        }
    }
    out
}

fn paint(h: &mut Harness) -> Vec<u8> {
    anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
        |scene| blitz_paint::paint_scene(scene, &mut h.base_mut(), 1., 300, 200, 0, 0),
        300,
        200,
    )
}

fn boxes(h: &Harness) -> Vec<(f64, f64, f64, f64)> {
    let rect = |id: NodeId| h.base().get_client_bounding_rect(id).unwrap();
    let ids = h.query_all("#root *");
    let rects = ids.into_iter().map(rect);
    rects.map(|r| (r.x, r.y, r.width, r.height)).collect()
}

fn assert_like_fresh(h: &mut Harness, what: &str) {
    let markup = {
        let base = h.base();
        as_html(&base.get_node(h.node("#root")).unwrap().outer_html())
    };
    let mut fresh = Harness::from_html(&document(&markup));
    assert_eq!(boxes(h), boxes(&fresh), "{what}\n{markup}");
    assert!(
        paint(h) == paint(&mut fresh),
        "{what}: painted differently\n{markup}"
    );
}

/// Remove every element below `#root` once, and put it back in its place.
fn remove_and_reinsert_each(body: &str) {
    let count = Harness::from_html(&page(body)).query_all("#root *").len();
    for index in 0..count {
        let mut h = Harness::from_html(&page(body));
        let id = h.query_all("#root *")[index];
        let (parent, next) = {
            let base = h.base();
            let node = base.get_node(id).unwrap();
            let parent = base.get_node(node.parent.unwrap()).unwrap();
            let place = parent.children.iter().position(|&c| c == id).unwrap();
            (parent.id, parent.children.get(place + 1).copied())
        };
        h.base_mut().mutate().remove_node(id);
        h.pump();
        assert_like_fresh(&mut h, &format!("removed {index}"));
        match next {
            Some(next) => h.base_mut().mutate().insert_nodes_before(next, &[id]),
            None => h.base_mut().mutate().append_children(parent, &[id]),
        }
        h.pump();
        assert_like_fresh(&mut h, &format!("reinserted {index}"));
        // The same change in one step with a style change of the parent.
        h.base_mut().mutate().set_attribute(
            parent,
            QualName::new(None, ns!(), local_name!("title")),
            "x",
        );
        h.base_mut().mutate().remove_node(id);
        h.pump();
        assert_like_fresh(&mut h, &format!("removed {index} again"));
    }
}

#[test]
fn parts_of_real_tables() {
    for style in [
        "border-spacing:3px",
        "border-collapse:collapse",
        "table-layout:fixed;width:150px",
    ] {
        remove_and_reinsert_each(&format!(
            "<table style='{style}'><caption>top</caption><caption style='caption-side:bottom'>bottom</caption><colgroup><col style='width:50px'><col></colgroup><thead><tr><th style='border:2px solid'><b>m</b></th><th><b>m</b></th></tr></thead><tbody style='background:blue'><tr><td colspan=2><b>m</b></td></tr><tr><td rowspan=2><b>m</b></td><td><b>m</b></td></tr><tr><td><b>m</b></td></tr></tbody><tfoot><tr><td><b>m</b></td></tr></tfoot></table>"
        ));
    }
}

#[test]
fn parts_with_anonymous_cells() {
    remove_and_reinsert_each(
        "<div style='display:table'><b>m</b><div class=row><b>m</b><span class=cell><b>m</b></span></div><b>m</b><b>m</b><div class=group><b>m</b><div class=row><b>m</b></div></div><div class=caption><b>m</b></div></div>",
    );
}

#[test]
fn parts_outside_of_a_table() {
    for (open, close) in [("<div>", "</div>"), ("<span>", "</span>")] {
        remove_and_reinsert_each(&format!(
            "{open}<span class=cell><b>m</b></span><u>x</u><span class=cell><b>m</b></span>{close}{open}<span class=group><span class=cell><b>m</b></span></span><u>x</u><span class=row><b>m</b></span><span class=cell><b>m</b></span>{close}"
        ));
    }
    remove_and_reinsert_each(
        "<table style='display:block'><caption>caption</caption><tbody><tr><th><b>m</b></th></tr><tr><td><b>m</b></td></tr></tbody></table><div><div class=col>x</div><div style='height:20px;background:red'></div></div>",
    );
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

#[test]
fn style_changes_around_anonymous_tables() {
    let body = "<div id=p style=''><span id=r class=row style=''><span id=c class=cell style=''><b>m</b><s class=cell>x</s></span></span> <span id=d class=cell style=''><b>m</b></span><em id=a style='position:absolute;width:3px;height:3px;background:blue'></em> <span id=e class=cell style=''><b>m</b></span></div>";
    for tag in ["div", "span"] {
        let body = body
            .replacen("div", tag, 1)
            .replace("</div>", &format!("</{tag}>"));
        let mut h = Harness::from_html(&page(&body));
        for (part, styles) in [
            (
                "#p",
                [
                    "font-size:20px",
                    "border-spacing:9px",
                    "display:flex",
                    "display:table",
                    "display:contents",
                    "",
                ],
            ),
            (
                "#r",
                [
                    "display:block",
                    "position:relative;left:5px",
                    "position:sticky;top:0",
                    "visibility:hidden",
                    "display:table-caption",
                    "",
                ],
            ),
            (
                "#c",
                [
                    "display:inline",
                    "width:80px",
                    "height:50px",
                    "display:none",
                    "position:relative;top:5px",
                    "",
                ],
            ),
            (
                "#d",
                [
                    "display:block",
                    "display:table-row",
                    "float:left",
                    "display:none",
                    "position:absolute",
                    "",
                ],
            ),
        ] {
            for style in styles {
                set_style(&mut h, part, style);
                assert_like_fresh(&mut h, &format!("{tag} {part} {style}"));
            }
        }
    }
}

#[test]
fn parts_outside_of_a_table_share_one() {
    let rect = |h: &Harness, selector: &str| h.layout_rect(selector);
    for tag in ["div", "span"] {
        let h = Harness::from_html(&page(&format!(
            "<{tag}><span id=x class=cell><b>m</b></span> <!-- --> <span id=y class=cell style='height:30px'><b>m</b></span></{tag}>"
        )));
        assert_eq!(rect(&h, "#y").x, 20., "{tag}");
        assert_eq!(rect(&h, "#x").height, 30., "{tag}");
        // Text ends the table.
        let h = Harness::from_html(&page(&format!(
            "<{tag}><span id=x class=cell><b>m</b></span>t<span id=y class=cell style='height:30px'><b>m</b></span></{tag}>"
        )));
        assert!(rect(&h, "#x").height < 30., "{tag}");
    }
    // Boxes that are not in the flow do not.
    for between in ["display:none", "position:absolute"] {
        let h = Harness::from_html(&page(&format!(
            "<div><span id=x class=cell><b>m</b></span><em style='{between}'>t</em><span id=y class=cell><b>m</b></span></div>"
        )));
        assert_eq!((rect(&h, "#y").x, rect(&h, "#y").y), (20., 0.), "{between}");
    }
    // A row group in another one is in a cell of it.
    let h = Harness::from_html(&page(
        "<div class=group><div class=group><i id=x class=cell><b>m</b></i><i id=y class=cell><b>m</b></i></div><i id=z class=cell><b>m</b></i></div>",
    ));
    assert_eq!((rect(&h, "#y").x, rect(&h, "#z").x), (20., 40.));
    assert_eq!(rect(&h, "#x").y, rect(&h, "#z").y);
}

#[test]
fn rows_of_anonymous_tables_move_and_contain() {
    let html = |row: &str| {
        page(&format!(
            "<div><div style='height:30px'></div><div id=r class=row style='{row}'><i id=x class=cell><b>m</b><em id=a style='position:absolute;top:0;left:0'>a</em></i></div><div class=row><i class=cell style='height:300px'></i></div></div>"
        ))
    };
    let mut h = Harness::from_html(&html(""));
    let y = |h: &Harness, selector: &str| {
        let id = h.node(selector);
        h.base().get_client_bounding_rect(id).unwrap().y
    };
    assert_eq!((y(&h, "#x"), y(&h, "#a")), (30., 0.));
    for (row, x, a) in [
        ("transform:translate(0)", 30., 30.),
        ("", 30., 0.),
        ("position:relative;top:7px", 37., 37.),
        ("position:sticky;top:0", 30., 30.),
    ] {
        set_style(&mut h, "#r", row);
        for h in [&h, &Harness::from_html(&html(row))] {
            assert_eq!((y(h, "#x"), y(h, "#a"), y(h, "#r")), (x, a, x), "{row}");
        }
    }
    h.set_viewport_size(200, 100);
    for (scroll, row) in [(130., 0.), (335., -5.)] {
        h.base_mut()
            .set_viewport_scroll(blitz_dom::Point { x: 0., y: scroll });
        assert_eq!((y(&h, "#x"), y(&h, "#a"), y(&h, "#r")), (row, row, row));
    }
}

/// <https://drafts.csswg.org/css-tables-3/#row-layout>. The numbers are Chrome's.
#[test]
fn scroll_containers_with_a_percentage_height_do_not_grow_the_row() {
    let html = |table: &str, cell: &str, child: &str| {
        page(&format!(
            "<table style='border-spacing:0;{table}'><tr><td id=c style='{cell}'><div id=s style='width:50px;height:100%;{child}'><div style='height:200px'></div></div></td></tr></table>"
        ))
    };
    let auto = "overflow-y:auto;";
    let cases = [
        ("", "", auto, 200.),
        ("", "height:60px", auto, 60.),
        ("height:70px", "", auto, 70.),
        ("height:100%", "", "overflow-y:scroll;min-height:90px;", 90.),
        ("height:70px", "", "", 200.),
        ("height:70px", "", "overflow:clip;", 200.),
        ("", "height:60px", auto, 60.),
        ("", "", auto, 200.),
    ];
    let mut h = Harness::from_html(&html("", "", auto));
    for (table, cell, child, height) in cases {
        set_style(&mut h, "table", &format!("border-spacing:0;{table}"));
        set_style(&mut h, "#c", cell);
        set_style(&mut h, "#s", &format!("width:50px;height:100%;{child}"));
        let fresh = Harness::from_html(&html(table, cell, child));
        for h in [&h, &fresh] {
            assert_eq!(
                h.layout_rect("#c").height,
                height,
                "{table} | {cell} | {child}"
            );
            assert_eq!(
                h.layout_rect("#s").height,
                height,
                "{table} | {cell} | {child}"
            );
        }
    }
}

#[test]
fn a_percentage_height_does_not_reach_a_cell_past_its_child() {
    let h = Harness::from_html(
        "<table style='border-spacing:0'><td style='height:100px;padding:0'><div id=a style='height:100%'><p id=x style='height:100%;margin:0'></p></div><div><p id=y style='height:100%;margin:0'></p></div></td></table>",
    );
    assert_eq!(h.layout_rect("#x").height, 100.);
    assert_eq!(h.layout_rect("#y").height, 0.);
}

#[test]
fn nested_anonymous_tables_and_many_parts_take_linear_time() {
    let nested = |open: &str, close: &str, depth: usize| {
        let html = page(&format!(
            "{}<b id=x>m</b>{}",
            open.repeat(depth),
            close.repeat(depth)
        ));
        let start = std::time::Instant::now();
        let h = Harness::from_html(&html);
        assert_eq!(h.layout_rect("#x").width, 20.);
        start.elapsed()
    };
    for (open, close) in [
        ("<div class=cell>", "</div>"),
        ("<span>x<span class=cell>", "</span></span>"),
        ("<div class=row><div class=group>", "</div></div>"),
        (
            "<div class=cell style='height:50px'><div style='height:100%;overflow:auto'>",
            "</div></div>",
        ),
    ] {
        let time = nested(open, close, 25);
        println!("25 x {open}: {time:?}");
        assert!(time.as_secs() < 5, "{open}: {time:?}");
    }
    for (open, part, close) in [
        (
            "<div>",
            "<div class=row><i class=cell>m</i></div> ",
            "</div>",
        ),
        (
            "<span>",
            "<span class=row><i class=cell>m</i></span> ",
            "</span>",
        ),
        ("<span>", "<span class=cell>m</span>t ", "</span>"),
    ] {
        let time = |count: usize| {
            let html = page(&format!("{open}{}{close}", part.repeat(count)));
            let start = std::time::Instant::now();
            let mut h = Harness::from_html(&html);
            set_style(&mut h, "#root", "color:red");
            start.elapsed()
        };
        let (small, large) = (time(5_000), time(20_000));
        println!("{open}{part}: 5,000 {small:?}, 20,000 {large:?}");
        assert!(large < small * 12, "{open}{part}: {small:?}, {large:?}");
    }
}

#[test]
fn caption_side_and_collapsed_border_colour() {
    let mut h = Harness::from_html(&page(
        "<table style='border-collapse:collapse'><caption id=cap style='caption-side:top'>caption</caption><tr style='will-change:transform'><td id=t style='border:3px solid red'><b>m</b></td><td style='border:3px solid black'><b>m</b></td></tr></table>",
    ));
    for (part, style) in [
        ("#cap", "caption-side:bottom"),
        ("#t", "border:3px solid green"),
        ("#cap", "caption-side:top"),
        ("#t", "border:5px solid blue"),
    ] {
        let before = paint(&mut h);
        set_style(&mut h, part, style);
        assert!(paint(&mut h) != before, "{part} {style}");
        assert_like_fresh(&mut h, &format!("{part} {style}"));
    }
}
