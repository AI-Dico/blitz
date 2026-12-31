//! An inline box with a block-level box in it is split (CSS 2.1 §9.2.1.1): its content before and
//! after the block is in lines of the block container around it. Its start edge is only on the
//! first of these parts, its end edge on the last one, and nothing of it is around the block.

use anyrender::render_to_buffer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::{QualName, ScrollBehavior, local_name, ns};
use blitz_paint::paint_scene;
use blitz_test_harness::{Harness, HarnessOptions};
use std::time::Instant;

const STYLE: &str = "<!DOCTYPE html><style>
    body { margin: 0; font: 10px/20px monospace; }
    i { display: inline-block; width: 20px; height: 10px; }
    main { width: 200px; }
    section { height: 30px; }
    </style>";

fn load(content: &str) -> Harness {
    Harness::from_html(&format!("{STYLE}{content}"))
}

/// The left, top, width and height of the border box.
fn rect(harness: &Harness, selector: &str) -> [f64; 4] {
    let id = harness.node(selector);
    let rect = harness.base().get_client_bounding_rect(id).unwrap();
    [rect.x, rect.y, rect.width, rect.height]
}

fn height(harness: &Harness, selector: &str) -> f64 {
    rect(harness, selector)[3]
}

fn boxes(harness: &Harness) -> Vec<Vec<[f64; 4]>> {
    let ids = harness.query_all("body *:not(style)");
    let doc = harness.base();
    ids.into_iter()
        .map(|id| {
            let rects = doc.node_client_rects(id);
            rects
                .iter()
                .map(|r| [r.x, r.y, r.width, r.height])
                .collect()
        })
        .collect()
}

fn set_attr(harness: &mut Harness, selector: &str, value: &str) {
    let id = harness.node(selector);
    let name = QualName::new(None, ns!(), local_name!("style"));
    harness.base_mut().mutate().set_attribute(id, name, value);
    harness.pump();
}

#[test]
fn edges_are_on_the_first_and_last_part() {
    let harness = load(
        "<main id=m><span style='margin: 50px 3px 50px 4px; border: 2px solid; padding: 30px 10px; width: 1px;
            height: 1px; overflow: hidden; clear: both; justify-items: center'><i id=a></i><section id=b></section
            ><i id=c></i><section></section><i id=d></i></span></main>
        <main id=n dir=rtl><span style='margin-right: 4px; padding: 0 10px'><i id=e></i><section></section
            ><i id=f></i></span></main>",
    );
    assert_eq!(rect(&harness, "#a")[0], 16.0);
    assert_eq!(rect(&harness, "#b"), [0.0, 20.0, 200.0, 30.0]);
    assert_eq!(rect(&harness, "#c")[0], 0.0);
    assert_eq!(rect(&harness, "#d")[0], 0.0);
    assert_eq!(height(&harness, "#m"), 120.0);
    assert_eq!(rect(&harness, "#e")[0], 200.0 - 14.0 - 20.0);
    assert_eq!(rect(&harness, "#f")[0], 180.0);
}

#[test]
fn an_edge_without_content_makes_a_line() {
    for (style, before, after) in [
        ("", 0.0, 0.0),
        ("padding: 10px 0", 0.0, 0.0),
        ("padding-left: 1px", 20.0, 0.0),
        ("padding-right: 1px", 0.0, 20.0),
        ("border: 1px solid", 20.0, 20.0),
        ("padding-left: 1px; direction: rtl", 0.0, 20.0),
    ] {
        let page = format!(
            "<main id=m><span id=s style='{style}'> <section id=a></section> <section id=b></section> </span></main>"
        );
        let harness = load(&page);
        assert_eq!(rect(&harness, "#a")[1], before, "{style}");
        assert_eq!(rect(&harness, "#b")[1], before + 30.0, "{style}");
        assert_eq!(height(&harness, "#m"), before + 60.0 + after, "{style}");

        let mut changed = load(&page.replace(style, ""));
        set_attr(&mut changed, "#s", style);
        assert_eq!(boxes(&changed), boxes(&harness), "{style}");
        set_attr(&mut changed, "#s", "");
        assert_eq!(height(&changed, "#m"), 60.0, "{style}");
    }
}

#[test]
fn nested_boxes_start_and_end_on_the_same_line() {
    let harness = load(
        "<main id=m><span style='padding: 0 10px'><b style='padding: 0 5px'><section id=a></section></b></span></main>
        <main id=n><span style='padding: 0 10px'><b style='padding: 0 5px'><i id=b></i><section></section
            ></b></span></main>
        <main id=o><span style='padding: 0 10px'><i></i><b style='padding: 0 5px'><i id=c></i><section></section
            ></b></span></main>",
    );
    assert_eq!(rect(&harness, "#a")[1], 20.0);
    assert_eq!(height(&harness, "#m"), 70.0);
    assert_eq!(rect(&harness, "#b")[0], 15.0);
    assert_eq!(height(&harness, "#n"), 70.0);
    // The outer box does not start on the line of the inner one again
    assert_eq!(rect(&harness, "#c")[0], 5.0);
}

#[test]
fn it_is_no_containing_block() {
    let harness = load(
        "<main style='height: 200px; justify-items: right'><span style='padding: 7px 0'><section id=a
            style='height: 50%'></section></span></main>
        <main style='height: 200px'><b><span><section id=b style='height: 25%'></section></span></b></main>
        <main><span><section id=c style='height: 50%; min-height: 7px'></section></span></main>",
    );
    assert_eq!(rect(&harness, "#a"), [0.0, 0.0, 200.0, 100.0]);
    assert_eq!(height(&harness, "#b"), 50.0);
    assert_eq!(height(&harness, "#c"), 7.0);

    let page = |height: &str| {
        format!(
            "<div style='display: flex; flex-direction: column'><main style='height: {height}'><b><span><section id=a
            style='height: 50%'>x</section></span></b></main></div>"
        )
    };
    let mut harness = load(&page("200px"));
    for (height, expected) in [("100px", 50.0), ("auto", 20.0), ("60px", 30.0)] {
        set_attr(&mut harness, "main", &format!("height: {height}"));
        assert_eq!(rect(&harness, "#a")[3], expected, "{height}");
        assert_eq!(boxes(&harness), boxes(&load(&page(height))), "{height}");
    }

    // Also when it is only measured, here for the baseline
    let page = |height: &str| {
        format!(
            "<div style='display: flex; align-items: baseline'><main style='height: {height}'><span><section style='height:
            50%'></section><i></i></span></main><p style='margin: 0'><i id=i></i></p></div>"
        )
    };
    let mut harness = load(&page("200px"));
    assert_eq!(rect(&harness, "#i")[1], 103.0);
    set_attr(&mut harness, "main", "height: 100px");
    assert_eq!(rect(&harness, "#i")[1], 53.0);
}

#[test]
fn block_properties_do_not_apply() {
    let harness = load(
        "<main style='overflow: hidden'><u style='float: left; width: 20px; height: 40px'></u><span style='clear: both'
        ><section id=a></section></span></main>",
    );
    assert_eq!(rect(&harness, "#a")[1], 0.0);

    let harness = load(
        "<main><span id=s style='overflow: hidden'><section><p id=p style='margin: 0; width: 300px; height: 50px'
        ></p></section></span></main>",
    );
    assert_eq!(harness.hit_node(250.0, 45.0), harness.node("#p"));
    assert!(
        !harness
            .base()
            .get_node(harness.node("#s"))
            .unwrap()
            .is_scroll_container()
    );
}

/// The pixels of a page in a window of 320 x 100.
fn render(content: &str) -> Vec<u8> {
    let mut harness = load(content);
    render_to_buffer::<VelloCpuImageRenderer, _>(
        |scene| paint_scene(scene, &mut harness.base_mut(), 1.0, 320, 100, 0, 0),
        320,
        100,
    )
}

#[test]
fn borders_are_not_beside_the_block() {
    let image = render(
        "<main><span style='border: 4px solid red'><i></i><section></section><i></i></span></main>",
    );
    let is_red = |x: usize, y: usize| image[(y * 320 + x) * 4..][..3] == [255, 0, 0];
    // The sides of the first part and of the last one
    assert_eq!([is_red(2, 10), is_red(22, 10)], [true, false]);
    assert_eq!([is_red(2, 60), is_red(22, 60)], [false, true]);
    assert!((20..50).all(|y| (0..320).all(|x| !is_red(x, y) || !(26..44).contains(&y))));
}

#[test]
fn an_outline_is_around_the_parts_on_lines() {
    // From 10px on there are lines of 20px, and a block of 30px in the first page
    for (content, rows) in [
        ("<i></i><section></section><i></i>", [20, 70]),
        ("<i></i><br><i></i>", [20, 40]),
    ] {
        let image = render(&format!(
            "<main style='padding: 10px'><span style='outline: 2px solid red'>{content}</span></main>"
        ));
        for y in 0..100 {
            let row = image[y * 320 * 4..][..320 * 4].chunks(4);
            let mut reds = (row.enumerate()).filter(|(_, pixel)| pixel[..3] == [255, 0, 0]);
            let ends = reds
                .next()
                .map(|first| (first.0, reds.last().unwrap_or(first).0));
            if rows.contains(&y) {
                assert_eq!(ends, Some((8, 31)), "{content} {y}");
            } else if y == 45 && rows[1] == 70 {
                assert_eq!(ends, None, "{content}");
            }
        }
    }
}

#[test]
fn radii_at_the_open_sides_do_not_count() {
    // The part is 40px wide and more than 60px high, so its two radii of 30px fit
    let image = render(
        "<main style='line-height: 100px; font-size: 40px'><span style='border: 10px solid red; border-radius: 30px'><i
        style='width: 30px'></i><section></section><i></i></span></main>",
    );
    let reds = |y: usize| {
        (0..40)
            .filter(|x| image[(y * 320 + x) * 4..][..3] == [255, 0, 0])
            .count()
    };
    let top = (0..100).find(|y| reds(*y) > 0).unwrap();
    // An arc with half that radius would be longer in this row
    assert!(reds(top) < 20, "{}", reds(top));
}

#[test]
fn an_overflow_does_not_clip() {
    let render = |overflow: &str| {
        render(&format!(
            "<main><span style='overflow: {overflow}'><section><p style='margin: 0; width: 300px; height: 50px;
            background: red'></p></section></span></main>"
        ))
    };
    let visible = render("visible");
    let pixel = (40 * 320 + 250) * 4;
    assert_eq!(visible[pixel..pixel + 3], [255, 0, 0]);
    assert!(render("hidden") == visible);
}

#[test]
fn an_overflow_does_not_scroll() {
    let mut harness = load(
        "<main style='height: 50px; overflow: hidden'><span style='overflow: hidden'><section id=a style='position: sticky;
        top: 0'></section><section style='height: 200px'><p style='height: 900px'></p></section></span></main>",
    );
    for (selector, y) in [("span", 0.0), ("main", 40.0)] {
        let id = harness.node(selector);
        let mut doc = harness.base_mut();
        doc.scroll_to(id, 0.0, 40.0, ScrollBehavior::Instant);
        assert_eq!(doc.get_node(id).unwrap().scroll_offset().y, y, "{selector}");
    }
    harness.pump();
    assert_eq!(rect(&harness, "#a")[1], 0.0);
}

#[test]
fn alignment_is_that_of_the_block_container() {
    let page = |align: &str| {
        format!(
            "<main style='text-align: {align}'><span style='text-align: left'><i id=a></i><section></section><b><section
            ></section><i id=b></i></b></span></main>"
        )
    };
    let mut harness = load(&page("left"));
    for (align, x) in [("right", 180.0), ("center", 90.0), ("left", 0.0)] {
        set_attr(&mut harness, "main", &format!("text-align: {align}"));
        assert_eq!(rect(&harness, "#a")[0], x, "{align}");
        assert_eq!(rect(&harness, "#b")[0], x, "{align}");
        assert_eq!(boxes(&harness), boxes(&load(&page(align))), "{align}");
    }
}

#[test]
fn blocks_are_only_added_for_an_edge() {
    for (style, count) in [("", 0), ("padding: 5px 0", 0), ("padding-left: 1px", 1)] {
        let harness = load(&format!(
            "<span id=s style='{style}'><section></section></span>"
        ));
        let doc = harness.base();
        let blocks = &doc.get_node(harness.node("#s")).unwrap().anonymous_blocks;
        assert_eq!(blocks.len(), count, "{style}");
    }
}

#[test]
fn a_new_width_gives_the_layout_of_a_fresh_page() {
    let page = "<style>main { width: auto } @media (width < 300px) { span { padding: 0 20px } }</style>
        <main><span style='margin-left: 10%'><i></i> <i></i> <i></i> <i></i><section></section><b style='padding: 0 5%'
        ><section></section><i></i> <i></i> <i></i></b></span></main>";
    let sized = |width: u32| {
        let options = HarnessOptions {
            width,
            height: 600,
            ..Default::default()
        };
        Harness::from_html_with(&format!("{STYLE}{page}"), options)
    };
    let mut harness = sized(800);
    for width in [250, 60, 400, 90, 800] {
        harness.set_viewport_size(width, 600);
        assert_eq!(boxes(&harness), boxes(&sized(width)), "{width}");
    }
}

#[test]
fn margins_collapse_unless_an_edge_is_between() {
    let page = |style: &str| {
        load(&format!(
            "<main style='margin: 10px 0'></main><span style='{style}'><section id=a style='margin: 10px 0'></section></span
            ><section id=b style='margin-top: 10px'></section>"
        ))
    };
    let harness = page("padding: 5px 0");
    assert_eq!(rect(&harness, "#a")[1], 10.0);
    assert_eq!(rect(&harness, "#b")[1], 50.0);
    let harness = page("padding: 0 5px");
    assert_eq!(rect(&harness, "#a")[1], 40.0);
    assert_eq!(rect(&harness, "#b")[1], 110.0);
}

#[test]
fn a_relative_position_moves_the_blocks_too() {
    let harness = load(
        "<main id=m><span style='position: relative; left: 20px; top: 3px; padding: 0 10px'><i id=a></i><section id=b
            ></section></span></main>",
    );
    assert_eq!(rect(&harness, "#a")[0], 30.0);
    assert_eq!(rect(&harness, "#b")[..2], [20.0, 23.0]);
    assert_eq!(height(&harness, "#m"), 70.0);
}

#[test]
fn lines_have_the_strut_of_the_block_container() {
    let page = |main: &str| {
        format!(
            "<main id=m style='{main}'><span style='line-height: 20px; vertical-align: top'><i></i><section></section><i
            ></i></span></main>"
        )
    };
    let mut harness = load(&page("line-height: 60px"));
    assert_eq!(height(&harness, "#m"), 150.0);
    set_attr(&mut harness, "#m", "line-height: 40px");
    assert_eq!(height(&harness, "#m"), 110.0);
    assert_eq!(boxes(&harness), boxes(&load(&page("line-height: 40px"))));
}

#[test]
fn padding_of_parts_takes_events() {
    let harness = load(
        "<main><span id=s style='padding: 0 10px'><i id=a></i><section id=b></section><i></i></span></main>",
    );
    assert_eq!(harness.hit_node(5.0, 12.0), harness.node("#s"));
    assert_eq!(harness.hit_node(100.0, 40.0), harness.node("#b"));
    assert_eq!(harness.hit_node(25.0, 62.0), harness.node("#s"));

    // But the sides where the block splits the box have none
    let harness = load(
        "<main style='margin-left: 50px'><span id=s style='padding: 0 10px'><i></i><section></section><i></i></span></main>",
    );
    assert_eq!(harness.hit_node(55.0, 12.0), harness.node("#s"));
    assert_ne!(harness.hit_node(85.0, 12.0), harness.node("#s"));
    assert_ne!(harness.hit_node(45.0, 62.0), harness.node("#s"));
    assert_eq!(harness.hit_node(75.0, 62.0), harness.node("#s"));
}

#[test]
fn changes_give_the_layout_of_a_fresh_page() {
    let contents = [
        "<i></i>",
        "<section></section>",
        "<i></i><section></section>",
        "<section></section><i></i>",
        "x<section></section><b style='padding: 0 3px'><section></section></b>",
        "<b style='padding: 0 3px'><section></section></b><b></b>",
        "<b style='padding: 0 3px'>x<section></section></b>x",
        "<u style='float: left; width: 5px; height: 5px'></u><section></section>",
        "<u style='position: absolute'>x</u><section></section>",
        " ",
        "<b style='padding: 0 3px'><b style='margin: 0 2px'><section></section><section></section></b></b>",
        "",
    ];
    let page = |outer: &str, content: &str| {
        format!(
            "<main><span id=o style='{outer}'><span id=s style='padding: 0 10px'>{content}</span></span></main><section
            ></section>"
        )
    };
    for outer in ["", "border: 1px solid"] {
        let mut harness = load(&page(outer, ""));
        for content in contents.iter().chain(contents.iter().rev()) {
            let span = harness.node("#s");
            harness.base_mut().mutate().set_inner_html(span, content);
            harness.pump();
            let fresh = load(&page(outer, content));
            assert_eq!(boxes(&harness), boxes(&fresh), "{outer} {content}");
        }
    }
    for content in contents {
        let mut harness = load(&page("", content));
        for outer in [
            "padding: 0 4px",
            "margin-right: 9px",
            "display: block",
            "padding: 0 4px",
            "",
        ] {
            set_attr(&mut harness, "#o", outer);
            let fresh = load(&page(outer, content));
            assert_eq!(boxes(&harness), boxes(&fresh), "{outer} {content}");
        }
    }
}

#[test]
fn siblings_before_and_after_move_the_edges() {
    let page = |x: &str, y: &str| {
        load(&format!(
            "<main style='text-align: center'><span style='padding: 0 10px 0 20px'><u id=x>{x}</u><b style='padding: 0 5px'
            ><i></i><section></section><i></i></b><u id=y
            >{y}</u></span></main>"
        ))
    };
    let mut harness = page("", "");
    for (selector, x, y) in [
        ("#x", "<i></i>", ""),
        ("#y", "<i></i>", "<i></i>"),
        ("#x", "", "<i></i>"),
        ("#y", "", ""),
    ] {
        let id = harness.node(selector);
        let content = if selector == "#x" { x } else { y };
        harness.base_mut().mutate().set_inner_html(id, content);
        harness.pump();
        assert_eq!(boxes(&harness), boxes(&page(x, y)), "{x} {y}");
    }
    // The box in the middle is not changed itself
    let mut harness = page("<i></i>", "<i></i>");
    for (selector, style, x, y) in [
        ("#x i", "display: none", "", "<i></i>"),
        ("#y i", "display: none", "", ""),
        ("#x i", "", "<i></i>", ""),
    ] {
        set_attr(&mut harness, selector, style);
        let z = ["b i", "b section", "b i ~ i"].map(|it| rect(&harness, it));
        let fresh = page(x, y);
        assert_eq!(
            z,
            ["b i", "b section", "b i ~ i"].map(|it| rect(&fresh, it)),
            "{x} {y}"
        );
    }
    // Nor are the ones in it, which start and end on the same line
    let page = |style: &str| {
        load(&format!(
            "<main style='text-align: center'><span style='padding: 0 10px 0 20px'><i id=x style='{style}'></i><b
            style='padding: 0 5px'><b style='padding: 0 9px'><i id=y></i><section></section><i></i></b></b></span></main>"
        ))
    };
    let mut harness = page("");
    for style in ["display: none", "", "display: none"] {
        set_attr(&mut harness, "#x", style);
        assert_eq!(rect(&harness, "#y"), rect(&page(style), "#y"), "{style}");
    }
}

#[test]
fn deep_and_long_content_stays_fast() {
    let time = |count: usize, depth: usize| {
        let open = "<span style='padding: 0 1px; background: red'>".repeat(depth);
        let close = "</span>".repeat(depth);
        let content = format!("{open}x<section></section>{close}").repeat(count);
        let start = Instant::now();
        let harness = load(&format!("<main id=m>{content}</main>"));
        let elapsed = start.elapsed();
        assert!(height(&harness, "#m") > 0.0);
        elapsed
    };
    let (short, long, deep) = (time(1_000, 1), time(4_000, 1), time(40, 25));
    println!("1000: {short:?}, 4000: {long:?}, 40 of 25 levels: {deep:?}");
    assert!(long < 12 * short, "{short:?} {long:?}");
    assert!(deep < 6 * short, "{short:?} {deep:?}");
}
