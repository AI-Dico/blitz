//! A text decoration is drawn across all in-flow text of the box that sets it, also in block
//! children, which have their own inline layout.
//! <https://drafts.csswg.org/css-text-decor-4/#line-decoration>

use anyrender::render_to_buffer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::DocumentConfig;
use blitz_html::HtmlDocument;
use blitz_traits::shell::{ColorScheme, Viewport};

const WIDTH: u32 = 300;
const HEIGHT: u32 = 200;
const STYLE: &str = "<style>body { margin: 0; font: 20px/30px serif; color: transparent }
    .u { text-decoration: underline solid red 2px } .o { text-decoration: overline solid red 2px }
    table { border-spacing: 0 }</style>";

/// The red rows of the page as `(first row, rows, red pixels in the first row)`.
fn lines(doctype: &str, body: &str) -> Vec<(usize, usize, usize)> {
    let config = DocumentConfig {
        viewport: Some(Viewport::new(WIDTH, HEIGHT, 1.0, ColorScheme::Light)),
        ..Default::default()
    };
    let mut doc = HtmlDocument::from_html(&format!("{doctype}{STYLE}{body}"), config);
    doc.resolve_at_time_origin();
    let pixels = render_to_buffer::<VelloCpuImageRenderer, _>(
        |scene| blitz_paint::paint_scene(scene, &mut *doc, 1.0, WIDTH, HEIGHT, 0, 0),
        WIDTH,
        HEIGHT,
    );
    let mut out: Vec<(usize, usize, usize)> = Vec::new();
    for (y, row) in pixels.chunks(WIDTH as usize * 4).enumerate() {
        let red = |p: &&[u8]| p[0] > 200 && p[1] < 50 && p[2] < 50;
        let count = row.chunks(4).filter(red).count();
        match out.last_mut() {
            _ if count == 0 => {}
            Some((start, rows, _)) if *start + *rows == y => *rows += 1,
            _ => out.push((y, 1, count)),
        }
    }
    out
}

fn same(body: &str, reference: &str) {
    let expected = lines("<!doctype html>", reference);
    assert_eq!(lines("<!doctype html>", body), expected, "{body}");
}

#[test]
fn a_decoration_reaches_block_children() {
    let one = "<div class=u>text</div>";
    assert_eq!(lines("<!doctype html>", one).len(), 1);
    for body in [
        "<div class=u><div>text</div></div>",
        "<div class=u><div><p style='margin: 0'>text</p></div></div>",
        "<a class=u><div>text</div></a>",
        "<span class=u><span><div>text</div></span></span>",
        "<div class=u style='display: flex'><div>text</div></div>",
        "<div class=u style='display: grid'><div>text</div></div>",
        "<div class=u><table><tr><td style='padding: 0'>text</table></div>",
        "<div class=u><div style='display: contents'>text</div></div>",
        "<div class=u><div style='position: relative'>text</div></div>",
        // `float` has no effect on a flex or grid item.
        "<div class=u style='display: flex'><div style='float: left'>text</div></div>",
        "<div class=u style='display: grid-lanes'><div style='float: left'>text</div></div>",
        // Neither has it on an element without a box.
        "<div class=u><div style='display: contents; float: left'><div>text</div></div></div>",
        "<div class=u><div style='display: contents; position: absolute'><div>text</div></div></div>",
        "<div class=u style='display: flex'><div style='display: contents'>\
         <div style='float: left'>text</div></div></div>",
    ] {
        same(body, one);
    }
    // The anonymous boxes around a block child keep the one line of their own.
    same(
        "<span class=u>one<div>two</div>three</span>",
        "<div class=u>one</div><div class=u>two</div><div class=u>three</div>",
    );
}

#[test]
fn a_decoration_stops_at_boxes_out_of_the_flow() {
    for style in [
        "display: inline-block",
        "display: inline-flex",
        "float: left",
        "position: absolute",
        "position: fixed",
    ] {
        let body = format!("<div class=u><div style='{style}'><div>text</div></div></div>");
        assert_eq!(lines("<!doctype html>", &body), [], "{style}");
        // The box and what is in it keep their own decorations.
        let own = format!("<div class=o><div class=u style='{style}'><div>text</div></div></div>");
        assert_eq!(lines("<!doctype html>", &own).len(), 1, "{style}");
    }
    let table = |class: &str| {
        let cell = "<tr><td><div>text</div>";
        format!("<div class=o><table {class} style='display: inline-table'>{cell}</table></div>")
    };
    assert_eq!(lines("<!doctype html>", &table("")), []);
    assert_eq!(lines("<!doctype html>", &table("class=u")).len(), 1);
    // Text next to a block child is in an anonymous box, which stops there too.
    let mixed = "<div class=u><div style='float: left'><b>one</b><div>two</div></div></div>";
    assert_eq!(lines("<!doctype html>", mixed), []);
    for style in ["display: inline-block", "float: left", "position: absolute"] {
        let generated =
            format!("<style>p::before {{ content: 'text'; {style} }}</style><p class=u>");
        assert_eq!(lines("<!doctype html>", &generated), [], "{style}");
    }
    // WPT html/rendering/widgets/button-layout/propagate-text-decoration.html
    let button = |display: &str| {
        let style = format!("font: inherit; color: transparent; display: {display}");
        format!("<div class=u><input type=button value=text style='{style}'></div>")
    };
    assert_eq!(lines("<!doctype html>", &button("inline-block")), []);
    assert_eq!(lines("<!doctype html>", &button("inline")).len(), 1);
    // An element without a box sets none.
    let contents = "<div class=u style='display: contents'><div>text</div></div>";
    assert_eq!(lines("<!doctype html>", contents), []);
}

#[test]
fn content_directly_in_a_table_is_painted_and_decorated() {
    for display in ["table", "inline-table"] {
        let cell =
            "<div style='display: table-row'><div style='display: table-cell'>text</div></div>";
        let table =
            |inside: &str| format!("<div class=u style='display: {display}'>{inside}</div>");
        assert_eq!(lines("<!doctype html>", &table(cell)).len(), 1);
        for inside in [
            "text",
            "<div>text</div>",
            "<span>text</span>",
            "<div style='display: table-row'>text</div>",
        ] {
            same(&table(inside), &table(cell));
            // An inline-table is an atomic inline: no decoration from around it.
            let outer = |inside: &str| {
                let line = "text-decoration: line-through solid red 2px";
                format!("<div style='{line}'>{inside}</div>")
            };
            let count = if display == "table" { 2 } else { 1 };
            let both = outer(&table(inside));
            assert_eq!(lines("<!doctype html>", &both).len(), count, "{both}");
        }
    }
    // The row decorates the cells in it, generated or not.
    same(
        "<div style='display: table'><div class=u style='display: table-row'>text</div></div>",
        "<div class=u style='display: table'>text</div>",
    );
}

#[test]
fn a_decoration_stops_at_a_table_in_quirks_mode() {
    let table = "<div class=u><table><tr><td><div>text</div></table></div>";
    assert_eq!(lines("<!doctype html>", table).len(), 1);
    assert_eq!(lines("", table), []);
    let own = "<div><table class=u><tr><td><div>text</div></table></div>";
    assert_eq!(lines("", own).len(), 1);
}

#[test]
fn a_decoration_from_outside_stays_on_the_baseline_of_the_line() {
    // The first text of the line is raised, the line under it is not.
    same(
        "<div class=u><div><sup>a</sup>text</div></div>",
        "<div class=u><sup>a</sup>text</div>",
    );
    // Also when no text of the block itself shows where that is.
    let rows = |text: &str| {
        let raised = "<span style='vertical-align: 10px'>a</span>";
        let body = format!("<div class=u><div>{text}{raised}</div></div>");
        let [(start, rows, _)] = lines("<!doctype html>", &body)[..] else {
            panic!("not one line: {body}");
        };
        (start, rows)
    };
    assert_eq!(rows(""), rows("b"));
}

#[test]
fn a_decoration_from_outside_has_the_size_of_the_block() {
    // It goes to the anonymous inline box around the text of the block:
    // WPT css/css-text-decor/text-decoration-subelements-004.html.
    let page = |inner: &str| {
        let style = "text-decoration: underline solid red 10%";
        let body = format!("<div style='{style}'><div style='font-size: 30px'>{inner}</div></div>");
        lines("<!doctype html>", &body)[0].1
    };
    assert_eq!(page("text"), 3);
    for size in [10, 60] {
        assert_eq!(
            page(&format!("<sup style='font-size: {size}px'>text</sup>")),
            3,
            "{size}px"
        );
    }
}

#[test]
fn a_box_with_only_spaces_of_its_own_keeps_its_size_and_baseline() {
    // <https://drafts.csswg.org/css-text-decor-4/#line-decoration-uniformity>
    let page = |before: &str, after: &str| {
        let body = format!(
            "<span class=u style='white-space: pre; font-size: 40px; line-height: 60px; \
             text-decoration-thickness: 10%; text-underline-offset: 0px'>{before}\
             <sup style='font-size: 20px; vertical-align: 15px'>text</sup>{after}</span>"
        );
        match lines("<!doctype html>", &body)[..] {
            [line] => line,
            ref lines => panic!("{lines:?}: {body}"),
        }
    };
    let (start, rows, _) = page("text", "");
    assert_eq!(rows, 4);
    let (.., width) = page("", "");
    for (before, after) in [
        ("", " "),
        (" ", ""),
        ("&nbsp;", ""),
        ("", "&nbsp;"),
        (" ", " "),
    ] {
        let line = page(before, after);
        assert_eq!((line.0, line.1), (start, rows), "{before:?} {after:?}");
        // The spaces themselves are not decorated.
        assert!(line.2.abs_diff(width) <= 1, "{before:?} {after:?}");
    }
    assert_eq!(page(" text", ""), page(" text", " "));
    // A space from another font does not stand in for the text.
    let page = |body: &str| format!("<div style='padding: 20px'>{body}</div>");
    for (body, reference) in [
        ("&#x3000;text", "&#x3000;<span class=o>text</span>"),
        ("text&#x3000;", "<span class=o>text</span>&#x3000;"),
    ] {
        same(
            &page(&format!("<span class=o>{body}</span>")),
            &page(reference),
        );
    }
}

#[test]
fn markers_are_not_decorated_from_outside() {
    same(
        "<div class=u><ul style='margin: 0'><li>text</ul></div>",
        "<ul style='margin: 0'><li><span class=u>text</span></ul>",
    );
    let cut = "width: 60px; overflow: hidden; white-space: nowrap; text-overflow: ellipsis";
    same(
        &format!("<div class=u><div style='{cut}'>long long text</div></div>"),
        &format!("<div style='{cut}'><span class=u>long long text</span></div>"),
    );
}

#[test]
fn spaces_at_the_ends_of_a_line_are_not_decorated() {
    // `text-decoration-skip-spaces: start end`, the initial value:
    // WPT css/css-text-decor/text-decoration-skip-spaces-001.html to -004.html.
    same(
        "<div class=u style='white-space: pre'>  one two  </div>",
        "<div style='white-space: pre'>  <span class=u>one two</span>  </div>",
    );
    same(
        "<div class=u>&nbsp;&#x3000;text&#x2003;&nbsp;</div>",
        "<div>&nbsp;&#x3000;<span class=u>text</span>&#x2003;&nbsp;</div>",
    );
    // The space at a soft wrap, alone in its box or not.
    let wrapped = "<div style='width: 50px'><span class=u>text</span> <span class=u>text</span>";
    same("<div class=u style='width: 50px'>text text</div>", wrapped);
    let space = "<div style='width: 50px'>text<span class=u> </span>text</div>";
    assert_eq!(lines("<!doctype html>", space), []);
    // The font of a space does not place the line under the text.
    for (body, reference) in [
        ("SPACEtext", "SPACE<span class=u>text</span>"),
        ("<i>text</i>SPACE", "<span class=u><i>text</i></span>SPACE"),
    ] {
        let space = "<span style='font-size: 60px'>&nbsp;</span>";
        same(
            &format!("<div class=u>{}</div>", body.replace("SPACE", space)),
            &format!("<div>{}</div>", reference.replace("SPACE", space)),
        );
    }
}

#[test]
fn a_blank_of_no_break_spaces_is_decorated() {
    // A line to write on, as in Chrome and Firefox.
    let width = |body: &str| match lines("<!doctype html>", body)[..] {
        [(_, _, width)] => width,
        ref lines => panic!("{lines:?}: {body}"),
    };
    let blank = "<span class=u>&nbsp;&nbsp;&nbsp;&nbsp;</span>";
    let inside = width(&format!("Name{blank}Name"));
    assert!(inside > 10);
    // Up to a pixel that is partly covered.
    for edge in [format!("Name{blank}"), format!("{blank}Name")] {
        assert!(width(&edge).abs_diff(inside) <= 1, "{edge}");
    }
    // It is not a blank when the box has text on the line, on either side.
    same(
        "Name<span class=u><b>&nbsp;</b>text<b>&nbsp;</b></span>",
        "Name<span class=u><b>&nbsp;</b>text</span>&nbsp;",
    );
    let small = "<b style='font-size: 10px'>&nbsp;</b>";
    same(
        &format!("<span class=u>{small}<i>text</i></span>"),
        &format!("{small}<span class=u><i>text</i></span>"),
    );
    // Other spaces are no blank, also next to one.
    for end in [
        "&nbsp;<span class=u> </span>",
        "<span class=u> </span>&nbsp;",
    ] {
        let body = format!("<div style='white-space: pre'>Name{end}</div>");
        assert_eq!(lines("<!doctype html>", &body), [], "{end}");
    }
    // A narrow no-break space is not one of the spaces to skip.
    let narrow = "&#x202F;".repeat(6);
    let inside = width(&format!("Name<span class=u>{narrow}</span>Name"));
    assert!(inside > 10);
    for edge in [
        "Name<span class=u>NARROW</span>",
        "<span class=u>NARROW</span>Name",
    ] {
        let edge = width(&edge.replace("NARROW", &narrow));
        assert!(edge.abs_diff(inside) <= 1, "{edge} {inside}");
    }
    let text = |end: &str| width(&format!("<span class=u>text{end}</span>"));
    assert!((text("") + inside).abs_diff(text(&narrow)) <= 1);
    assert_eq!(text(&format!("{narrow} &nbsp;")), text(&narrow));
    // A line without any text keeps its decoration.
    assert!(width("<div class=u>&nbsp;&nbsp;&nbsp;</div>") > 10);
    assert!(width("<div class=u style='white-space: pre'>   </div>") > 10);
}

#[test]
fn atomic_inlines_are_not_decorated() {
    // Browsers decorate the text of the box, piece by piece.
    for atom in [
        "<span style='display: inline-block; width: 50px'></span>",
        "<span style='display: inline-block; width: 40px; margin: 0 5px'></span>",
        "<svg width=50 height=5></svg>",
        "<svg width=20 height=5></svg><svg width=30 height=5></svg>",
    ] {
        for style in [
            "",
            // The decoration of the shadow leaves it out too.
            "text-shadow: 0 9px red",
        ] {
            same(
                &format!(
                    "<div style='{style}'><span class=u>one{atom}two {atom} three</span></div>"
                ),
                &format!(
                    "<div style='{style}'><span class=u>one</span>{atom}<span class=u>two </span>\
                     {atom}<span class=u> three</span></div>"
                ),
            );
        }
        // An inset is taken from the ends of the box, not from those of each piece, and the
        // line may extend over a neighbor.
        let inset = "text-decoration-inset";
        same(
            &format!("<span class=u style='{inset}: 5px'>one{atom}two</span>"),
            &format!(
                "<span class=u style='{inset}: 5px 0'>one</span>{atom}\
                 <span class=u style='{inset}: 0 5px'>two</span>"
            ),
        );
        same(
            &format!("{atom}<span class=u style='{inset}: -10px'>one</span>{atom}"),
            &format!(
                "<div style='margin-left: 50px'>\
                 <span class=u style='{inset}: -10px'>one</span></div>"
            ),
        );
        // It does not extend under what is in the box itself.
        for (open, close) in [
            ("<span class=u style='INSET'>", "</span>"),
            ("<span class=u style='INSET'><span>", "</span></span>"),
            ("<div class=u style='INSET'>", "</div>"),
            ("<div class=u style='INSET'><div>", "</div></div>"),
        ] {
            let open = open.replace("INSET", &format!("{inset}: -10px"));
            same(
                &format!("<div>{open}{atom}one{atom}{close}</div>"),
                &format!("<div>{atom}<span class=u>one</span>{atom}</div>"),
            );
        }
        // Text in two directions can have a neighbor of the box between its parts.
        let width = |atom: &str| {
            let body = format!("<span class=u>one שלום</span>{atom}עולם");
            lines("<!doctype html>", &body)[0].2
        };
        assert!(width(atom).abs_diff(width("")) <= 2, "{atom}");
        // Up to the second box.
        same(
            &format!("<span class=u style='{inset}: 100px 0'>one{atom}i{atom}two</span>"),
            &format!("one{atom}i{atom}<span class=u>two</span>"),
        );
        same(
            &format!("<span class=u style='{inset}: 0 100px'>one{atom}i{atom}two</span>"),
            &format!("<span class=u>one</span>{atom}i{atom}two"),
        );
    }
    // Nothing is left out for a box that takes no room, so the pattern goes on.
    for box_ in [
        "display: inline-block",
        "float: right",
        "position: absolute",
    ] {
        let style = "text-decoration-style: dashed";
        same(
            &format!("<span class=u style='{style}'>one<b style='{box_}'></b>two</span>"),
            &format!("<span class=u style='{style}'>onetwo</span>"),
        );
    }
}

#[test]
fn an_inner_decoration_is_painted_over_an_outer_one() {
    // WPT css/css-text-decor/text-shadow/decorations-multiple-zorder.html
    let inner = "<b style='text-decoration: underline solid blue 2px'>text</b>";
    for body in [
        format!("<div class=u>{inner}</div>"),
        format!("<div class=u><div>{inner}</div></div>"),
        format!("<div><span class=u>{inner}</span></div>"),
    ] {
        assert_eq!(lines("<!doctype html>", &body), [], "{body}");
    }
    // Also when it starts with a space that is not decorated.
    let space = "<b style='text-decoration: underline solid blue 2px'>&nbsp;<i>text</i></b>";
    let body = format!("<div class=u>{space}</div>");
    assert_eq!(lines("<!doctype html>", &body), []);
    // The rest of the outer one shows.
    same(
        &format!("<div class=u>one {inner} two</div>"),
        "<div><span class=u>one </span><b>text</b><span class=u> two</span></div>",
    );
}

#[test]
fn decorations_are_painted_by_kind_across_the_boxes_of_a_line() {
    // Underlines, overlines, the text and line-throughs, from bottom to top:
    // <https://drafts.csswg.org/css-text-decor-4/#painting-order>.
    let page = |body: &str| format!("<div style='padding: 60px'>{body}</div>");
    let red = "<span style='color: red'>text</span>";
    let line = |kind: &str, content: &str| {
        format!("<span style='text-decoration: {kind} solid red 4px'>{content}</span>")
    };
    // Lines as high as the text next to them, which they reach over.
    let under = "underline solid blue 60px; text-underline-offset: -40px";
    let over = "overline solid blue 60px";
    let around = |style: &str| format!("<b style='vertical-align: -20px; {style}'>text</b>");
    let next = |style: &str| around(&format!("{style}; text-decoration-inset: -60px"));
    for (body, cover) in [
        (line("line-through", &around("COVER")), under),
        (line("overline", &around("COVER")), under),
        (format!("{red}{}", next("COVER")), under),
        (format!("{red}{}", next("COVER")), over),
        (line("line-through", "text") + &next("COVER"), under),
        (line("line-through", "text") + &next("COVER"), over),
    ] {
        let covered = body.replace("COVER", &format!("text-decoration: {cover}"));
        same(&page(&covered), &page(&body.replace("COVER", "")));
    }
    let long = "text-decoration: line-through solid red 4px; text-decoration-inset: 0 -60px";
    let long = format!("<span style='{long}'>text</span>");
    same(
        &page(&format!("{long}<b style='color: blue'>text</b>")),
        &page(&format!("{long}<b>text</b>")),
    );
    // The text casts the shadow of each kind.
    for kind in ["underline", "overline", "line-through"] {
        let shadow = "2px; text-shadow: 0 0 red'>&nbsp;&nbsp;&nbsp;</div>";
        let body = page(&format!("<div style='text-decoration: {kind} {shadow}"));
        assert_eq!(lines("<!doctype html>", &body).len(), 1, "{kind}");
    }
    // What is on top does cover the rest.
    let raised = line("underline", "text").replace("4px", "4px; text-underline-offset: -12px");
    let covered = raised + &next(&format!("text-decoration: {over}"));
    assert_eq!(lines("<!doctype html>", &page(&covered)), [], "{covered}");
}

#[test]
fn the_decorations_of_siblings_are_painted_in_tree_order() {
    // Also where the first one is on the right, in one shaped run of text or in two.
    for (dir, one, two) in [
        ("ltr", "one", "two"),
        ("rtl", "שלום", "עולם"),
        ("rtl", "one", "עולם"),
    ] {
        for size in [20, 24] {
            let page = |first: &str, second: &str| {
                let u = |color: &str, style: &str, text: &str| {
                    format!(
                        "<span style='text-decoration: underline solid {color} 4px; \
                         text-underline-offset: 3px; text-decoration-inset: -6px; {style}'>\
                         {text}</span>"
                    )
                };
                format!(
                    "<div dir={dir} style='width: fit-content; padding: 20px'>{}{}</div>",
                    u(first, "", one),
                    u(second, &format!("font-size: {size}px"), two)
                )
            };
            same(&page("blue", "red"), &page("transparent", "red"));
            let red = |second| lines("<!doctype html>", &page("red", second))[0].2;
            assert_eq!(red("blue") + 12, red("transparent"), "{dir} {size}px");
        }
        // The outer box starts on the right of the inner one.
        let nested = |color: &str| {
            let inner =
                format!("<b style='text-decoration: underline solid {color} 2px'>{two}</b>");
            let body = format!("<div dir={dir}><span class=u>{one}{inner}{one}</span></div>");
            lines("<!doctype html>", &body)[0].2
        };
        assert!(nested("blue") + 10 < nested("transparent"), "{dir}");
    }
}

#[test]
fn an_automatic_inset_separates_neighbors() {
    // WPT css/css-text-decor/text-decoration-inset-auto.html. 1/12.5em, or 1px.
    for (size, inset) in [(25, 2), (50, 4), (5, 1)] {
        let text = "text".repeat(100 / size);
        let page = |inset: &str| {
            format!(
                "<div style='font-size: {size}px'>\
                 <span class=u style='text-decoration-inset: {inset}'>{text}</span></div>"
            )
        };
        same(&page("auto"), &page(&format!("{inset}px")));
        let width = |inset: &str| lines("<!doctype html>", &page(inset))[0].2;
        assert_eq!(width("auto") + 2 * inset, width("0px"));
    }
}

#[test]
fn an_inset_is_taken_from_the_ends_of_a_box_not_from_those_of_each_line() {
    // One word to a line.
    let page = |body: &str| format!("<div style='width: 50px'>{body}</div>");
    let u = |inset: &str, text: &str| {
        format!("<span class=u style='text-decoration-inset: {inset}'>{text}</span>")
    };
    for (start, end) in [("5px", "5px"), ("-3px", "-6px")] {
        let inset = format!("{start} {end}");
        let first = u(&format!("{start} 0px"), "text");
        let last = u(&format!("0px {end}"), "text");
        let middle = u("0px", "text");
        // WPT css/css-text-decor/text-decoration-inset-004.html and, for a block,
        // text-decoration-inset-028.html.
        let sliced = page(&format!("{first} {middle} {last}"));
        same(&page(&u(&inset, "text text text")), &sliced);
        same(
            &page(&u(&inset, "<span>text</span> <span>text text</span>")),
            &sliced,
        );
        let block = "<div class=u style='width: 50px; text-decoration-inset";
        same(&format!("{block}: {inset}'>text text text</div>"), &sliced);
        // Text around the box, and another box.
        same(
            &page(&format!(
                "text {} {} text",
                u(&inset, "text text"),
                u(&inset, "text")
            )),
            &page(&format!("text {first} {last} {} text", u(&inset, "text"))),
        );
        // A line with nothing to decorate is not an end of it.
        let one = u(&inset, "text");
        same(
            &page(&format!("text{}", u(&inset, " text"))),
            &page(&format!("text {one}")),
        );
        let svg = "<svg width=20 height=5></svg><br>";
        same(
            &page(&u(&inset, &format!("{svg}text"))),
            &page(&format!("{svg}{one}")),
        );
        // One with a narrow no-break space is.
        let narrow = "&#x202F;".repeat(6);
        same(
            &page(&u(&inset, &format!("text<br>{narrow}"))),
            &page(&format!("{first}<br>{}", u(&format!("0px {end}"), &narrow))),
        );
        // WPT css/css-text-decor/text-decoration-inset-014.html
        let clone = format!("{inset}; box-decoration-break: clone");
        same(
            &page(&u(&clone, "text text")),
            &page(&format!("{one} {one}")),
        );
        // The text of each block has a line of its own.
        same(
            &page(&u(&inset, "<div>text text</div><div>text</div>")),
            &page(&format!("<div>{first} {last}</div><div>{one}</div>")),
        );
    }
}

#[test]
fn many_boxes_with_an_inset_take_one_look_at_the_lines() {
    // As in text_overflow.rs, only the repaint and the fastest sample.
    let paint = |count| {
        let link = "<a class=u style='text-decoration-inset: 1px'>text</a><br>";
        let body = format!("{STYLE}<div>{}</div>", link.repeat(count));
        let mut doc = HtmlDocument::from_html(&body, DocumentConfig::default());
        doc.resolve_at_time_origin();
        (0..10)
            .map(|_| {
                let start = std::time::Instant::now();
                let mut scene = anyrender::NullScenePainter::new();
                blitz_paint::paint_scene(&mut scene, &mut *doc, 1.0, WIDTH, HEIGHT, 0, 0);
                start.elapsed()
            })
            .min()
            .unwrap()
    };
    let (small, large) = (paint(250), paint(2000));
    assert!(large < small * 32, "8x links: {small:?} -> {large:?}");
}

#[test]
fn an_inset_starts_on_the_right_in_a_right_to_left_box() {
    // The page cuts off what goes over its left edge.
    let page = |inset: &str, dir: &str| {
        format!(
            "<div style='width: fit-content'>\
             <span class=u dir={dir} style='text-decoration-inset: {inset}'>text</span></div>"
        )
    };
    let width = |body: &str| lines("<!doctype html>", body)[0].2;
    let (cut, whole) = (
        width(&page("-10px 0px", "ltr")),
        width(&page("0px -10px", "ltr")),
    );
    assert_eq!(cut + 10, whole);
    // WPT css/css-text-decor/text-decoration-inset-011.html
    assert_eq!(width(&page("-10px 0px", "rtl")), whole);
    assert_eq!(width(&page("0px -10px", "rtl")), cut);
}

#[test]
fn an_svg_element_without_a_box_sets_no_decoration() {
    // WPT css/css-text-decor/text-decoration-propagation-display-contents.html
    let svg = |content: &str| {
        lines(
            "<!doctype html>",
            &format!(
                "<style>.none {{ display: contents }}</style>\
                 <svg width=300 height=100 fill=red font-size=60>{content}</svg>"
            ),
        )
    };
    let text = |tspan: &str| svg(&format!("<text y=60><tspan {tspan}>one</tspan></text>"));
    let plain = text("");
    assert!(!plain.is_empty());
    assert_ne!(text("style='text-decoration: underline'"), plain);
    for tspan in [
        "style='text-decoration: underline; display: contents'",
        "style='display: contents; text-decoration: underline !important'",
        "style='display: contents' text-decoration=underline",
        "class=none text-decoration=underline",
    ] {
        assert_eq!(text(tspan), plain, "{tspan}");
    }
    // What is around it and in it keeps its own.
    for text in [
        "<text y=60 text-decoration=underline><tspan class=none>one</tspan></text>",
        "<text y=60><tspan class=none><tspan text-decoration=underline>one</tspan></tspan></text>",
    ] {
        assert_ne!(svg(text), plain, "{text}");
    }
    assert_eq!(
        svg("<defs><text id=a y=60>one</text></defs>\
             <use class=none text-decoration=underline href='#a' />"),
        plain
    );
}
