//! `visibility: visible` boxes in hidden ones (CSS 2.1 §11.2): the hidden box paints nothing of its
//! own and takes no pointer events, but it still clips, moves and fades what is in it.

use anyrender::render_to_buffer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::{NodeId, QualName, local_name, ns};
use blitz_paint::paint_scene;
use blitz_test_harness::Harness;
use std::fmt::Write as _;
use std::time::{Duration, Instant};

const SIZE: (usize, usize) = (200, 100);

const STYLE: &str = "<!DOCTYPE html><style>
    html { background: white }
    body { margin: 0; font: 20px/20px monospace }
    .h { visibility: hidden }
    .v { visibility: visible }
    table { border-spacing: 0 }
    td { padding: 0; width: 40px; height: 20px }
</style>";

fn load(content: &str) -> Harness {
    Harness::from_html(&format!("{STYLE}{content}"))
}

fn render(harness: &mut Harness) -> Vec<u8> {
    let (width, height) = (SIZE.0 as u32, SIZE.1 as u32);
    render_to_buffer::<VelloCpuImageRenderer, _>(
        |scene| paint_scene(scene, &mut harness.base_mut(), 1.0, width, height, 0, 0),
        width,
        height,
    )
}

fn pixel(image: &[u8], x: usize, y: usize) -> [u8; 3] {
    image[(y * SIZE.0 + x) * 4..][..3].try_into().unwrap()
}

fn set_style(harness: &mut Harness, id: NodeId, style: &str) {
    let name = QualName::new(None, ns!(), local_name!("style"));
    harness.base_mut().mutate().set_attribute(id, name, style);
    harness.pump();
}

/// The class or the name of the element that is hit
fn hit(harness: &Harness, x: usize, y: usize) -> String {
    let doc = harness.base();
    let Some(hit) = harness.hit(x as f32, y as f32) else {
        return "html".to_string();
    };
    let mut node = doc.get_node(hit.node_id).unwrap();
    while node.is_anonymous() || node.element_data().is_none() {
        node = doc.get_node(node.parent.unwrap()).unwrap();
    }
    let element = node.element_data().unwrap();
    let class = element.attr(local_name!("class"));
    class.unwrap_or(&element.name.local).to_string()
}

const WHITE: [u8; 3] = [255; 3];
const GREEN: [u8; 3] = [0, 128, 0];
const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];

/// The colors and hits are those of Chrome. An empty string stands for any hit.
#[test]
fn boxes_of_all_kinds() {
    let green = "<div class=v style='background:green;width:30px;height:20px'></div>";
    let scrolled = "background:linear-gradient(green 100px,blue 100px);width:30px;height:200px";
    #[rustfmt::skip]
    let cases: &[(String, &[(usize, usize, [u8; 3], &str)])] = &[
        (
            format!("<div class=h style='background:red;border:10px solid blue;width:60px'>{green}</div>"),
            &[(5, 5, WHITE, "html"), (15, 15, GREEN, "v"), (45, 15, WHITE, "html")],
        ),
        (
            format!("<div class=h style='opacity:.5;background:red'>{green}</div>"),
            &[(5, 5, [127, 191, 127], "v"), (60, 5, WHITE, "html")],
        ),
        (
            format!("<div class=h style='position:absolute;top:20px;left:20px;outline:10px solid blue;width:40px;height:20px;box-shadow:0 0 0 15px red'>{green}</div>"),
            &[(15, 30, WHITE, "html"), (25, 25, GREEN, "v"), (8, 30, WHITE, "html")],
        ),
        (
            "<div class=h style='overflow:hidden;width:20px;height:20px'><div class=v style='background:green;width:60px;height:20px'></div></div>".into(),
            &[(10, 10, GREEN, "v"), (40, 10, WHITE, "")],
        ),
        (
            format!("<div class=h style='overflow:scroll;width:60px;height:60px'><div class=v style='{scrolled}'></div></div>"),
            &[(5, 5, GREEN, "v"), (40, 10, WHITE, "html"), (55, 30, WHITE, "html"), (57, 5, WHITE, "html")],
        ),
        (
            "<div class=h style='position:relative;z-index:1;width:40px;height:20px'><div class=v style='position:absolute;z-index:-1;inset:0;background:green'></div></div><b style='position:absolute;top:0;width:60px;height:20px;background:red'></b>".into(),
            &[(10, 10, GREEN, "v"), (50, 10, RED, "b")],
        ),
        (
            format!("<div class=h style='transform:translate(50px,10px);background:red'>{green}</div>"),
            &[(10, 15, WHITE, "html"), (60, 15, GREEN, "v")],
        ),
        (
            "<table class=h style='background:red'><tr style='background:blue'><td class=v style='background:green'><td></table>".into(),
            &[(10, 10, GREEN, "v"), (60, 10, WHITE, "html")],
        ),
        (
            "<table class=h style='background:red'><tr style='background:blue'><td class=v><td></table>".into(),
            &[(10, 10, BLUE, "v"), (60, 10, WHITE, "html")],
        ),
        (
            "<table style='background:red'><tr style='background:blue'><td class=h style='background:green'><td></table>".into(),
            &[(10, 10, RED, "table"), (60, 10, BLUE, "td")],
        ),
        (
            "<table style='background:red'><tr class=h style='background:blue'><td class=v><td></table>".into(),
            &[(10, 10, BLUE, "v"), (60, 10, RED, "table")],
        ),
        (
            "<table class=h style='border-collapse:collapse'><tr><td class=v style='border:10px solid green'><td style='border:10px solid green'></table>".into(),
            &[(5, 20, WHITE, ""), (20, 5, WHITE, ""), (55, 20, WHITE, ""), (80, 5, WHITE, "")],
        ),
        (
            "<table><col class=h style='background:blue'><col style='background:blue'><tr><td><td></table>".into(),
            &[(10, 10, BLUE, "td"), (60, 10, BLUE, "td")],
        ),
        (
            "<table class=h><col style='background:blue'><tr><td class=v><td></table>".into(),
            &[(10, 10, WHITE, "v"), (60, 10, WHITE, "html")],
        ),
        (
            "<table class=h><col style='background:blue'><tr><td class=v style='position:relative'><td></table>".into(),
            &[(10, 10, WHITE, "v"), (60, 10, WHITE, "html")],
        ),
        (
            "<table class=h style='background:red'><caption class=v style='background:green;height:20px'></caption><tr><td></table>".into(),
            &[(10, 10, GREEN, "v"), (10, 30, WHITE, "html")],
        ),
        (
            "<style>.p::before{content:'';display:inline-block;visibility:visible;width:20px;height:20px;background:green}</style><div class='h p' style='background:red'></div>".into(),
            &[(10, 10, GREEN, "h p"), (50, 10, WHITE, "html")],
        ),
        (
            "<ul class=h style='margin:0;padding-left:40px;list-style:square'><li style='color:red;font-size:40px;line-height:40px'><b class=v style='display:inline-block;width:20px;height:40px;background:green'></b></ul>".into(),
            &[(22, 20, WHITE, "html"), (28, 20, WHITE, "html"), (48, 20, GREEN, "v")],
        ),
        (
            "<input class=h type=checkbox checked style='margin:0'><textarea class=h style='width:60px;height:40px;background:red'>x</textarea>".into(),
            &[(10, 15, WHITE, "html"), (40, 20, WHITE, "html")],
        ),
        (
            "<fieldset class=h style='border:10px solid red;margin:0;padding:0;width:80px'><legend class=v style='background:green;padding:0;width:30px;height:20px'></legend></fieldset>".into(),
            &[(5, 20, WHITE, "html"), (15, 10, GREEN, "v"), (60, 10, WHITE, "html")],
        ),
        (
            "<div style='display:flex;width:80px;height:20px'><div style='visibility:collapse;width:20px'><div class=v style='background:green;height:20px;width:20px'></div></div></div>".into(),
            &[(10, 10, WHITE, "div")],
        ),
    ];
    let mut wrong = String::new();
    for (html, points) in cases {
        let mut harness = load(html);
        // The hits outside of the body are on the root, if it is not as high as the window
        let image = render(&mut harness);
        for &(x, y, color, target) in *points {
            let got = pixel(&image, x, y);
            let is_near = got.iter().zip(color).all(|(&a, b)| a.abs_diff(b) <= 1);
            let on = hit(&harness, x, y);
            let is_target = target.is_empty() || on == target || (target == "html" && on == "body");
            if !is_near || !is_target {
                writeln!(
                    wrong,
                    "{x} {y}: {got:?} on {on}, not {color:?} on {target}: {html}"
                )
                .unwrap();
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

/// Text and what is painted along with it
#[test]
fn hidden_text_beside_visible_text() {
    // The green and the red pixels
    let count = |html: &str| {
        let image = render(&mut load(html));
        let is = |p: &&[u8], channel: usize| p[channel] > 100 && p[1 - channel] < 60 && p[2] < 60;
        [1, 0].map(|channel| image.chunks(4).filter(|p| is(p, channel)).count())
    };
    for html in [
        "<style>p::first-letter { background: red }</style><p class=h style='color:red'>AB<b class=v style='color:green'>CD</b></p>",
        "<p class=h style='color:red;width:60px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap'><b class=v style='color:green'>ABCDEFGHI</b></p>",
        "<p class=h style='color:red;text-shadow:0 0 red;text-decoration:underline'>AB<b class=v style='color:green;text-shadow:none'>CD</b></p>",
        "<ul class=h style='color:red'><li>AB<b class=v style='color:green'>CD</b></ul>",
        "<div class=h style='background:red;-webkit-background-clip:text;color:transparent'>AB<b class=v style='color:green'>CD</b></div>",
    ] {
        let [green, red] = count(html);
        assert!(green > 0, "{html}");
        // The line under the visible letters is red
        let underlined = html.contains("underline");
        assert_eq!(red > 0, underlined, "{red} {html}");
        assert!(count(&html.replace("class=h", ""))[1] > red, "{html}");
    }
    // The other way round
    let [_, red] = count(
        "<div style='background:red;-webkit-background-clip:text;color:transparent'><p class=h>AB</p></div>",
    );
    assert_eq!(red, 0);
    let [_, red] = count(
        "<div style='background:red;-webkit-background-clip:text;color:transparent'><p class=h><b class=v>AB</b></p></div>",
    );
    assert!(red > 0);
}

#[test]
fn scrolled_content_of_a_hidden_box() {
    for (class, has_scrollbar) in [("h", false), ("v", true)] {
        let mut harness = load(&format!(
            "<div class={class} id=s style='overflow:scroll;width:60px;height:60px'><div class=v
            style='background:linear-gradient(green 100px,blue 100px);width:30px;height:200px'></div></div>"
        ));
        harness.wheel_at(10., 10., 0., -100.);
        let image = render(&mut harness);
        assert_eq!(pixel(&image, 5, 5), BLUE);
        assert_eq!(hit(&harness, 5, 5), "v");
        // The scrollbar shows after scrolling
        let thumb = (0..60).rev().find_map(|y| {
            let x = (40..60).rev().find(|&x| pixel(&image, x, y) != WHITE)?;
            Some((x as f32 - 1.0, y as f32 - 4.0))
        });
        assert_eq!(thumb.is_some(), has_scrollbar);
        let offset = |harness: &Harness| {
            let node = harness.node("#s");
            harness.base().get_node(node).unwrap().scroll_offset().y
        };
        let before = offset(&harness);
        let (x, y) = thumb.unwrap_or((56.0, 40.0));
        harness.drag((x, y), (x, y - 20.0), 2);
        assert_eq!(offset(&harness) != before, has_scrollbar, "{class}");
    }
}

struct Random(u32);
impl Random {
    fn next(&mut self, below: usize) -> usize {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.0 >> 16) as usize % below
    }
    fn pick<'a>(&mut self, options: &[&'a str]) -> &'a str {
        options[self.next(options.len())]
    }
}

/// A box: its style without colors and `visibility`, the latter, and its children
struct Item {
    style: String,
    visibility: &'static str,
    children: Vec<Item>,
}

fn random_item(random: &mut Random, depth: usize) -> Item {
    let mut style = String::new();
    for options in [
        &[
            "width:80px;height:40px;",
            "width:60px;",
            "padding:4px;",
            "height:30px;",
            "display:inline-block;width:40px;height:20px;",
        ][..],
        &["", "", "margin:-6px 0 0 9px;", "margin:3px;"],
        &[
            "",
            "",
            "",
            "display:flex;",
            "display:grid;",
            "display:inline;",
            "float:left;",
        ],
        &[
            "",
            "",
            "",
            "position:relative;left:7px;",
            "position:absolute;left:30px;top:8px;",
            "position:relative;z-index:-1;",
            "position:absolute;z-index:2;",
        ],
        &[
            "",
            "",
            "",
            "overflow:hidden;",
            "transform:translate(9px,5px);",
            "opacity:.5;",
            "clip-path:inset(3px);",
        ],
        &[
            "",
            "",
            "border:3px solid;",
            "outline:2px solid;",
            "box-shadow:0 0 0 3px;",
        ],
    ] {
        style += random.pick(options);
    }
    let visibility = ["", "", "hidden", "hidden", "visible"][random.next(5)];
    let count = if depth == 0 { 0 } else { random.next(4) };
    let children = (0..count).map(|_| random_item(random, depth - 1)).collect();
    Item {
        style,
        visibility,
        children,
    }
}

/// With `is_expected`, hidden boxes have no colors and take no events instead
fn write_item(
    html: &mut String,
    item: &Item,
    is_expected: bool,
    parent_hidden: bool,
    index: &mut usize,
) {
    let is_hidden = match item.visibility {
        "hidden" => true,
        "visible" => false,
        _ => parent_hidden,
    };
    *index += 1;
    let hue = *index * 47 % 360;
    let color = if is_expected && is_hidden {
        "color:transparent;pointer-events:none".to_string()
    } else {
        format!("color:hsl({hue} 80% 40%);background:hsl({hue} 80% 60%);pointer-events:auto")
    };
    let visibility = match item.visibility {
        "" => String::new(),
        _ if is_expected => String::new(),
        visibility => format!("visibility:{visibility};"),
    };
    let (n, style) = (*index, &item.style);
    write!(html, "<div class=n{n} style='{style}{visibility}{color}'>").unwrap();
    if n % 3 == 0 {
        html.push_str("ab");
    }
    for child in &item.children {
        write_item(html, child, is_expected, is_hidden, index);
    }
    html.push_str("</div>");
}

#[test]
fn random_nesting() {
    let mut random = Random(7);
    let mut painted = 0;
    for _ in 0..150 {
        let item = random_item(&mut random, 4);
        let [html, expected] = [false, true].map(|is_expected| {
            let mut html = String::new();
            write_item(&mut html, &item, is_expected, false, &mut 0);
            html
        });
        let (mut harness, mut wanted) = (load(&html), load(&expected));
        let (image, wanted_image) = (render(&mut harness), render(&mut wanted));
        painted += usize::from(image.chunks(4).any(|p| p[..3] != WHITE));
        let differs = (0..SIZE.0 * SIZE.1).find(|i| {
            let i = i * 4;
            (0..3).any(|c| image[i + c].abs_diff(wanted_image[i + c]) > 1)
        });
        let at = differs.map(|i| (i % SIZE.0, i / SIZE.0));
        assert_eq!(at, None, "{html}");
        for y in (1..SIZE.1).step_by(7) {
            for x in (1..SIZE.0).step_by(7) {
                assert_eq!(hit(&harness, x, y), hit(&wanted, x, y), "{x} {y} {html}");
            }
        }
    }
    assert!(painted > 75, "{painted}");
}

#[test]
fn a_change_of_visibility() {
    let mut harness = load(
        "<div id=a class=h><div><div id=b><p id=c style='position:absolute;margin:0;width:20px;height:20px;background:green'></p></div></div></div>",
    );
    let [a, b, c] = ["#a", "#b", "#c"].map(|id| harness.node(id));
    let c_style = "position:absolute;margin:0;width:20px;height:20px;background:green;";
    let mut check = |harness: &mut Harness, node, style: &str, wanted: bool| {
        set_style(harness, node, style);
        let image = render(harness);
        assert_eq!(pixel(&image, 5, 5) == GREEN, wanted, "{style}");
        assert_eq!(hit(harness, 5, 5) == "p", wanted, "{style}");
    };
    check(&mut harness, a, "", false);
    check(
        &mut harness,
        c,
        &format!("{c_style}visibility:visible"),
        true,
    );
    check(&mut harness, c, c_style, false);
    check(&mut harness, b, "visibility:visible", true);
    check(&mut harness, b, "", false);
    check(&mut harness, a, "visibility:visible", true);
    check(&mut harness, b, "visibility:hidden", false);
    // An element that is added
    let added = {
        let mut doc = harness.base_mut();
        let mut mutator = doc.mutate();
        let name = QualName::new(None, ns!(html), local_name!("p"));
        let added = mutator.create_element(name, vec![]);
        mutator.append_children(b, &[added]);
        added
    };
    check(
        &mut harness,
        added,
        &format!("{c_style}visibility:visible"),
        true,
    );
    harness.base_mut().mutate().remove_node(added);
    check(&mut harness, a, "", false);
}

/// Hidden content without anything visible in it is not walked
#[test]
fn large_hidden_content_stays_fast() {
    for (name, style, last) in [
        ("hidden", "visibility:hidden", ""),
        (
            "hidden with one visible",
            "visibility:hidden",
            "<div class=v style='height:9px;background:green'></div>",
        ),
        ("visible", "", ""),
    ] {
        let boxes = "<div><b>x</b></div>".repeat(10_000);
        let mut harness = load(&format!(
            "<div style='position:absolute;{style}'>{boxes}{last}</div>"
        ));
        let start = Instant::now();
        for _ in 0..10 {
            render(&mut harness);
        }
        let paint = start.elapsed() / 10;
        let start = Instant::now();
        for x in 0..100 {
            harness.base().hit(x as f32, 50.);
        }
        let hits = start.elapsed() / 100;
        println!("{name}: paint {paint:?}, hit {hits:?}");
        if name == "hidden" {
            assert!(paint < Duration::from_millis(100) && hits < Duration::from_millis(2));
        }
    }
}
