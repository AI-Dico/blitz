//! What the boxes of an inline box that blocks split are for CSSOM, scrolling and the pointer: the
//! parts on the lines, and one as wide as the block container around each run of blocks. The
//! expected values are those of Chrome.

use blitz_dom::{BoundingRect, ScrollBehavior, ScrollLogicalPosition};
use blitz_test_harness::Harness;

const STYLE: &str = "<!DOCTYPE html><style>
    body { margin: 0; font: 10px/20px monospace; }
    i { display: inline-block; vertical-align: top; width: 20px; height: 20px; }
    main { width: 200px; }
    section { height: 30px; }
    </style>";

fn load(content: &str) -> Harness {
    Harness::from_html(&format!("{STYLE}{content}"))
}

fn values(rect: BoundingRect) -> [f64; 4] {
    [rect.x, rect.y, rect.width, rect.height]
}

/// The left and width of each box, with its top and height if it is empty or around blocks. Those of the
/// parts on lines depend on the font.
fn boxes(harness: &Harness, selector: &str) -> Vec<Vec<f64>> {
    let rects = harness.base().node_client_rects(harness.node(selector));
    (rects.into_iter().map(values))
        .map(|[x, y, w, h]| {
            if w == 200.0 || h == 0.0 {
                vec![x, y, w, h]
            } else {
                vec![x, w]
            }
        })
        .collect()
}

fn bounds(harness: &Harness, selector: &str) -> [f64; 4] {
    let id = harness.node(selector);
    values(harness.base().get_client_bounding_rect(id).unwrap())
}

fn offset(harness: &Harness, selector: &str) -> [f64; 4] {
    values(harness.base().offset_rect(harness.node(selector)).unwrap())
}

#[test]
fn client_rects_are_those_of_the_parts() {
    let block = |y: f64, h: f64| vec![0.0, y, 200.0, h];
    let line = |x: f64, w: f64| vec![x, w];
    let empty = |y: f64| vec![0.0, y, 0.0, 0.0];
    let cases = [
        (
            "<span id=s style='padding: 0 5px'><i></i><section></section><i></i></span>",
            vec![line(0.0, 25.0), block(20.0, 30.0), line(0.0, 25.0)],
        ),
        // A part without a line has an empty box
        (
            "<span id=s><section></section><i></i></span>",
            vec![empty(0.0), block(0.0, 30.0), line(0.0, 20.0)],
        ),
        (
            "<span id=s><i></i><section></section> </span>",
            vec![line(0.0, 20.0), block(20.0, 30.0), empty(50.0)],
        ),
        (
            "<span id=s style='padding: 0 5px'><section></section></span>",
            vec![line(0.0, 5.0), block(20.0, 30.0), line(0.0, 5.0)],
        ),
        // Blocks next to each other have one box, with the margins between them but not around them
        (
            "<span id=s><i></i><section style='margin: 7px 0; width: 50px'></section> <section
             style='margin: 9px 0'></section><i></i></span>",
            vec![line(0.0, 20.0), block(27.0, 69.0), line(0.0, 20.0)],
        ),
        (
            "<span id=s><section></section><i></i><i></i><section></section></span>",
            vec![
                empty(0.0),
                block(0.0, 30.0),
                line(0.0, 40.0),
                block(50.0, 30.0),
                empty(80.0),
            ],
        ),
        // The parts of a box in it that is split too are its own
        (
            "<span id=s><b style='padding: 0 3px'><i></i><section></section><i></i></b></span>",
            vec![line(0.0, 23.0), block(20.0, 30.0), line(0.0, 23.0)],
        ),
        (
            "<span><b id=s style='padding: 0 3px'><i></i><section></section><i></i></b></span>",
            vec![line(0.0, 23.0), block(20.0, 30.0), line(0.0, 23.0)],
        ),
        (
            "<span id=s><section></section><b><section></section></b></span>",
            vec![
                empty(0.0),
                block(0.0, 30.0),
                empty(30.0),
                block(30.0, 30.0),
                empty(60.0),
            ],
        ),
        (
            "<span id=s><i></i><section></section><u style='position: absolute'></u><section></section></span>",
            vec![
                line(0.0, 20.0),
                block(20.0, 30.0),
                empty(50.0),
                block(50.0, 30.0),
                empty(80.0),
            ],
        ),
        (
            "<span id=s><i></i><table cellspacing=0 cellpadding=0><caption>c</caption><tr><td>d</table></span>",
            vec![line(0.0, 20.0), block(20.0, 40.0), empty(60.0)],
        ),
        (
            "<span id=s style='position: relative; left: 10px; top: 5px'><i></i><section></section></span>",
            vec![
                line(10.0, 20.0),
                vec![10.0, 25.0, 200.0, 30.0],
                vec![10.0, 55.0, 0.0, 0.0],
            ],
        ),
        // A generated block
        (
            "<style>#s::before { content: 'x'; display: block }</style><span id=s><section></section></span>",
            vec![empty(0.0), block(0.0, 50.0), empty(50.0)],
        ),
    ];
    for (content, expected) in cases {
        let harness = load(&format!("<main>{content}</main>"));
        assert_eq!(boxes(&harness, "#s"), expected, "{content}");
    }

    let harness = load(
        "<main dir=rtl><span id=s style='padding: 0 5px 0 9px'><i></i><section></section><i></i></span></main>
        <main dir=rtl><span id=t><section></section><i></i></span></main>",
    );
    let expected = [line(175.0, 25.0), block(20.0, 30.0), line(171.0, 29.0)];
    assert_eq!(boxes(&harness, "#s"), expected);
    let expected = [
        vec![200.0, 70.0, 0.0, 0.0],
        block(70.0, 30.0),
        line(180.0, 20.0),
    ];
    assert_eq!(boxes(&harness, "#t"), expected);
}

#[test]
fn bounds_and_offsets_are_around_the_parts() {
    // The parts on lines are less high than the lines
    let harness = load(
        "<main><span id=s style='padding: 0 5px'><i></i><section></section><i></i></span></main>",
    );
    let rects = harness.base().node_client_rects(harness.node("#s"));
    let (first, last) = (values(rects[0]), values(rects[2]));
    assert!(first[1] > 0.0 && first[3] < 20.0, "{first:?}");
    let around = [0.0, first[1], 200.0, last[1] + last[3] - first[1]];
    assert_eq!(bounds(&harness, "#s"), around);
    assert_eq!(offset(&harness, "#s"), around);
    let doc = harness.base();
    let node = doc.get_node(harness.node("#s")).unwrap();
    let inner = [
        node.client_width(),
        node.client_height(),
        node.scroll_width(),
        node.scroll_height(),
    ];
    assert_eq!(inner, [0.0; 4]);
    drop(doc);

    // Empty boxes are not in the bounds, and the offset is that of the first box
    let harness = load(
        "<main dir=rtl><span id=s><section style='margin: 0 10px 0 0'></section></span></main>
        <main style='margin-top: 7px'><span id=t><i></i><section style='height: 0'></section></span></main>",
    );
    assert_eq!(bounds(&harness, "#s"), [0.0, 0.0, 200.0, 30.0]);
    assert_eq!(offset(&harness, "#s"), [200.0, 0.0, 200.0, 30.0]);
    assert_eq!(bounds(&harness, "#t")[2], 20.0);
    assert_eq!(offset(&harness, "#t")[2], 200.0);

    // Also without a block: the box before the line break is empty
    let harness =
        load("<main><i></i><span id=s><i style='width: 0'></i><br><i></i><i></i></span></main>");
    let [x, y, width, height] = bounds(&harness, "#s");
    assert_eq!([x, width], [0.0, 40.0]);
    assert!(y > 20.0 && height < 20.0, "{y} {height}");
    assert!(offset(&harness, "#s")[3] > 20.0);

    let harness = load("<main><i></i><span id=s><i></i><br><i></i><i></i></span></main>");
    assert_eq!(bounds(&harness, "#s")[0], 0.0);
    assert_eq!(offset(&harness, "#s")[0], 20.0);
    assert_eq!(offset(&harness, "#s")[2], 40.0);
}

#[test]
fn a_positioned_box_is_the_offset_parent_from_its_first_part() {
    let harness = load(
        "<main style='margin: 9px'><span id=s style='position: relative; border: 2px solid; padding: 3px'><i></i><section
        id=a></section></span></main>",
    );
    let (top, a) = (bounds(&harness, "#s")[1], bounds(&harness, "#a")[1]);
    assert_eq!(offset(&harness, "#s")[..2], [9.0, top]);
    assert_eq!(
        offset(&harness, "#a"),
        [0.0 - 2.0, a - top - 2.0, 200.0, 30.0]
    );
}

#[test]
fn the_computed_size_and_padding_are_not_those_of_a_box() {
    let harness =
        load("<main><span id=s style='padding: 0 5px'><i></i><section></section></span></main>");
    let id = harness.node("#s");
    for (name, value) in [
        ("width", "auto"),
        ("height", "auto"),
        ("padding-left", "5px"),
    ] {
        assert_eq!(
            harness.base().resolved_style_value(id, name),
            value,
            "{name}"
        );
    }
}

#[test]
fn it_scrolls_into_view_and_sticks_with_its_parts() {
    let page = |style: &str, content: &str| {
        load(&format!(
            "<main style='height: 5000px'><div style='height: 1000px'></div><span id=s style='{style}'>{content}</span></main>"
        ))
    };
    let parts = "<i></i><section></section><i></i>";
    let mut harness = page("", parts);
    let top = bounds(&harness, "#s")[1];
    assert!(top > 1000.0);
    let id = harness.node("#s");
    let (start, nearest) = (ScrollLogicalPosition::Start, ScrollLogicalPosition::Nearest);
    harness
        .base_mut()
        .scroll_into_view(id, ScrollBehavior::Instant, start, nearest);
    harness.pump();
    assert_eq!(bounds(&harness, "#s")[1], 0.0);

    let mut harness = page("position: sticky; top: 0", parts);
    for (scroll, expected) in [(500.0, top - 500.0), (2000.0, 0.0)] {
        harness
            .base_mut()
            .set_viewport_scroll(blitz_dom::Point { x: 0.0, y: scroll });
        harness.pump();
        assert_eq!(bounds(&harness, "#s")[1], expected, "{scroll}");
    }

    // The boxes in it stick in the block container
    for content in [
        "<i></i><section id=t style='position: sticky; top: 0'></section>",
        "<i></i><section></section><b id=t style='position: sticky; top: 0'><i></i><section></section></b>",
    ] {
        let mut harness = page("", content);
        harness
            .base_mut()
            .set_viewport_scroll(blitz_dom::Point { x: 0.0, y: 2000.0 });
        harness.pump();
        assert_eq!(bounds(&harness, "#t")[1], 0.0, "{content}");
    }
}

#[test]
fn only_its_parts_and_the_place_beside_a_block_take_events() {
    let harness = load(
        "<main id=m><a id=a href='#x'>text<section id=b style='margin: 10px 0; width: 100px'></section>text</a></main>
        <main id=n><a><b id=c>text<section id=d style='width: 100px'></section>text</b></a></main>",
    );
    for (x, y, expected) in [
        (3.0, 10.0, "#a"),
        (100.0, 10.0, "#m"),
        (3.0, 25.0, "#m"),
        (50.0, 45.0, "#b"),
        (150.0, 45.0, "#a"),
        (3.0, 65.0, "#m"),
        (3.0, 80.0, "#a"),
        (100.0, 80.0, "#m"),
        (3.0, 100.0, "#c"),
        (100.0, 100.0, "#n"),
        (50.0, 125.0, "#d"),
        (150.0, 125.0, "#c"),
        (100.0, 150.0, "#n"),
    ] {
        let hit = harness.base().element_from_point(x, y);
        assert_eq!(hit, Some(harness.node(expected)), "{x} {y} {expected}");
    }
}

#[test]
fn links_react_on_both_parts() {
    let page = "<main id=m><a id=a href='#x'>text<section>block</section>text</a></main>";
    for y in [10.0, 60.0] {
        let mut harness = load(page);
        harness.move_mouse_to(3.0, y);
        assert_eq!(harness.hovered(), Some(harness.node("#a")), "{y}");
        harness.move_mouse_to(150.0, y);
        assert_eq!(harness.hovered(), Some(harness.node("#m")), "{y}");
        harness.click_at(150.0, y);
        assert_ne!(harness.focused(), Some(harness.node("#a")), "{y}");
        harness.click_at(3.0, y);
        assert_eq!(harness.focused(), Some(harness.node("#a")), "{y}");
    }
}

fn selected(harness: &mut Harness, from: (f32, f32), to: (f32, f32)) -> Option<String> {
    harness.drag(from, to, 5);
    harness.base().get_selected_text()
}

#[test]
fn text_of_each_part_can_be_selected() {
    let mut harness = load(
        "<main><span>select me<section style='height: 20px'>block</section>also me</span></main>",
    );
    let harness = &mut harness;
    let some = |text: &str| Some(text.to_string());
    assert_eq!(selected(harness, (1.0, 10.0), (37.0, 10.0)), some("select"));
    assert_eq!(selected(harness, (1.0, 50.0), (25.0, 50.0)), some("also"));
    assert_eq!(
        selected(harness, (1.0, 10.0), (25.0, 50.0)),
        some("select me block also")
    );
    assert_eq!(
        selected(harness, (25.0, 50.0), (1.0, 10.0)),
        some("select me block also")
    );
    // From beside a line
    assert_eq!(
        selected(harness, (150.0, 50.0), (1.0, 50.0)),
        some("also me")
    );

    // The caret is where the click was
    harness.click_at(19.0, 10.0);
    let root = harness.base().find_text_position(19.0, 10.0).unwrap();
    assert_eq!(root.1, 3);
    let other = harness.base().find_text_position(19.0, 50.0).unwrap();
    assert_eq!(other.1, 3);
    assert_ne!(root.0, other.0);
}

#[test]
fn text_of_links_with_blocks_can_be_selected() {
    let mut harness = load(
        "<main><a href='#x' style='padding: 0 6px'>text<section style='height: 20px'>block</section>more</a></main>",
    );
    let text = selected(&mut harness, (7.0, 10.0), (13.0, 50.0));
    assert_eq!(text.as_deref(), Some("text block mo"));
}

#[test]
fn a_selection_can_end_in_another_box() {
    let page =
        "<main><span>aa<b>cc<section style='height: 20px'>dd</section>ee</b>ff</span></main>";
    let mut harness = load(page);
    // Every line, from the top
    let lines = ["aa", "cc", "dd", "ee", "ff"];
    let at = |line: usize, x: f32| (x, line as f32 * 20.0 + 10.0);
    for from in 0..5 {
        for to in from + 1..5 {
            let expected = Some(lines[from..=to].join(" "));
            let text = selected(&mut harness, at(from, 1.0), at(to, 11.0));
            assert_eq!(text, expected, "{from} {to}");
            let text = selected(&mut harness, at(to, 11.0), at(from, 1.0));
            assert_eq!(text, expected, "{to} {from}");
        }
    }

    // Text after a block is in an anonymous block of an ancestor of that block
    let mut harness = load("<main><div>aa</div>bb<div><div>cc</div>dd</div></main><p>ee</p>");
    assert_eq!(
        selected(&mut harness, (1.0, 10.0), (11.0, 30.0)).as_deref(),
        Some("aa bb")
    );
    assert_eq!(
        selected(&mut harness, (1.0, 50.0), (11.0, 70.0)).as_deref(),
        Some("cc dd")
    );

    // `order` does not change the order of the text
    let mut harness = load(
        "<main style='display: flex; flex-direction: column'><div style='order: 2'>aa</div><div>bb</div><div style='order: 1'
        >cc</div></main>",
    );
    assert_eq!(
        selected(&mut harness, (1.0, 50.0), (11.0, 10.0)).as_deref(),
        Some("aa bb")
    );
}
