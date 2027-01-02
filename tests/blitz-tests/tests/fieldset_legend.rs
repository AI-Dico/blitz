//! The rendered legend of a `<fieldset>`: the box model, which child it is, how both change, and
//! painting. The expected boxes are those of Chrome, except that the margin before the legend has an
//! effect, as in Firefox and html/rendering/non-replaced-elements/.../legend-block-margins-2.html.
//! <https://html.spec.whatwg.org/multipage/rendering.html#the-fieldset-and-legend-elements>

use anyrender::render_to_buffer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::{BaseDocument, DocumentConfig, NodeId, ScrollBehavior, qual_name};
use blitz_html::{HtmlDocument, HtmlProvider};
use blitz_paint::paint_scene;
use blitz_traits::shell::{ColorScheme, Viewport};
use std::sync::Arc;

const STYLE: &str = "html{background:white} body{margin:0;font-size:0;line-height:0} fieldset{margin:0;border:10px solid;padding:5px;width:200px} legend{padding:0;width:50px;height:40px} p{margin:0} i{display:inline-block;width:10px;height:15px} .c{display:contents}";

fn parse(body: &str) -> HtmlDocument {
    let html = format!("<!DOCTYPE html><style>{STYLE}</style><body>{body}");
    let mut doc = HtmlDocument::from_html(
        &html,
        DocumentConfig {
            viewport: Some(Viewport::new(800, 600, 1.0, ColorScheme::Light)),
            html_parser_provider: Some(Arc::new(HtmlProvider) as _),
            ..Default::default()
        },
    );
    doc.resolve_at_time_origin();
    doc
}

fn id(doc: &HtmlDocument, selector: &str) -> NodeId {
    doc.query_selector(selector).unwrap().expect(selector)
}

/// `x,y,width,height` of the border box of an element
fn rect(doc: &BaseDocument, id: NodeId) -> String {
    let rect = doc.get_client_bounding_rect(id).unwrap();
    [rect.x, rect.y, rect.width, rect.height]
        .map(|value| ((value * 100.0).round() / 100.0).to_string())
        .join(",")
}

/// The border boxes of all elements in the body that have one, in tree order
fn boxes(doc: &HtmlDocument) -> String {
    let all = doc.query_selector_all("body *").unwrap();
    let rects = all
        .into_iter()
        .filter(|&id| doc.get_node(id).unwrap().has_boxes())
        .map(|id| rect(doc, id));
    rects.collect::<Vec<_>>().join(" ")
}

fn check_boxes(cases: &[(&str, &str, &str)]) {
    let mut failures = String::new();
    for (name, html, expected) in cases {
        let boxes = boxes(&parse(html));
        if boxes != *expected {
            failures += &format!("{name}\n  expected {expected}\n  got      {boxes}\n");
        }
    }
    assert!(failures.is_empty(), "\n{failures}");
}

#[test]
fn boxes_are_those_of_chrome() {
    check_boxes(CASES);
}

#[test]
#[ignore = "needs --features blitz-dom/writing-mode"]
fn vertical_boxes_are_those_of_chrome() {
    check_boxes(VERTICAL_CASES);
}

/// Lay out `before`, change it, and compare with a document parsed from the result.
fn check_change(before: &str, change: impl FnOnce(&mut HtmlDocument), after: &str) {
    let mut doc = parse(before);
    change(&mut doc);
    doc.resolve_at_time_origin();
    assert_eq!(boxes(&doc), boxes(&parse(after)), "{before} -> {after}");
}

fn set_style(doc: &mut HtmlDocument, selector: &str, style: &str) {
    let id = id(doc, selector);
    let name = qual_name!("style");
    doc.mutate().set_attribute(id, name, style);
}

const CONTENT: &str = "<p style='height:20px'></p>";

#[test]
fn a_changed_style_moves_the_legend_and_the_content() {
    let html = |fieldset: &str, legend: &str| {
        format!(
            "<fieldset style='{fieldset}'><legend style='{legend}'></legend>{CONTENT}</fieldset>"
        )
    };
    for (selector, fieldset, legend) in [
        ("legend", "", "height:70px"),
        ("legend", "", "height:4px"),
        ("legend", "", "margin-bottom:9px"),
        ("legend", "", "justify-self:center"),
        ("legend", "", "position:relative;top:3px;left:4px"),
        ("legend", "", "display:none"),
        ("legend", "", "float:right"),
        ("legend", "", "position:absolute"),
        ("legend", "", "display:contents"),
        ("fieldset", "border-width:60px", ""),
        ("fieldset", "display:flex", ""),
        ("fieldset", "display:contents", ""),
        ("fieldset", "height:100px", ""),
        ("fieldset", "width:30px", ""),
        ("fieldset", "direction:rtl", ""),
        ("fieldset", "writing-mode:vertical-rl", ""),
    ] {
        let style = format!("{fieldset}{legend}");
        let (from, to) = (html("", ""), html(fieldset, legend));
        check_change(&from, |doc| set_style(doc, selector, &style), &to);
        check_change(&to, |doc| set_style(doc, selector, ""), &from);
    }
}

#[test]
fn an_inner_change_reaches_the_fieldset() {
    let html = |height: u32| {
        format!(
            "<div style='width:auto;float:left'><fieldset style='width:auto'><legend \
             style='width:auto;height:auto'><p id=a style='width:{height}px;height:{height}px'></p>\
             </legend>{CONTENT}</fieldset></div>"
        )
    };
    for (from, to) in [(30, 90), (90, 30), (30, 5)] {
        let style = format!("width:{to}px;height:{to}px");
        check_change(&html(from), |doc| set_style(doc, "#a", &style), &html(to));
    }
}

#[test]
fn another_child_becomes_the_rendered_legend() {
    let one = "<legend id=a style='display:inline'><i></i></legend>";
    let two = "<legend id=b style='display:table-cell;width:70px'><i></i></legend>";
    for (open, close) in [("", ""), ("<div class=c>", "</div>"), ("text", "")] {
        for style in ["", "display:grid", "columns:2"] {
            let html = |inner: &str| {
                format!("<fieldset style='{style}'>{open}{inner}{close}{CONTENT}</fieldset>")
            };
            let both = html(&format!("{one}{two}"));
            // Removed, and inserted again
            let remove = |doc: &mut HtmlDocument| {
                let a = id(doc, "#a");
                doc.mutate().remove_and_drop_node(a);
            };
            check_change(&both, remove, &html(two));
            let insert = |doc: &mut HtmlDocument| {
                let (a, b) = (id(doc, "#a"), id(doc, "#b"));
                doc.mutate().remove_node(a);
                doc.resolve_at_time_origin();
                doc.mutate().insert_nodes_before(b, &[a]);
            };
            check_change(&both, insert, &both);
            // Moved behind the other one
            let swap = |doc: &mut HtmlDocument| {
                let (a, b) = (id(doc, "#a"), id(doc, "#b"));
                doc.mutate().insert_nodes_after(b, &[a]);
            };
            check_change(&both, swap, &html(&format!("{two}{one}")));
            // Restyled
            let float = |doc: &mut HtmlDocument| set_style(doc, "#a", "float:left");
            let floated = one.replace("display:inline", "float:left");
            check_change(&both, float, &html(&format!("{floated}{two}")));
            // Moved out of the fieldset and into it
            let outside = format!("<div id=o>{one}</div>{}", html(two));
            let inside = format!("<div id=o></div>{both}");
            let into = |doc: &mut HtmlDocument| {
                let (a, b) = (id(doc, "#a"), id(doc, "#b"));
                doc.mutate().insert_nodes_before(b, &[a]);
            };
            check_change(&outside, into, &inside);
            let out = |doc: &mut HtmlDocument| {
                let (a, o) = (id(doc, "#a"), id(doc, "#o"));
                doc.mutate().append_children(o, &[a]);
            };
            check_change(&inside, out, &outside);
        }
    }
}

/// css/css-display/display-contents-dynamic-fieldset-legend-001.html
#[test]
fn display_contents_changes_which_legend_is_rendered() {
    let one = "<legend><i></i></legend>";
    let two = "<legend style='width:70px'><i></i></legend>";
    let id = "id=t style='@'";
    for html in [
        format!("<fieldset><fieldset {id}>{one}</fieldset></fieldset>"),
        format!("<fieldset>{two}<fieldset {id}>{one}</fieldset></fieldset>"),
        format!("<fieldset><fieldset {id}>{one}</fieldset>{two}</fieldset>"),
        format!(
            "<fieldset><fieldset class=c><legend {id}><i></i></legend>{two}</fieldset></fieldset>"
        ),
        format!("<fieldset>{two}<div class=c><legend {id}><i></i></legend></div></fieldset>"),
        format!("<fieldset><legend {id}>{one}</legend>{two}</fieldset>"),
        format!("<fieldset><div {id}>{one}</div>{two}</fieldset>"),
        format!("<fieldset><div class=c><div {id}>a{one}b</div></div>{two}</fieldset>"),
        format!("<fieldset style='display:flex'><div {id}>a{one}b</div>{two}</fieldset>"),
    ] {
        let styles = ["", "display:contents", "display:none"];
        for (from, to) in [(0, 1), (1, 0), (1, 2), (2, 1), (0, 2), (2, 0)] {
            let (from, to) = (styles[from], styles[to]);
            let change = |doc: &mut HtmlDocument| set_style(doc, "#t", to);
            check_change(&html.replace('@', from), change, &html.replace('@', to));
        }
    }
}

#[test]
fn a_legend_that_is_no_longer_rendered_is_laid_out_again() {
    let cell = "<legend id=b style='display:table-cell;vertical-align:bottom'><i></i></legend>";
    let html = |first: &str| format!("<fieldset>{first}{cell}</fieldset>");
    let hidden = html("<legend id=a style='display:none'></legend>");
    let shown = html("<legend id=a style=''></legend>");
    check_change(&hidden, |doc| set_style(doc, "#a", ""), &shown);
    check_change(&shown, |doc| set_style(doc, "#a", "display:none"), &hidden);
}

#[test]
fn a_new_width_wraps_the_legend_again() {
    let html = "<fieldset style='width:auto'><legend style='width:auto;height:auto'>\
                <i style='width:300px'></i><i style='width:300px'></i></legend><p></p></fieldset>";
    let mut doc = parse(html);
    assert_eq!(rect(&doc, id(&doc, "legend")), "15,0,600,15");
    for (width, legend, height) in [(500, "15,0,470,30", 50), (800, "15,0,600,15", 35)] {
        doc.set_viewport(Viewport::new(width, 600, 1.0, ColorScheme::Light));
        doc.resolve_at_time_origin();
        assert_eq!(rect(&doc, id(&doc, "legend")), legend);
        let fieldset = format!("0,0,{width},{height}");
        assert_eq!(rect(&doc, id(&doc, "fieldset")), fieldset);
    }
}

#[test]
fn a_scrolled_fieldset_leaves_its_legend_in_place() {
    let mut doc = parse(
        "<fieldset style='position:relative;overflow:scroll;height:200px'><legend><p \
         style='position:absolute;top:0;left:0;width:5px;height:5px'></p></legend>\
         <div style='height:400px'></div></fieldset>",
    );
    let fieldset = id(&doc, "fieldset");
    assert_eq!(doc.get_node(fieldset).unwrap().client_height(), 210.0);
    assert_eq!(doc.get_node(fieldset).unwrap().scroll_height(), 410.0);
    doc.scroll_to(fieldset, 0.0, 9999.0, ScrollBehavior::Instant);
    doc.resolve_at_time_origin();
    assert_eq!(doc.get_node(fieldset).unwrap().scroll_offset().y, 230.0);
    let rects = ["legend", "legend p", "div"].map(|selector| rect(&doc, id(&doc, selector)));
    assert_eq!(rects, ["15,0,50,40", "10,10,5,5", "15,-185,200,400"]);
    let hit = |x, y| doc.hit(x, y).unwrap().node_id;
    assert_eq!(hit(40.0, 20.0), id(&doc, "legend"));
    assert_eq!(hit(12.0, 12.0), id(&doc, "legend p"));
    assert_eq!(hit(40.0, 60.0), id(&doc, "div"));
    assert_eq!(hit(100.0, 20.0), fieldset);
}

#[test]
fn a_legend_is_overflow_of_the_fieldset_but_not_of_its_content() {
    for (legend, width) in [
        (
            "<legend><p style='width:300px;height:9px'></p></legend>",
            315.0,
        ),
        (
            "<legend style='overflow:hidden'><p style='width:300px;height:9px'></p></legend>",
            100.0,
        ),
        (
            "<legend><p style='position:absolute;top:0;left:300px;width:9px;height:9px'></p></legend>",
            319.0,
        ),
    ] {
        let style = "position:relative;width:20px;min-width:0";
        let doc = parse(&format!(
            "<div style='width:100px;height:100px;overflow:hidden'><fieldset style='{style}'>{legend}\
             </fieldset></div><fieldset id=s style='{style};overflow:hidden'>{legend}</fieldset>"
        ));
        let scroll_width = |selector| doc.get_node(id(&doc, selector)).unwrap().scroll_width();
        let widths = [scroll_width("div"), scroll_width("#s")];
        assert_eq!(widths, [width, 30.0], "{legend}");
    }
}

#[test]
fn a_reversed_column_scrolls_up_to_all_of_the_content() {
    let column = "display:flex;flex-direction:column-reverse;overflow:hidden";
    for (html, top) in [
        (
            format!(
                "<fieldset id=s style='height:200px;{column}'><legend></legend>\
                 <p style='flex:none;height:400px'></p></fieldset>"
            ),
            -230.0,
        ),
        (
            format!(
                "<div id=s style='height:80px;{column}'><fieldset style='flex:none'><legend>\
                 </legend><p style='margin-top:-100px;height:120px'></p></fieldset></div>"
            ),
            -55.0,
        ),
    ] {
        let mut doc = parse(&html);
        let scroller = id(&doc, "#s");
        doc.scroll_to(scroller, 0.0, -9999.0, ScrollBehavior::Instant);
        let offset = doc.get_node(scroller).unwrap().scroll_offset().y;
        assert_eq!(offset, top, "{html}");
    }
}

#[test]
fn content_over_the_legend_is_hit_unless_it_is_clipped() {
    for (style, target) in [("", "p"), ("overflow:hidden", "legend")] {
        let doc = parse(&format!(
            "<fieldset style='{style}'><legend></legend><p style='margin-top:-45px;height:99px'></p>"
        ));
        let hit = doc.hit(40.0, 20.0).unwrap().node_id;
        assert_eq!(hit, id(&doc, target), "{style}");
    }
    // Beside the fieldset, too
    for (style, is_hit) in [("", true), ("overflow:hidden", false)] {
        let doc = parse(&format!(
            "<fieldset style='min-width:0;{style}'><legend></legend><p style='width:400px;height:99px'></p>"
        ));
        let hit = doc.hit(300.0, 60.0).map(|it| it.node_id);
        assert_eq!(hit == Some(id(&doc, "p")), is_hit, "{style}");
    }
}

#[test]
fn an_inline_fieldset_has_a_width() {
    let doc = parse("<fieldset style='display:inline;width:33px'><legend></legend></fieldset>");
    let width = doc.resolved_style_value(id(&doc, "fieldset"), "width");
    assert_eq!(width, "50px");
}

struct Pixels(Vec<u8>);

impl Pixels {
    fn of(doc: &mut HtmlDocument) -> Self {
        Self(render_to_buffer::<VelloCpuImageRenderer, _>(
            |scene| paint_scene(scene, doc.as_mut(), 1.0, 300, 200, 0, 0),
            300,
            200,
        ))
    }

    /// The colors at some points, by their initials
    fn at(&self, points: &[(usize, usize)]) -> String {
        let name = |&(x, y): &(usize, usize)| match self.0[(y * 300 + x) * 4..][..3] {
            [0, 0, 0] => 'k',
            [255, 0, 0] => 'r',
            [0, 255, 0] => 'g',
            [0, 0, 255] => 'b',
            [255, 255, 255] => 'w',
            _ => '?',
        };
        points.iter().map(name).collect()
    }
}

#[test]
fn the_border_starts_at_the_middle_of_the_legend_and_leaves_it_out() {
    for (legend, gap, moved) in [
        ("", 20, 20),
        ("transform:translate(100px)", 20, 120),
        ("position:relative;left:100px", 20, 120),
        ("margin-left:100px", 120, 120),
    ] {
        let mut doc = parse(&format!(
            "<fieldset style='background:lime'><legend style='{legend}'>\
             <p style='width:20px;height:10px;background:red'></p></legend></fieldset>"
        ));
        let pixels = Pixels::of(&mut doc);
        // Above the border, on it, and below it. Beside the legend, where it is painted, in the gap.
        let points = |x: usize| [(x, 5), (x, 20), (x, 30), (x, 55)];
        assert_eq!(pixels.at(&points(200)), "wkgk", "{legend}");
        assert_eq!(pixels.at(&[(moved, 5)]), "r", "{legend}");
        assert_eq!(
            pixels.at(&[(gap + 25, 5), (gap + 25, 20)]),
            "wg",
            "{legend}"
        );
        assert_eq!(
            pixels.at(&[(gap - 7, 20), (gap + 46, 20)]),
            "kk",
            "{legend}"
        );
    }
}

#[test]
fn the_gap_does_not_follow_a_relative_position() {
    for (dir, legend) in [
        ("rtl", "right:9px;left:90px"),
        ("ltr", "right:90px;left:9px"),
    ] {
        let mut doc = parse(&format!(
            "<fieldset dir={dir}><legend align=center style='position:relative;{legend}'></legend>"
        ));
        let points = [(88, 20), (92, 20), (138, 20), (142, 20)];
        assert_eq!(Pixels::of(&mut doc).at(&points), "kwwk", "{dir}");
    }
}

#[test]
fn the_gap_is_as_deep_as_the_border() {
    let html = "<fieldset style='border-width:50px'><legend style='height:20px'></legend>";
    let pixels = Pixels::of(&mut parse(html));
    assert_eq!(pixels.at(&[(80, 1), (80, 48), (50, 48), (110, 48)]), "wwkk");
}

#[test]
fn a_legend_is_painted_once_and_below_the_content() {
    for overflow in ["visible", "hidden"] {
        let mut doc = parse(&format!(
            "<fieldset style='overflow:{overflow};height:100px'><legend><p \
             style='width:100px;height:90px;background:rgba(0,0,0,.5)'></p></legend>\
             <p style='width:50px;height:20px;background:lime'></p></fieldset>"
        ));
        let pixels = Pixels::of(&mut doc);
        assert_eq!(pixels.at(&[(40, 50)]), "g", "{overflow}");
        for y in [30, 80] {
            let value = pixels.0[(y * 300 + 90) * 4];
            assert!((126..=129).contains(&value), "{overflow} {y}: {value}");
        }
    }
}

#[test]
fn what_is_positioned_in_the_legend_is_painted_above_the_content() {
    for style in ["", "overflow:hidden", "contain:paint"] {
        for (legend, child, color) in [
            ("position:relative", "", "r"),
            ("", "position:absolute", "r"),
            ("", "position:relative;z-index:-1", "g"),
        ] {
            let mut doc = parse(&format!(
                "<fieldset style='position:relative;z-index:0;{style}'><legend style='{legend}'>\
                 <p style='width:50px;height:90px;background:red;{child}'></p></legend>\
                 <p style='height:20px;background:lime'></p></fieldset>"
            ));
            let colors = Pixels::of(&mut doc).at(&[(40, 50), (100, 50), (40, 20)]);
            assert_eq!(colors, format!("{color}gr"), "{style}, {legend}{child}");
        }
    }
}

#[test]
fn the_z_index_orders_the_legend_and_the_content() {
    let mut doc = parse(
        "<fieldset style='position:relative;z-index:0'><legend style='position:relative'>\
         <p style='height:90px;background:red'></p></legend>\
         <p style='position:relative;z-index:1;height:20px;background:lime'></p></fieldset>",
    );
    assert_eq!(Pixels::of(&mut doc).at(&[(40, 20), (40, 50)]), "rg");
}

#[test]
fn margins_of_the_legend_move_the_border() {
    for (margin, border_start) in [
        ("10px 0 0", 25),
        ("-10px 0 0", 5),
        ("-28px 0 0", 0),
        ("0 0 -28px", 2),
        ("0 0 -40px", 0),
        ("0 0 9px", 15),
    ] {
        let mut doc = parse(&format!(
            "<fieldset><legend style='margin:{margin}'></legend>"
        ));
        let pixels = Pixels::of(&mut doc);
        let start = (0..60).find(|&y| pixels.at(&[(200, y)]) == "k");
        assert_eq!(start, Some(border_start), "{margin}");
    }
}

#[test]
fn a_list_item_fieldset_has_no_marker() {
    let mut doc = parse(
        "<fieldset style='display:list-item;margin-left:60px;font-size:30px;line-height:1'>a",
    );
    let pixels = Pixels::of(&mut doc);
    let is_white = |x| (0..60).all(|y| pixels.at(&[(x, y)]) == "w");
    assert!((0..60).all(is_white));
}

#[test]
fn a_rounded_border_and_a_shadow_start_at_the_middle_of_the_legend() {
    let mut doc = parse(
        "<fieldset style='background:lime;border-radius:30px;box-shadow:0 0 0 5px blue;margin:10px'>\
         <legend style='margin-left:50px'></legend></fieldset>",
    );
    let pixels = Pixels::of(&mut doc);
    assert_eq!(
        pixels.at(&[(200, 18), (200, 22), (200, 30), (100, 30)]),
        "wbkg"
    );
    assert_eq!(pixels.at(&[(16, 30), (12, 50)]), "bk");
}

#[test]
fn only_the_content_is_clipped() {
    for (scroll, content) in [(0.0, "g"), (30.0, "b")] {
        let mut doc = parse(
            "<fieldset style='overflow:hidden;height:100px;border-color:red'><legend>\
             <p style='height:40px;width:250px;background:blue'></p></legend>\
             <div style='position:relative;margin:-50px;height:85px;background:lime'></div>\
             <div style='margin-top:50px;height:100px;background:blue'></div></fieldset>",
        );
        let fieldset = id(&doc, "fieldset");
        doc.scroll_to(fieldset, 0.0, scroll, ScrollBehavior::Instant);
        doc.resolve_at_time_origin();
        let pixels = Pixels::of(&mut doc);
        // The legend, also past the fieldset, then the content below it and not over the border
        assert_eq!(
            pixels.at(&[(20, 5), (100, 20), (240, 20), (260, 35)]),
            "bbbb"
        );
        assert_eq!(pixels.at(&[(100, 70)]), content, "{scroll}");
        assert_eq!(pixels.at(&[(5, 60), (225, 60), (100, 125)]), "rrr");
    }
}

#[test]
#[ignore = "needs --features blitz-dom/writing-mode"]
fn the_border_of_a_vertical_fieldset_has_the_gap_on_its_side() {
    for (mode, side, other) in [("vertical-rl", 110, 5), ("vertical-lr", 20, 125)] {
        let mut doc = parse(&format!(
            "<fieldset style='writing-mode:{mode};width:100px;height:100px'>\
             <legend style='width:40px;height:50px'></legend></fieldset>"
        ));
        let points = [(side, 40), (side, 90), (other, 40), (other, 90)];
        assert_eq!(Pixels::of(&mut doc).at(&points), "wkkk", "{mode}");
    }
}

#[test]
fn the_legend_is_not_part_of_the_aligned_content() {
    for display in ["block", "grid", "flex;flex-wrap:wrap"] {
        for align in ["center", "end"] {
            let doc = parse(&format!(
                "<fieldset style='display:{display};align-content:{align};height:200px'>\
                 <legend></legend><p style='height:20px'></p></fieldset>"
            ));
            let top = if align == "center" { 120 } else { 195 };
            let content = rect(&doc, id(&doc, "p"));
            assert_eq!(rect(&doc, id(&doc, "legend")), "15,0,50,40", "{display}");
            assert!(
                content.starts_with(&format!("15,{top},")),
                "{display}, {align}: {content}"
            );
        }
    }
}

/// css/css-grid/subgrid/independent-formatting-context-fieldset.html, and the grid container is the
/// box below the legend if there is one
#[test]
fn a_fieldset_with_a_legend_is_not_a_subgrid() {
    for (legend, first, second) in [
        ("", "15,15,85,20", "100,15,85,20"),
        ("<legend></legend>", "15,45,170,20", "15,65,170,20"),
    ] {
        let doc = parse(&format!(
            "<div style='display:grid;grid-template-columns:100px 100px'><fieldset \
             style='display:grid;grid-column:span 2;grid-template-columns:subgrid;width:auto'>\
             {legend}<p id=a style='height:20px'></p><p id=b style='height:20px'></p></fieldset></div>"
        ));
        let rects = ["#a", "#b"].map(|selector| rect(&doc, id(&doc, selector)));
        assert_eq!(rects, [first, second], "{legend}");
    }
}

#[test]
fn clipped_content_is_not_hit_above_its_area() {
    for (overflow, target) in [
        ("clip", "legend"),
        ("visible clip", "legend"),
        ("clip visible", "p"),
        ("hidden", "legend"),
    ] {
        let doc = parse(&format!(
            "<fieldset style='overflow:{overflow}'><legend></legend>\
             <p style='position:relative;top:-45px;height:60px'></p></fieldset>"
        ));
        let hit = |x, y| doc.hit(x, y).unwrap().node_id;
        assert_eq!(hit(40.0, 20.0), id(&doc, target), "{overflow}");
        assert_eq!(hit(40.0, 50.0), id(&doc, "p"), "{overflow}");
    }
}

#[test]
fn sticky_content_stays_below_the_legend() {
    let mut doc = parse(
        "<fieldset style='height:100px;overflow:auto'><legend></legend>\
         <p style='position:sticky;top:0;height:20px'></p><div style='height:300px'></div>\
         <p id=b style='position:sticky;bottom:0;height:20px'></p></fieldset>",
    );
    let fieldset = id(&doc, "fieldset");
    for scroll in [10.0, 60.0] {
        doc.scroll_to(fieldset, 0.0, scroll, ScrollBehavior::Instant);
        doc.resolve_at_time_origin();
        assert_eq!(rect(&doc, id(&doc, "p")), "15,40,200,20", "{scroll}");
        assert_eq!(rect(&doc, id(&doc, "#b")), "15,100,200,20", "{scroll}");
    }
}

/// The paint order of overlapping children does not depend on whether the content is clipped
#[test]
fn a_clipping_fieldset_keeps_the_stacking_order() {
    let boxes = |legend: &str, first: &str, second: &str, clip: &str| {
        format!(
            "<fieldset style='position:relative;z-index:0;{clip}'><legend style='position:relative;\
             top:30px;height:40px;background:red;{legend}'></legend><p style='height:40px;\
             background:lime;{first}'></p><p style='height:40px;margin-top:-40px;width:30px;\
             background:blue;{second}'></p></fieldset>"
        )
    };
    for legend in ["", "z-index:1", "z-index:-1"] {
        for first in [
            "",
            "position:relative",
            "position:relative;z-index:1",
            "position:relative;z-index:-1",
        ] {
            for second in ["", "position:relative;z-index:2"] {
                // Where all three, two and one of them are
                let points = [(20, 50), (50, 50), (100, 50), (20, 80), (50, 35)];
                let colors = ["", "overflow:hidden", "contain:paint"].map(|clip| {
                    let mut doc = parse(&boxes(legend, first, second, clip));
                    Pixels::of(&mut doc).at(&points)
                });
                let case = format!("{legend}, {first}, {second}");
                assert_eq!(colors[0], colors[1], "{case}");
                assert_eq!(colors[0], colors[2], "{case}");
            }
        }
    }
}

#[test]
#[ignore = "needs --features blitz-dom/writing-mode"]
fn a_scrolled_vertical_fieldset_leaves_its_legend_in_place() {
    for (mode, scroll) in [("vertical-lr", 30.0), ("vertical-rl", -30.0)] {
        let mut doc = parse(&format!(
            "<fieldset style='writing-mode:{mode};width:100px;height:150px;overflow:auto'>\
             <legend style='width:40px;height:50px'><p style='width:9px;height:9px'></p></legend>\
             <div style='width:300px'></div></fieldset>"
        ));
        let rects = |doc: &HtmlDocument| {
            ["legend", "legend p", "div"].map(|selector| rect(doc, id(doc, selector)))
        };
        let before = rects(&doc);
        let fieldset = id(&doc, "fieldset");
        doc.scroll_to(fieldset, scroll, 0.0, ScrollBehavior::Instant);
        doc.resolve_at_time_origin();
        let after = rects(&doc);
        assert_eq!(before[..2], after[..2], "{mode}");
        assert_ne!(before[2], after[2], "{mode}");
    }
}

#[test]
fn nested_and_many_fieldsets_take_linear_time() {
    let nest = |style: &str, levels: usize| {
        let open = format!("<fieldset style='{style}'><legend style='width:auto'><i></i></legend>");
        format!(
            "{}{CONTENT}{}",
            open.repeat(levels),
            "</fieldset>".repeat(levels)
        )
    };
    let time = |html: &str| {
        let start = std::time::Instant::now();
        parse(html);
        start.elapsed()
    };
    for style in [
        "width:auto",
        "width:auto;float:left",
        "width:auto;display:flex",
        "width:auto;display:inline-grid",
        "width:auto;height:90%;overflow:hidden",
    ] {
        let elapsed = time(&nest(style, 25));
        println!("25 levels, {style}: {elapsed:?}");
        assert!(elapsed.as_secs() < 5, "{style}: {elapsed:?}");
    }
    let elapsed = time(&nest("", 1).repeat(5000));
    println!("5000 siblings: {elapsed:?}");
    assert!(elapsed.as_secs() < 30, "{elapsed:?}");
    let children = format!(
        "<fieldset>{}<legend></legend></fieldset>",
        CONTENT.repeat(20000)
    );
    let elapsed = time(&children);
    println!("20000 children: {elapsed:?}");
    assert!(elapsed.as_secs() < 30, "{elapsed:?}");
}

/// Name, HTML, and the boxes in it
const CASES: &[(&str, &str, &str)] = &[
    (
        "auto",
        r#"<fieldset><legend></legend><p style="height:20px"></p></fieldset>"#,
        "0,0,230,80 15,0,50,40 15,45,200,20",
    ),
    (
        "content-box height",
        r#"<fieldset style="height:100px"><legend></legend><p style="height:50%"></p></fieldset>"#,
        "0,0,230,130 15,0,50,40 15,45,200,35",
    ),
    (
        "border-box height",
        r#"<fieldset style="box-sizing:border-box;height:100px"><legend></legend><p style="height:50%"></p></fieldset>"#,
        "0,0,200,100 15,0,50,40 15,45,170,20",
    ),
    (
        "height smaller than the legend",
        r#"<fieldset style="height:20px"><legend style="height:80px"></legend><p style="height:100%"></p></fieldset>"#,
        "0,0,230,100 15,0,50,80 15,85,200,0",
    ),
    (
        "min-height",
        r#"<fieldset style="min-height:100px"><legend></legend><p style="height:20px"></p></fieldset>"#,
        "0,0,230,130 15,0,50,40 15,45,200,20",
    ),
    (
        "max-height",
        r#"<fieldset style="max-height:60px"><legend></legend><p style="height:100px"></p></fieldset>"#,
        "0,0,230,90 15,0,50,40 15,45,200,100",
    ),
    (
        "percentage height",
        r#"<div style="height:200px"><fieldset style="height:50%"><legend style="height:80%"></legend><p style="height:100%"></p></fieldset></div>"#,
        "0,0,800,200 0,0,230,130 15,0,50,80 15,85,200,30",
    ),
    (
        "aspect ratio",
        r#"<fieldset style="aspect-ratio:1/1"><legend></legend><p style="height:50%"></p></fieldset>"#,
        "0,0,230,230 15,0,50,40 15,45,200,85",
    ),
    (
        "stretched flex item",
        r#"<div style="display:flex;width:400px;height:200px"><fieldset style="flex:1"><legend></legend><p style="height:100%"></p></fieldset></div>"#,
        "0,0,400,200 0,0,400,200 15,0,50,40 15,45,370,140",
    ),
    (
        "legend lower than the border",
        r#"<fieldset style="border-width:50px"><legend style="height:20px"></legend><p style="height:20px"></p></fieldset>"#,
        "0,0,310,130 55,15,50,20 55,55,200,20",
    ),
    (
        "margins of a tall legend",
        r#"<fieldset><legend style="margin:7px 0 13px"></legend><p style="height:20px"></p></fieldset>"#,
        "0,0,230,100 15,7,50,40 15,65,200,20",
    ),
    (
        "margins inside the border",
        r#"<fieldset style="border-width:50px"><legend style="height:20px;margin:17px 0 13px"></legend><p style="height:20px"></p></fieldset>"#,
        "0,0,310,130 55,17,50,20 55,55,200,20",
    ),
    (
        "bottom margin past the border",
        r#"<fieldset style="border-width:50px"><legend style="height:20px;margin:17px 0 23px"></legend><p style="height:20px"></p></fieldset>"#,
        "0,0,310,140 55,17,50,20 55,65,200,20",
    ),
    (
        "negative margins",
        r#"<fieldset><legend style="margin:-30px 0 -10px"></legend><p style="height:20px"></p></fieldset>"#,
        "0,0,230,50 15,-20,50,40 15,15,200,20",
    ),
    (
        "position relative",
        r#"<fieldset><legend style="position:relative;left:10%;top:5px"></legend><p style="height:20px"></p></fieldset>"#,
        "0,0,230,80 35,5,50,40 15,45,200,20",
    ),
    (
        "percentages",
        r#"<fieldset><legend style="width:50%;margin:10%"></legend><p style="height:20px"></p></fieldset>"#,
        "0,0,230,120 35,20,100,40 15,85,200,20",
    ),
    (
        "auto margins",
        r#"<fieldset><legend style="margin:0 15px 0 auto"></legend></fieldset>"#,
        "0,0,230,60 150,0,50,40",
    ),
    (
        "align=center",
        r#"<fieldset><legend align=center></legend></fieldset>"#,
        "0,0,230,60 90,0,50,40",
    ),
    (
        "align=RIGHT",
        r#"<fieldset><legend align=RIGHT></legend></fieldset>"#,
        "0,0,230,60 165,0,50,40",
    ),
    (
        "justify-self: center",
        r#"<fieldset><legend style="justify-self:center"><p style="width:30px"></p></legend></fieldset>"#,
        "0,0,230,60 90,0,50,40 90,0,30,0",
    ),
    (
        "justify-self: end",
        r#"<fieldset><legend style="justify-self:end"><p style="width:30px"></p></legend></fieldset>"#,
        "0,0,230,60 165,0,50,40 165,0,30,0",
    ),
    (
        "justify-self: stretch",
        r#"<fieldset><legend style="justify-self:stretch;width:auto"><p style="width:30px"></p></legend></fieldset>"#,
        "0,0,230,60 15,0,30,40 15,0,30,0",
    ),
    (
        "auto margins and align",
        r#"<fieldset><legend align=right style="margin:0 auto"></legend></fieldset>"#,
        "0,0,230,60 90,0,50,40",
    ),
    (
        "align=center overflows",
        r#"<fieldset style="width:20px;min-width:0"><legend align=center></legend></fieldset>"#,
        "0,0,50,60 15,0,50,40",
    ),
    (
        "centered fieldset",
        r#"<center><fieldset><legend></legend></fieldset></center>"#,
        "0,0,800,60 285,0,230,60 300,0,50,40",
    ),
    (
        "justify-items",
        r#"<fieldset style="justify-items:center"><legend></legend></fieldset>"#,
        "0,0,230,60 15,0,50,40",
    ),
    (
        "right to left",
        r#"<fieldset dir=rtl><legend style="margin-right:3px"></legend><p style="height:20px"></p></fieldset>"#,
        "0,0,230,80 162,0,50,40 15,45,200,20",
    ),
    (
        "right to left, align=left",
        r#"<fieldset dir=rtl><legend align=left></legend></fieldset>"#,
        "0,0,230,60 15,0,50,40",
    ),
    (
        "legend of the other direction",
        r#"<fieldset><legend dir=rtl></legend></fieldset>"#,
        "0,0,230,60 15,0,50,40",
    ),
    (
        "shrink to fit",
        r#"<fieldset><legend style="width:auto"><p style="width:30px;height:5px"></p></legend></fieldset>"#,
        "0,0,230,60 15,0,30,40 15,0,30,5",
    ),
    (
        "legend wraps",
        r#"<fieldset style="width:25px"><legend style="width:auto;height:auto"><i></i><i></i><i></i></legend><p style="height:20px"></p></fieldset>"#,
        "0,0,55,70 15,0,25,30 15,0,10,15 25,0,10,15 15,15,10,15 15,35,25,20",
    ),
    (
        "float as wide as its legend",
        r#"<fieldset style="width:auto;float:left"><legend style="width:150px;margin:0 4px"></legend><p style="height:20px"></p></fieldset>"#,
        "0,0,188,80 19,0,150,40 15,45,158,20",
    ),
    (
        "min-content as wide as its legend",
        r#"<fieldset style="width:0"><legend style="width:150px;margin:0 4px"></legend><p style="height:20px"></p></fieldset>"#,
        "0,0,188,80 19,0,150,40 15,45,158,20",
    ),
    (
        "min-width overridden",
        r#"<fieldset style="width:10px;min-width:0"><legend style="width:150px"></legend><p style="height:20px"></p></fieldset>"#,
        "0,0,40,80 15,0,150,40 15,45,10,20",
    ),
    (
        "inline flex as wide as its legend",
        r#"<fieldset style="width:auto;display:inline-flex"><legend style="width:150px"></legend><p style="width:20px;height:20px"></p></fieldset>"#,
        "0,0,180,80 15,0,150,40 15,45,20,20",
    ),
    (
        "flex",
        r#"<fieldset style="display:flex;height:100px;gap:10px;align-items:center"><p style="width:30px;height:20px"></p><legend></legend><p style="flex:1;height:50%"></p></fieldset>"#,
        "0,0,230,130 15,70,30,20 15,0,50,40 55,62.5,160,35",
    ),
    (
        "column flex",
        r#"<fieldset style="display:flex;flex-direction:column;height:200px"><p style="height:20px"></p><legend align=center></legend><p style="flex:1"></p></fieldset>"#,
        "0,0,230,230 15,45,200,20 90,0,50,40 15,65,200,150",
    ),
    (
        "grid",
        r#"<fieldset style="display:grid;height:100px;grid-template:20px 1fr/1fr 1fr"><p></p><legend></legend><p></p><p></p></fieldset>"#,
        "0,0,230,130 15,45,100,20 15,0,50,40 115,45,100,20 15,65,100,50",
    ),
    (
        "columns",
        r#"<fieldset style="columns:2;column-gap:0"><legend></legend><p style="height:20px"></p><p style="height:20px"></p></fieldset>"#,
        "0,0,230,80 15,0,50,40 15,45,100,20 115,45,100,20",
    ),
    (
        "block formatting context",
        r#"<div style="float:left;width:50px;height:50px"></div><fieldset style="width:auto;border:0;padding:0"><p style="float:left;width:60px;height:60px"></p></fieldset>"#,
        "0,0,50,50 50,0,750,60 50,0,60,60",
    ),
    (
        "margins of the content",
        r#"<fieldset style="border:0;padding:0"><legend></legend><p style="margin:15px 0;height:10px"></p></fieldset>"#,
        "0,0,200,80 0,0,50,40 0,55,200,10",
    ),
    (
        "text around the legend",
        r#"<fieldset><i></i><legend></legend><i></i></fieldset>"#,
        "0,0,230,75 15,45,10,15 15,0,50,40 25,45,10,15",
    ),
    (
        "absolutely positioned",
        r#"<fieldset style="position:relative;height:100px"><legend><p style="position:absolute;left:0;top:0;width:5px;height:5px"></p><p style="position:absolute;right:0;bottom:0;width:5px;height:50%"></p><p style="position:absolute;width:5px;height:5px"></p></legend><p style="position:absolute;left:0;top:0;width:5px;height:5px"></p><p style="position:absolute;right:0;bottom:0;width:5px;height:50%"></p><p style="position:absolute;width:5px;height:5px"></p></fieldset>"#,
        "0,0,230,130 15,0,50,40 10,10,5,5 215,65,5,55 15,0,5,5 10,40,5,5 215,80,5,40 15,45,5,5",
    ),
    (
        "nested",
        r#"<fieldset><legend></legend><fieldset style="width:auto"><legend></legend><p style="height:20px"></p></fieldset></fieldset>"#,
        "0,0,230,140 15,0,50,40 15,45,200,80 30,45,50,40 30,90,170,20",
    ),
    (
        "second legend",
        r#"<fieldset><legend></legend><legend style="width:auto;height:20px"></legend></fieldset>"#,
        "0,0,230,80 15,0,50,40 15,45,200,20",
    ),
    (
        "floated and absolute legends",
        r#"<fieldset><legend style="float:left"></legend><legend style="position:absolute"></legend><legend style="display:none"></legend><legend style="width:60px"></legend></fieldset>"#,
        "0,0,230,100 15,45,50,40 15,45,50,40 15,0,60,40",
    ),
    (
        "display: contents",
        r#"<fieldset><div class=c><i></i><legend class=c><legend></legend></legend><i></i></div><legend style="height:5px"></legend></fieldset>"#,
        "0,0,230,80 15,45,10,15 15,0,50,40 25,45,10,15 15,60,50,5",
    ),
    (
        "legend of a child",
        r#"<fieldset><div><legend></legend></div></fieldset>"#,
        "0,0,230,70 15,15,200,40 15,15,50,40",
    ),
    (
        "legend of display: contents",
        r#"<fieldset class=c><legend style="width:auto"></legend></fieldset>"#,
        "0,0,800,40",
    ),
    (
        "table-cell fieldset",
        r#"<fieldset style="display:table-cell;width:auto"><legend></legend><p style="height:20px"></p></fieldset>"#,
        "0,0,800,80 15,0,50,40 15,45,770,20",
    ),
    (
        "inline fieldset",
        r#"<fieldset style="display:inline;width:auto"><legend></legend><p style="height:20px"></p></fieldset>"#,
        "0,0,80,80 15,0,50,40 15,45,50,20",
    ),
    (
        "inline-table fieldset",
        r#"<fieldset style="display:inline-table;width:auto"><legend></legend><p style="height:20px"></p></fieldset>"#,
        "0,0,80,80 15,0,50,40 15,45,50,20",
    ),
    (
        "inline legend",
        r#"<fieldset><legend style="display:inline;margin:4px"></legend><p style="height:20px"></p></fieldset>"#,
        "0,0,230,88 19,4,50,40 15,53,200,20",
    ),
    (
        "table-cell legend",
        r#"<fieldset><legend style="display:table-cell;margin:4px"></legend><p style="height:20px"></p></fieldset>"#,
        "0,0,230,88 19,4,50,40 15,53,200,20",
    ),
    (
        "table legend",
        r#"<fieldset><legend style="display:inline-table;margin:4px;width:auto;height:auto"><div style="display:table-cell;width:30px;height:20px"></div></legend><p style="height:20px"></p></fieldset>"#,
        "0,0,230,68 19,4,30,20 19,4,30,20 15,33,200,20",
    ),
    (
        "flex legend in a grid",
        r#"<fieldset style="display:grid"><legend style="display:inline-flex;width:auto"><p style="width:30px"></p><p style="width:30px"></p></legend><p style="height:20px"></p></fieldset>"#,
        "0,0,230,80 15,0,60,40 15,0,30,40 45,0,30,40 15,45,200,20",
    ),
    (
        "baseline of the content",
        r#"<i style="height:100px"></i><fieldset style="display:inline-block"><legend><i></i></legend><i></i></fieldset>"#,
        "0,0,10,100 10,40,230,75 25,40,50,40 25,40,10,15 25,85,10,15",
    ),
    (
        "no baseline of the legend",
        r#"<i style="height:100px"></i><fieldset style="display:inline-block"><legend><i></i></legend></fieldset>"#,
        "0,0,10,100 10,40,230,60 25,40,50,40 25,40,10,15",
    ),
    (
        "baseline in flex",
        r#"<div style="display:flex;align-items:baseline"><i style="height:100px"></i><fieldset><legend><i></i></legend><i></i></fieldset></div>"#,
        "0,0,800,115 0,0,10,100 10,40,230,75 25,40,50,40 25,40,10,15 25,85,10,15",
    ),
    (
        "margins inside the legend",
        r#"<fieldset><legend style="height:auto"><p style="margin:5px 0;height:10px"></p></legend><p style="height:20px"></p></fieldset>"#,
        "0,0,230,60 15,0,50,20 15,5,50,10 15,25,200,20",
    ),
    (
        "table legend in a grid",
        r#"<fieldset style="display:grid"><legend style="display:table;height:10px"><div style="display:table-cell;height:30px"></div></legend><p style="height:20px"></p></fieldset>"#,
        "0,0,230,70 15,0,50,30 15,0,50,30 15,35,200,20",
    ),
    (
        "legend spanning columns",
        r#"<fieldset style="columns:2;column-gap:0"><legend style="column-span:all"></legend><p style="height:20px"></p><p style="height:20px"></p></fieldset>"#,
        "0,0,230,80 15,0,50,40 15,45,100,20 115,45,100,20",
    ),
    (
        "column flex as wide as its content",
        r#"<fieldset style="float:left;min-width:0;width:auto;display:flex;flex-direction:column"><legend align=right></legend><p style="width:100px;height:20px"></p></fieldset>"#,
        "0,0,130,80 65,0,50,40 15,45,100,20",
    ),
    (
        "baseline of an inline-table fieldset",
        r#"<i style="height:100px"></i><fieldset style="display:inline-table;width:auto"><i></i></fieldset>"#,
        "0,0,10,100 10,70,40,45 25,85,10,15",
    ),
    (
        "baseline of a table fieldset in an inline-block",
        r#"<i style="height:100px"></i><div style="display:inline-block"><fieldset style="display:table"><i></i></fieldset></div>"#,
        "0,0,10,100 10,70,230,45 10,70,230,45 25,85,10,15",
    ),
    (
        "table fieldset",
        r#"<fieldset style="display:table;width:auto"><legend></legend><p style="height:20px"></p></fieldset>"#,
        "0,0,800,80 15,0,50,40 15,45,770,20",
    ),
    (
        "table-cell legend aligns at the top",
        r#"<fieldset><legend style="display:table-cell;vertical-align:bottom"><i></i></legend></fieldset>"#,
        "0,0,230,60 15,0,50,40 15,0,10,15",
    ),
    (
        "floated fieldset with a height",
        r#"<fieldset style="float:left;min-width:0;height:100px"><legend></legend><p style="height:50%"></p></fieldset>"#,
        "0,0,230,130 15,0,50,40 15,45,200,35",
    ),
    (
        "floated fieldset with a border-box min-height",
        r#"<fieldset style="float:left;box-sizing:border-box;min-height:100px"><legend></legend></fieldset>"#,
        "0,0,200,100 15,0,50,40",
    ),
    (
        "floated fieldset with an aspect ratio",
        r#"<fieldset style="float:left;min-width:0;aspect-ratio:1/1"><legend></legend><p style="height:50%"></p></fieldset>"#,
        "0,0,230,230 15,0,50,40 15,45,200,85",
    ),
];

const VERTICAL_CASES: &[(&str, &str, &str)] = &[
    (
        "vertical-rl",
        r#"<fieldset style="writing-mode:vertical-rl;width:100px;height:200px"><legend style="width:40px;height:50px"></legend><p style="width:20px"></p></fieldset>"#,
        "0,0,130,230 90,15,40,50 65,15,20,200",
    ),
    (
        "vertical-lr",
        r#"<fieldset style="writing-mode:vertical-lr;width:100px;height:200px"><legend style="width:40px;height:50px"></legend><p style="width:20px"></p></fieldset>"#,
        "0,0,130,230 0,15,40,50 45,15,20,200",
    ),
];
