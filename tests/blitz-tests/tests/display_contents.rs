//! display:contents — children must lay out as if they were children of the
//! contents element's parent.

use blitz_dom::DocumentConfig;
use blitz_html::{HtmlDocument, HtmlProvider};
use blitz_traits::shell::{ColorScheme, Viewport};
use std::sync::Arc;

fn layout_doc(html: &str) -> HtmlDocument {
    let mut doc = HtmlDocument::from_html(
        html,
        DocumentConfig {
            viewport: Some(Viewport::new(800, 600, 1.0, ColorScheme::Light)),
            html_parser_provider: Some(Arc::new(HtmlProvider) as _),
            ..Default::default()
        },
    );
    doc.resolve_at_time_origin();
    doc
}

#[test]
fn contents_block_children_stack_and_fill_width() {
    let doc = layout_doc(
        r#"<html><body style="margin:0">
            <div style="width:300px;">
                <div style="display:contents;">
                    <div id="a" style="height:50px;"></div>
                    <div id="b" style="height:70px;"></div>
                </div>
            </div>
        </body></html>"#,
    );
    let a = doc.query_selector("#a").unwrap().expect("#a not found");
    let b = doc.query_selector("#b").unwrap().expect("#b not found");
    let la = doc.get_node(a).unwrap().final_layout();
    let lb = doc.get_node(b).unwrap().final_layout();
    assert_eq!(
        (la.size.width, la.size.height),
        (300.0, 50.0),
        "first hoisted block child must fill the grandparent width"
    );
    assert_eq!(
        (lb.size.width, lb.size.height),
        (300.0, 70.0),
        "second hoisted block child must fill the grandparent width"
    );
    assert_eq!(
        lb.location.y - la.location.y,
        50.0,
        "hoisted block children must stack vertically"
    );
}

#[test]
fn scroller_wrapping_contents_gets_full_scroll_size() {
    // The kopuz route-shell shape: a scroll container whose only child is a
    // display:contents wrapper holding tall content.
    let doc = layout_doc(
        r#"<html><body style="margin:0">
            <div id="scroller" style="height:200px; overflow-y:auto;">
                <div style="display:contents;">
                    <div id="tall" style="height:1000px;"></div>
                </div>
            </div>
        </body></html>"#,
    );
    let scroller = doc
        .query_selector("#scroller")
        .unwrap()
        .expect("#scroller not found");
    let tall = doc
        .query_selector("#tall")
        .unwrap()
        .expect("#tall not found");
    let ls = doc.get_node(scroller).unwrap().final_layout();
    let lt = doc.get_node(tall).unwrap().final_layout();
    assert_eq!(
        (lt.size.width, lt.size.height),
        (800.0, 1000.0),
        "content inside the contents wrapper must size normally"
    );
    assert_eq!(
        ls.scrollable_overflow_rect.bottom(),
        1000.0,
        "the scroller's scrollable content size must include the hoisted content"
    );
}

#[test]
fn contents_in_flex_container_hoists_children_as_flex_items() {
    // The kopuz showcase shape: flex rows whose direct children are
    // display:contents wrappers (keyed row wrappers).
    let doc = layout_doc(
        r#"<html><body style="margin:0">
            <div style="display:flex; flex-direction:column; width:300px;">
                <div style="display:contents;">
                    <div id="x" style="height:40px;"></div>
                    <div id="y" style="height:40px;"></div>
                </div>
            </div>
        </body></html>"#,
    );
    let x = doc.query_selector("#x").unwrap().expect("#x not found");
    let y = doc.query_selector("#y").unwrap().expect("#y not found");
    let lx = doc.get_node(x).unwrap().final_layout();
    let ly = doc.get_node(y).unwrap().final_layout();
    assert_eq!(
        (lx.size.width, lx.size.height),
        (300.0, 40.0),
        "hoisted flex item must stretch to the flex container width"
    );
    assert_eq!(
        ly.location.y - lx.location.y,
        40.0,
        "hoisted flex items must stack in the column"
    );
}

#[test]
fn abspos_child_hoisted_through_contents_stretches() {
    // The kopuz route-shell chain: scroll container > display:contents shell
    // > absolute inset:0 page (plus a comment placeholder sibling). The page
    // must stretch to the scroll container's padding box.
    let doc = layout_doc(
        r#"<html><body style="margin:0">
            <div style="position:relative; width:300px; height:200px; overflow-y:auto;">
                <!-- placeholder -->
                <div style="display:contents;">
                    <div id="page" style="position:absolute; inset:0;">
                        <div style="height:5000px;"></div>
                    </div>
                </div>
            </div>
        </body></html>"#,
    );
    let page = doc
        .query_selector("#page")
        .unwrap()
        .expect("#page not found");
    let layout = doc.get_node(page).unwrap().final_layout();
    assert_eq!(
        (layout.size.width, layout.size.height),
        (300.0, 200.0),
        "abspos hoisted through display:contents must stretch to the containing block"
    );
}

#[test]
fn block_inside_contents_inside_inline_fills_width() {
    // The block is hoisted through display:contents into the span, so the span contains a block
    // and the parent must not lay it out in an inline formatting context.
    let doc = layout_doc(
        r#"<html><body style="margin:0">
            <div style="width:300px;">
                <span>
                    <div style="display:contents;">
                        <p id="p" style="margin:0; height:50px;"></p>
                    </div>
                </span>
            </div>
        </body></html>"#,
    );
    let p = doc.query_selector("#p").unwrap().expect("#p not found");
    let lp = doc.get_node(p).unwrap().final_layout();
    assert_eq!(
        (lp.size.width, lp.size.height),
        (300.0, 50.0),
        "block hoisted through display:contents into an inline must fill the container width"
    );
}

/// Where `#end` is in a `#box` that holds `inside`, and the size of the box.
fn line_metrics(doctype: &str, css: &str, inside: &str) -> [f32; 4] {
    let harness = blitz_test_harness::Harness::from_html(&format!(
        "{doctype}<body style='font:16px sans-serif'><div id=box style='float:left;{css}'>{inside}\
         <i id=end style='display:inline-block;width:5px;height:3px'></i></div>"
    ));
    let (of, end) = (harness.layout_rect("#box"), harness.layout_rect("#end"));
    [of.width, of.height, end.x, end.y]
}

const INHERITED: [&str; 10] = [
    "font-size:40px",
    "line-height:70px",
    "font-weight:bold",
    "font-family:monospace",
    "letter-spacing:3px",
    "word-spacing:9px",
    "white-space:pre",
    "text-transform:uppercase",
    "word-break:break-all",
    "overflow-wrap:anywhere",
];

#[test]
fn text_directly_in_contents_has_its_inherited_style() {
    // CSS Display 3, 2.5: only box generation is affected, so the text looks as in a `span`.
    // Block and flex containers wrap the text without the contents element around it.
    let contexts = [
        ("", "one @ two", "span"),
        ("", "<u style='font-size:30px'>one @</u> two", "span"),
        (
            "",
            "<u style='vertical-align:super;font-size:12px'>one @</u> two",
            "span",
        ),
        ("", "<p style='margin:0'>p</p>one @ two", "span"),
        ("display:flex", "@", "div"),
        ("display:grid", "<b>one</b> @", "div"),
        ("display:table;border-spacing:0", "@", "span"),
    ];
    for (doctype, contexts) in [("<!DOCTYPE html>", &contexts[..]), ("", &contexts[..1])] {
        for &(display, inside, tag) in contexts {
            for style in INHERITED {
                // The last two show in a narrow box.
                let narrow = style.starts_with("word-b") || style.starts_with("overflow");
                let css = format!("{display};width:{}", if narrow { "60px" } else { "auto" });
                let text = "words  in\nsupercalifragilistic";
                let metrics =
                    |element: &str| line_metrics(doctype, &css, &inside.replace('@', element));
                let expected = metrics(&format!("<{tag} style='{style}'>{text}</{tag}>"));
                let plain = metrics(&format!("<{tag}>{text}</{tag}>"));
                assert!(expected != plain || inside != "one @ two", "{style}");
                for contents in [
                    format!("<div style='display:contents;{style}'>{text}</div>"),
                    format!(
                        "<div style='display:contents;{style}'><s style='display:contents'>{text}</s></div>"
                    ),
                    // Not inherited, and there is no box to align
                    format!(
                        "<div style='display:contents;vertical-align:9px;{style}'>{text}</div>"
                    ),
                ] {
                    assert_eq!(
                        metrics(&contents),
                        expected,
                        "{doctype} {css} {inside} {contents}"
                    );
                }
            }
        }
    }
}

#[test]
fn boxes_in_contents_align_with_the_box_around_it() {
    let standards = "<!DOCTYPE html>";
    let inner = "<b style='font-size:10px;vertical-align:middle'>b</b>";
    for doctype in [standards, ""] {
        let contents = format!("x<s style='display:contents;font-size:40px'>a{inner}</s>");
        let expected = format!("x<s style='font-size:40px'>a</s>{inner}");
        assert_eq!(
            line_metrics(doctype, "", &contents),
            line_metrics(doctype, "", &expected),
            "{doctype}"
        );
    }
    // A forced break has the style of the element as well.
    let contents = "x<br><s style='display:contents;font-size:40px'><br></s>";
    let expected = "x<br><s style='font-size:40px'><br></s>";
    let metrics = |inside| line_metrics(standards, "", inside);
    assert_eq!(metrics(contents), metrics(expected));
}

#[test]
fn changing_the_font_of_contents_reaches_its_text() {
    for inside in ["", "<p>p</p>"] {
        let page = |style: &str| {
            format!(
                "<div id=box style='float:left'>{inside}\
                 <s id=c style='display:contents;{style}'>text</s></div>"
            )
        };
        let size = |doc: &HtmlDocument| {
            let id = doc.query_selector("#box").unwrap().unwrap();
            let size = doc.get_node(id).unwrap().final_layout().size;
            (size.width, size.height)
        };
        let mut doc = layout_doc(&page(""));
        let old = size(&doc);
        for style in ["font-size:40px", "font-size:40px;letter-spacing:3px", ""] {
            let id = doc.query_selector("#c").unwrap().unwrap();
            let name = blitz_dom::QualName::new(None, blitz_dom::ns!(), "style".into());
            let value = format!("display:contents;{style}");
            doc.mutate().set_attribute(id, name, &value);
            doc.resolve_at_time_origin();
            assert_eq!(size(&doc), size(&layout_doc(&page(style))), "{style}");
            assert_eq!(size(&doc) == old, style.is_empty(), "{style}");
        }
    }
}
