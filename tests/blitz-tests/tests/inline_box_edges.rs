//! The margins, borders and padding of non-atomic inline boxes: the room that they take on the
//! line, where the line may break around them, and which lines they make real.

use blitz_dom::{QualName, local_name, ns};
use blitz_test_harness::Harness;
use std::time::Instant;

const STYLE: &str = "<!DOCTYPE html><style>
    body { margin: 0; font: 10px/20px monospace; }
    i { display: inline-block; width: 20px; height: 10px; }
    main { width: 100px; }
    </style>";

fn load(content: &str) -> Harness {
    Harness::from_html(&format!("{STYLE}{content}"))
}

/// The left, right, top and bottom of the border box, over all lines.
fn rect(harness: &Harness, selector: &str) -> [f64; 4] {
    let id = harness.node(selector);
    let rect = harness.base().get_client_bounding_rect(id).unwrap();
    [rect.x, rect.x + rect.width, rect.y, rect.y + rect.height]
}

fn sides(harness: &Harness, selector: &str) -> [f64; 2] {
    let [left, right, ..] = rect(harness, selector);
    [left, right]
}

fn height(harness: &Harness, selector: &str) -> f64 {
    let [_, _, top, bottom] = rect(harness, selector);
    bottom - top
}

fn line_tops(harness: &Harness, selector: &str) -> Vec<f64> {
    let id = harness.node(selector);
    let rects = harness.base().node_client_rects(id);
    rects.iter().map(|rect| rect.y).collect()
}

fn set_style(harness: &mut Harness, selector: &str, style: &str) {
    let id = harness.node(selector);
    let name = QualName::new(None, ns!(), local_name!("style"));
    harness.base_mut().mutate().set_attribute(id, name, style);
    harness.pump();
}

#[test]
fn edges_take_room() {
    let harness = load(
        "<main><i></i><span id=s style='margin: 0 3px 0 4px; border: solid; border-width: 0 1px 0 2px;
            padding: 0 5px 0 6px'><i id=a></i></span><i id=b></i></main>
        <main dir=rtl><i></i><span id=t style='margin: 0 3px 0 4px; border: solid;
            border-width: 0 1px 0 2px; padding: 0 5px 0 6px'><i id=c></i></span><i id=d></i></main>",
    );
    assert_eq!(sides(&harness, "#a"), [32.0, 52.0]);
    assert_eq!(sides(&harness, "#s"), [24.0, 58.0]);
    assert_eq!(sides(&harness, "#b"), [61.0, 81.0]);
    assert_eq!(sides(&harness, "#c"), [51.0, 71.0]);
    assert_eq!(sides(&harness, "#t"), [43.0, 77.0]);
    assert_eq!(sides(&harness, "#d"), [19.0, 39.0]);
}

#[test]
fn percentages_are_of_the_container() {
    let content = |width: u32| {
        format!(
            "<main style='width: {width}px'><span id=s style='padding: 0 10%; margin-left: 5%'><i id=a></i></span
            ><i id=b></i></main>
            <main id=fit style='width: max-content'><span style='padding: 0 10% 0 7px'><i></i></span></main>"
        )
    };
    let mut harness = load(&content(100));
    assert_eq!(sides(&harness, "#s"), [5.0, 45.0]);
    assert_eq!(sides(&harness, "#a"), [15.0, 35.0]);
    assert_eq!(sides(&harness, "#b"), [45.0, 65.0]);
    // They count as zero in the width of the content
    assert_eq!(sides(&harness, "#fit"), [0.0, 27.0]);
    set_style(&mut harness, "main", "width: 200px");
    let fresh = load(&content(200));
    for selector in ["#s", "#a", "#b", "#fit"] {
        assert_eq!(rect(&harness, selector), rect(&fresh, selector));
    }
}

#[test]
fn block_axis_edges_leave_the_line_alone() {
    let harness = load(
        "<main id=m><span id=s style='padding: 7px 0 9px; border: solid; border-width: 1px 0 2px;
            margin: 50px 0'>x</span></main><main id=n><span id=t>x</span></main>",
    );
    assert_eq!(height(&harness, "#m"), 20.0);
    let [_, _, top, bottom] = rect(&harness, "#s");
    let [_, _, content_top, content_bottom] = rect(&harness, "#t");
    assert_eq!(top, content_top - 20.0 - 8.0);
    assert_eq!(bottom, content_bottom - 20.0 + 11.0);
}

#[test]
fn only_inline_axis_edges_make_a_line_real() {
    for (style, is_real) in [
        (
            "padding-top: 1px; margin-bottom: 2px; border-top: 1px solid",
            false,
        ),
        ("padding: 5px 0%", false),
        ("border-left: 0 solid", false),
        ("padding-left: 1px", true),
        ("border-right: 1px solid", true),
        ("margin-left: -1px", true),
        ("margin-left: 1px; margin-right: -1px", true),
        ("padding-left: 1px; margin-left: -1px", true),
    ] {
        // The margins of the blocks around it collapse through an unreal line
        let content = |style: &str| {
            format!(
                "<div style='margin-bottom: 10px'><b></b>x</div><div id=d><span style='{style}'></span></div
                ><div id=after style='margin-top: 10px'>x</div>"
            )
        };
        let harness = load(&content(style));
        assert_eq!(
            height(&harness, "#d"),
            if is_real { 20.0 } else { 0.0 },
            "{style}"
        );
        let after = rect(&harness, "#after")[2];
        assert_eq!(after, if is_real { 60.0 } else { 30.0 }, "{style}");

        let mut changed = load(&content(""));
        set_style(&mut changed, "#d span", style);
        assert_eq!(
            rect(&changed, "#after"),
            rect(&harness, "#after"),
            "{style}"
        );
        set_style(&mut changed, "#d span", "");
        assert_eq!(rect(&changed, "#after")[2], 30.0, "{style}");
    }
}

#[test]
fn a_line_is_unreal_again_without_the_border() {
    let mut harness =
        load("<div id=d>\n  <span id=empty style='border: 1px solid black'></span>\n</div>");
    assert_eq!(height(&harness, "#d"), 20.0);
    set_style(&mut harness, "#empty", "");
    assert_eq!(height(&harness, "#d"), 0.0);
}

#[test]
fn lines_break_as_without_the_edges() {
    // A space, or no opportunity at all
    let harness = load(
        "<main style='width: 60px'><i></i> <span id=a style='padding: 0 15px'><i></i></span></main>
        <main style='width: 1px'>xx<span id=b style='padding: 0 5px'>xx</span>xx</main>
        <main style='width: 1px'>漢<span id=c style='padding: 0 5px'>漢</span><b id=d>漢</b></main>
        <main style='width: 1px'>xx-<span id=e style='padding: 0 5px'>xx</span></main>
        <main style='width: 1px; word-break: keep-all'>한<span id=f style='padding: 0 5px'>글</span></main>
        <main style='width: 1px; word-break: break-all'>x<span id=g style='padding: 0 5px'>x</span></main>
        <main style='width: 1px'><b style='white-space: nowrap'>xx <span id=h style='padding: 0 5px'>xx</span></b></main>
        <main style='width: 1px'>xx <span id=j style='white-space: nowrap; padding: 0 5px'>xx xx </span><b id=k>x</b></main>",
    );
    let main_top = |selector: &str| {
        let node = harness.node(selector);
        let main = harness.query_all("main").into_iter().find(|&main| {
            let doc = harness.base();
            let mut parent = Some(node);
            while let Some(id) = parent {
                if id == main {
                    return true;
                }
                parent = doc.get_node(id).unwrap().parent;
            }
            false
        });
        harness
            .base()
            .get_client_bounding_rect(main.unwrap())
            .unwrap()
            .y
    };
    let line_of = |selector: &str| {
        let lines: Vec<_> = line_tops(&harness, selector)
            .into_iter()
            .map(|top| ((top - main_top(selector)) / 20.0) as usize)
            .collect();
        assert_eq!(lines.len(), 1, "{selector} {lines:?}");
        lines[0]
    };
    for (selector, line) in [
        ("#a", 1),
        ("#b", 0),
        ("#c", 1),
        ("#d", 2),
        ("#e", 1),
        ("#f", 0),
        ("#g", 1),
        ("#h", 0),
        ("#j", 1),
        ("#k", 1),
    ] {
        assert_eq!(line_of(selector), line, "{selector}");
    }
}

#[test]
fn a_box_is_open_where_a_line_break_splits_it() {
    let harness = load(
        "<main style='width: 40px'><span id=s style='padding: 0 10px; border: 1px solid'><i></i> <i></i></span
        ></main>",
    );
    let id = harness.node("#s");
    let rects = harness.base().node_client_rects(id);
    let sides: Vec<_> = rects.iter().map(|r| (r.x, r.x + r.width)).collect();
    // The space that the line breaks after is not in the box
    assert_eq!(sides, [(0.0, 31.0), (0.0, 31.0)]);
}

#[test]
fn white_space_collapses_through_edges() {
    let harness = load(
        "<main id=a style='width: max-content'>  <span style='padding: 0 5px'>  <i></i>  </span>  </main>
        <main id=b style='width: max-content'><i></i> <span style='padding: 0 5px'> </span> </main>
        <main id=c style='width: max-content'><i></i> <i></i></main>
        <main id=d style='width: max-content'><i></i> <span style='padding: 0 5px'> <i></i></span></main>",
    );
    let width = |selector| sides(&harness, selector)[1];
    assert_eq!(width("#a"), 30.0);
    assert_eq!(width("#b"), 30.0);
    assert_eq!(width("#d"), width("#c") + 10.0);
}

#[test]
fn a_span_ends_on_the_line_that_its_last_break_ends() {
    let harness = load(
        "<main id=a><span style='padding: 0 5px'><i></i><br></span></main>
        <main id=b><span style='padding: 0 5px'><i></i><br> </span> </main>
        <main id=c style='white-space: pre'><span style='padding: 0 5px'><i></i>\n</span></main>
        <main id=d><span style='padding: 0 5px'><i></i><br></span><i></i></main>
        <main id=e><span style='padding: 0 5px'><i></i><br><i></i></span></main>",
    );
    for (selector, height_of) in [
        ("#a", 20.0),
        ("#b", 20.0),
        ("#c", 20.0),
        ("#d", 40.0),
        ("#e", 40.0),
    ] {
        assert_eq!(height(&harness, selector), height_of, "{selector}");
    }
    assert_eq!(sides(&harness, "#d span"), [0.0, 30.0]);
    assert_eq!(sides(&harness, "#c span"), [0.0, 30.0]);
}

#[test]
fn negative_margins_make_room() {
    let page = |style: &str, attr: &str| {
        load(&format!(
            "<main {attr} style='width: 50px'><span id=s style='{style}'><i></i> <i id=b></i><i id=c></i></span
            ><i id=d></i></main>"
        ))
    };
    let lines = |harness: &Harness| {
        ["#b", "#c", "#d"].map(|selector| (rect(harness, selector)[2] / 20.0) as usize)
    };
    let space = {
        let harness = load("<main id=m style='width: max-content'><i></i> <i></i></main>");
        sides(&harness, "#m")[1] - 40.0
    };
    // Without the margin only two boxes fit
    assert_eq!(lines(&page("", "")), [0, 1, 1]);
    // At the start of the line
    let harness = page("margin-left: -20px", "");
    assert_eq!(lines(&harness), [0, 0, 1]);
    assert_eq!(sides(&harness, "#s")[0], -20.0);
    assert_eq!(sides(&harness, "#c"), [20.0 + space, 40.0 + space]);
    // At its end, which the line breaker only sees after the box
    let harness = page("margin-right: -20px", "");
    assert_eq!(lines(&harness), [0, 0, 1]);
    let harness = page("margin-left: -20px", "dir=rtl");
    assert_eq!(lines(&harness), [0, 0, 1]);
    assert_eq!(sides(&harness, "#c")[0], 50.0 - 60.0 - space);
    // In the middle
    let harness = page("margin-right: -40px", "");
    assert_eq!(lines(&harness), [0, 0, 0]);
    assert_eq!(sides(&harness, "#d"), [20.0 + space, 40.0 + space]);
    // The room of a later margin is not for a place before it
    let harness = load(
        "<main style='width: 50px'><i></i> <i></i> <b style='margin-right: -5px'><i id=b></i></b> <i id=c></i> <b
        style='margin-right: -100px'><i id=d></i></b></main>",
    );
    let line = |selector| (rect(&harness, selector)[2] / 20.0) as usize;
    assert_eq!(["#b", "#c", "#d"].map(line), [1, 1, 1]);
}

#[test]
fn edges_are_no_part_of_the_line_height() {
    for content in [
        "x<span style='padding: 0 5px'>y</span>",
        "x<span style='padding: 0 5px'></span>",
    ] {
        let harness = load(&format!(
            "<main id=m style='line-height: 0'>{content}</main>"
        ));
        assert_eq!(height(&harness, "#m"), 0.0, "{content}");
    }
}

#[test]
fn negative_margins_beside_floats() {
    let harness = load(
        "<main><div style='float: left; width: 50px; height: 20px'></div><span style='margin-right: -20px'><i></i
        ><i id=a></i><i id=b></i></span><i id=c></i></main>",
    );
    let position = |selector| {
        let [left, _, top, _] = rect(&harness, selector);
        (left, (top / 20.0) as usize)
    };
    assert_eq!(position("#a"), (70.0, 0));
    assert_eq!(position("#b"), (90.0, 0));
    assert_eq!(position("#c").1, 1);
}

#[test]
fn padding_takes_events_and_overflows() {
    let harness = load(
        "<main id=m style='overflow: auto; height: 60px; width: 200px'><br><br><span id=s style='padding: 15px; margin: 0 10px'>x</span
        ></main>",
    );
    let [left, right, top, bottom] = rect(&harness, "#s").map(|v| v as f32);
    assert_eq!(left, 10.0);
    let span = harness.node("#s");
    let main = harness.node("#m");
    assert_eq!(harness.hit_node(left + 1.0, 50.0), span);
    assert_eq!(harness.hit_node(right - 1.0, 50.0), span);
    assert_eq!(harness.hit_node(left + 20.0, top + 1.0), span);
    assert_eq!(harness.hit_node(left - 5.0, 50.0), main);
    assert_eq!(harness.hit_node(right + 5.0, 50.0), main);
    assert_eq!(harness.hit_node(left + 20.0, top - 3.0), main);
    let scroll_height = harness.base().get_node(main).unwrap().scroll_height();
    assert_eq!(scroll_height as f32, bottom);
    assert_eq!(bottom, top + 40.0);
}

#[test]
fn changes_give_the_layout_of_a_fresh_page() {
    let page = |style: &str, content: &str| {
        format!(
            "<main><i></i> <span id=s style='{style}'>{content}</span> <i></i><section></section></main>
            <section id=after></section>"
        )
    };
    let boxes = |harness: &Harness| {
        let ids = harness.query_all("main, main *, #after");
        let doc = harness.base();
        ids.into_iter()
            .map(|id| doc.node_client_rects(id))
            .collect::<Vec<_>>()
    };
    let styles = [
        "",
        "padding: 0 10px",
        "padding: 5px 20px",
        "margin-left: 30px",
        "margin-left: -10px",
        "border: 1px solid",
        "border: 1px none",
        "padding: 0 10%",
        "padding: 0 10px; direction: rtl; unicode-bidi: normal; margin-right: 4px",
        "display: none",
        "padding: 0 7px; display: contents",
        "padding: 0 7px; display: inline-block",
        "padding: 0 7px; white-space: nowrap",
    ];
    let mut harness = load(&page("", "<i></i> <i></i>"));
    for style in styles.into_iter().chain(styles.into_iter().rev()) {
        set_style(&mut harness, "#s", style);
        let fresh = load(&page(style, "<i></i> <i></i>"));
        assert_eq!(boxes(&harness), boxes(&fresh), "{style}");
    }
    set_style(&mut harness, "#s", "padding: 0 10px");
    for content in [
        "",
        "x",
        "<i></i>",
        "<b></b>",
        "<b style='margin: 5px'></b>",
        " <br>",
    ] {
        let span = harness.node("#s");
        harness.base_mut().mutate().set_inner_html(span, content);
        harness.pump();
        let fresh = load(&page("padding: 0 10px", content));
        assert_eq!(boxes(&harness), boxes(&fresh), "{content}");
    }
}

#[test]
fn generated_boxes_have_edges() {
    let mut harness = load(
        "<style>p { margin: 0 } p::before { content: ''; padding-left: 12px } .a::before { padding-left: 30px }</style>
        <p><i></i></p>",
    );
    assert_eq!(sides(&harness, "i"), [12.0, 32.0]);
    let id = harness.node("p");
    let name = QualName::new(None, ns!(), local_name!("class"));
    harness.base_mut().mutate().set_attribute(id, name, "a");
    harness.pump();
    assert_eq!(sides(&harness, "i"), [30.0, 50.0]);
}

#[test]
fn measuring_agrees_with_layout() {
    let content = "<span style='padding: 0 5px; margin-right: -3px'><i></i><i></i></span> <b style='border: 1px solid'><i></i></b>";
    let harness = load(&format!(
        "<div style='display: flex'><div id=a>{content}</div></div>
        <div id=b style='width: min-content'>{content}</div><div id=c style='float: left'>{content}</div>"
    ));
    let a = sides(&harness, "#a");
    let c = sides(&harness, "#c");
    assert_eq!(a, c);
    assert_eq!(height(&harness, "#a"), 20.0);
    assert_eq!(height(&harness, "#c"), 20.0);
    // `<i>`s break between them: the first and the last one have an edge
    assert_eq!(sides(&harness, "#b"), [0.0, 25.0]);
}

#[test]
fn deep_and_long_content_stays_fast() {
    let time = |count: usize, depth: usize| {
        let open = "<span style='padding: 1px; margin-right: -1px; background: red'>".repeat(depth);
        let close = "</span>".repeat(depth);
        let content = format!("{open}<i></i>{close} ").repeat(count);
        let start = Instant::now();
        let harness = load(&format!("<main style='width: 400px'>{content}</main>"));
        let elapsed = start.elapsed();
        assert!(height(&harness, "main") > 0.0);
        elapsed
    };
    let (short, long, deep) = (time(5_000, 1), time(20_000, 1), time(200, 25));
    println!("5000: {short:?}, 20000: {long:?}, 200 of 25 levels: {deep:?}");
    assert!(long < 12 * short, "{short:?} {long:?}");
    assert!(deep < 4 * short, "{short:?} {deep:?}");
}

#[test]
fn an_edge_before_a_break_leaves_the_text_after_it_alone() {
    for page in [
        "<main id=m style='text-transform: capitalize'><span style='padding-right: 5px'>a<br></span>bee</main>",
        "<main id=m style='text-transform: capitalize; white-space: pre-line'><span style='padding-right: 5px'>a\n</span>bee</main>",
    ] {
        let harness = load(page);
        assert_eq!(height(&harness, "#m"), 40.0, "{page}");
        let id = harness.node("#m");
        let doc = harness.base();
        let text = &doc.get_node(id).unwrap().element_data().unwrap();
        let text = &text.inline_layout_data.as_ref().unwrap().text;
        assert_eq!(text.replace('\u{fffc}', ""), "A\nBee", "{page}");
    }
}

#[test]
fn a_box_after_a_break_does_not_go_before_it() {
    // As in Chrome, the empty box is on the second line
    let harness =
        load("<main><i></i><br><span id=s style='padding-right: 5px'></span><i id=b></i></main>");
    assert_eq!(rect(&harness, "#s")[0], 0.0);
    assert_eq!(rect(&harness, "#b")[0], 5.0);
    assert!(rect(&harness, "#s")[2] >= 20.0);
}

/// Asserts that four times the content takes about four times as long.
fn assert_linear(name: &str, size: usize, page: impl Fn(usize) -> String) {
    let time = |size: usize| {
        let page = page(size);
        let start = Instant::now();
        load(&page);
        start.elapsed()
    };
    time(size / 10);
    let (short, long) = (time(size), time(4 * size));
    println!("{name}: {size}: {short:?}, {}: {long:?}", 4 * size);
    assert!(long < 10 * short, "{name} {short:?} {long:?}");
}

#[test]
fn far_negative_margins_take_linear_time() {
    let main = "<main style='width: 1ch'>";
    let margin = |content: &str| format!("<span style='margin-right: -5000000px'>{content}</span>");
    assert_linear("after a break", 5_000, |size| {
        format!("{main}{}<br>{}</main>", "x ".repeat(size), margin("y"))
    });
    assert_linear("in the last word", 5_000, |size| {
        format!("{main}{}{}</main>", "x ".repeat(size), margin("y"))
    });
    assert_linear("around all words", 5_000, |size| {
        format!("{main}{}</main>", margin(&"x ".repeat(size)))
    });
    assert_linear("after a long word", 5_000, |size| {
        format!(
            "<main style='width: 1ch; overflow-wrap: anywhere'><span style='margin-right: -5px'>{}</span></main>",
            "x".repeat(size)
        )
    });
    assert_linear("many", 2_000, |size| {
        format!(
            "<main>{}</main>",
            "aa <span style='margin-right: -5px'>bbb</span> ".repeat(size)
        )
    });
}

#[test]
fn adjacent_empty_boxes_take_linear_time() {
    assert_linear("empty boxes", 5_000, |size| {
        let boxes = "<b style='padding: 1px'></b>".repeat(size);
        format!("<main dir=rtl>\u{5d0}{boxes}\u{5d1}</main>")
    });
}

#[test]
fn a_negative_margin_does_not_skip_opportunities_before_its_word() {
    let lines = |content: &str| {
        let harness = load(&format!("<main id=m style='width: 50px'>{content}</main>"));
        (height(&harness, "#m") / 20.0) as usize
    };
    // The margin only makes room for what is in one piece with it
    assert_eq!(
        lines("<i></i> <span style='margin-right: -200px'><i></i> <i></i> <i></i> <i></i></span>"),
        2
    );
    let nowrap =
        "<span style='margin-right: -200px; white-space: nowrap'><i></i> <i></i> <i></i></span>";
    assert_eq!(lines(&format!("<i></i> {nowrap}")), 1);
    // A long word breaks until the rest of it fits: after 5, 10 and 15 of 30 letters
    let harness = load(&format!(
        "<main id=m style='width: 5ch; overflow-wrap: anywhere'><span style='margin-right: -12ch'>{}</span></main>",
        "x".repeat(30)
    ));
    assert_eq!(height(&harness, "#m"), 80.0);
}
