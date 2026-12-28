//! Children of a table, row group or row that are not table parts get an anonymous cell, and a
//! row if they need one: <https://drafts.csswg.org/css-tables-3/#fixup-algorithm>, CSS 2.1 17.2.1.

use blitz_dom::{BaseDocument, DocumentConfig, FontContext, NodeData, build_single_font_ctx};
use blitz_html::{HtmlDocument, HtmlProvider};
use blitz_traits::node_id::NodeId;
use blitz_traits::shell::{ColorScheme, Viewport};
use std::sync::Arc;

const STYLE: &str = "<!doctype html><style>
    body { margin: 0; font-size: 16px }
    .t { display: table; border-spacing: 3px; border: 1px solid }
    .i { display: inline-table; border-spacing: 3px }
    .g { display: table-row-group } .h { display: table-header-group }
    .r { display: table-row } .c { display: table-cell } .q { display: table-caption }
    .n { display: contents } .x { display: none } .a { position: absolute }
    .b { display: inline-block; width: 50%; height: 10px }
    .w { width: 60px; height: 20px } .m { margin: 7px }
    </style>";

fn load(html: &str) -> BaseDocument {
    thread_local! {
        static FONT: FontContext = build_single_font_ctx(include_bytes!(
            "../../../examples/todomvc/assets/DejaVuSans.woff2"
        ));
    }
    let config = DocumentConfig {
        viewport: Some(Viewport::new(400, 400, 1.0, ColorScheme::Light)),
        font_ctx: Some(FONT.with(Clone::clone)),
        html_parser_provider: Some(Arc::new(HtmlProvider) as _),
        incremental: Some(true),
        ..Default::default()
    };
    let mut doc = HtmlDocument::from_html(&format!("{STYLE}{html}"), config).into_inner();
    doc.resolve_at_time_origin();
    doc
}

/// The boxes of all elements that `selector` matches, on the page.
fn rects(doc: &BaseDocument, selector: &str) -> Vec<[f64; 4]> {
    let ids = doc.query_selector_all(selector).unwrap().into_iter();
    ids.map(|id| {
        let rect = doc.get_client_bounding_rect(id).unwrap_or_default();
        [rect.x, rect.y, rect.width, rect.height].map(|v| (v * 100.).round() / 100.)
    })
    .collect()
}

/// `html` must have the layout of `expected`, which spells out the generated boxes. The
/// elements with a title are compared.
#[track_caller]
fn same(html: &str, expected: &str) {
    let expected = rects(&load(expected), "[title]");
    assert!(!expected.is_empty());
    assert_eq!(rects(&load(html), "[title]"), expected, "{html}");
}

#[test]
fn a_child_that_is_not_a_table_part_gets_a_cell() {
    let doc = load("<div class=t><div class=w></div></div>");
    // The spacing and the border around one cell
    assert_eq!(
        rects(&doc, ".t, .w"),
        [[0., 0., 68., 28.], [4., 4., 60., 20.]]
    );

    for table in ["t", "i"] {
        for child in [
            "text",
            "<span title>text</span>",
            "<div title class=w></div>",
            "<div title class=w style='float:left'></div>",
            "<div title class=w style='display:flex'></div>",
            "<div title class=t>text</div>",
            "<div title class=i>text</div>",
            "<img title class=w>",
            // Runs: one cell, with the white space in it
            "text <b title>two</b> <i title>three</i> four",
            "<span title class=b></span> <span title class=b></span>",
            "text<div title class=w></div>text",
            // The margins of the content stay in the cell.
            "<div title class='w m'></div>",
            // Boxes without a place in the flow do not end the cell.
            "text<!-- --><span class=x></span><span title class=a>a</span> <b title>two</b>",
            "<div class=n>text <b title>two</b></div> <b title>three</b>",
            "<b title>one</b> <div class=n> </div><div class=n>text <b title>two</b></div>",
            // Percentages
            "<div title style='width:50%;height:50%'>text</div>",
            "<div title class=b style='height:50%'>text</div>",
        ] {
            for size in ["", "width:200px;height:100px"] {
                let page = |inside: &str| {
                    format!(
                        "before<div title class={table} style='{size}'>{inside}</div>after <b title>last</b>"
                    )
                };
                let expected = page(&format!("<div class=r><div class=c>{child}</div></div>"));
                for inside in [
                    child.to_string(),
                    format!("\n {child}"),
                    format!("<div class=r> {child}</div>"),
                    format!("<div class=g>\n<!-- -->{child}</div>"),
                    format!("<div class=n>{child}</div>"),
                    format!("<div class=g><div class=r><div class=n>{child}</div></div></div>"),
                ] {
                    same(&page(&inside), &expected);
                }
            }
        }
    }
}

#[test]
fn a_run_ends_at_a_table_part() {
    let w = "<div title class=w></div>";
    let c = "<div title class=c>cell</div>";
    let r = "<div title class=r><div title class=c>one</div><div title class=c>two</div></div>";
    let wrapped = format!("<div class=c>{w}</div>");
    let t = |inside: &str| format!("<div title class=t>{inside}</div>");
    // Cells and other children side by side share a row, if they are not in one yet.
    for (inside, row) in [
        (
            format!("{w}{w}{c}{w}"),
            format!("<div class=c>{w}{w}</div>{c}{wrapped}"),
        ),
        (format!("{c} {w} {c} {c}"), format!("{c}{wrapped}{c}{c}")),
    ] {
        let row = format!("<div class=r>{row}</div>");
        same(&t(&inside), &t(&row));
        same(&t(&format!("<div class=r>{inside}</div>")), &t(&row));
        same(&t(&format!("<div class=g>{inside}</div>")), &t(&row));
        // Rows and row groups end the anonymous row.
        same(
            &t(&format!("{inside}{r}{inside}")),
            &t(&format!("{row}{r}{row}")),
        );
        let group = format!("<div title class=g>{r}</div>");
        same(
            &t(&format!("{inside}{group}{inside}")),
            &t(&format!("{row}{group}{row}")),
        );
        same(
            &t(&format!("<div class=g>{inside}</div>{inside}")),
            &t(&format!("{row}{row}")),
        );
    }
    let row = format!("<div class=r>{wrapped}</div>");
    // So do captions and header groups, which are laid out elsewhere.
    for part in [
        "<div title class=q>caption</div>".to_string(),
        "<div style='display:table-column'></div>".to_string(),
        format!("<div class=h>{r}</div>"),
    ] {
        let part = part.replace(" title", "");
        same(
            &t(&format!("{w}{part}{w}")),
            &t(&format!("{part}{row}{row}")),
        );
    }
    // A caption in a row leaves the row as it is.
    same(
        &t(&format!(
            "<div class=r>{c}<div class=q>caption</div>{c}</div>"
        )),
        &t(&format!(
            "<div class=q>caption</div><div class=r>{c}{c}</div>"
        )),
    );
    // A cell ends with its row, and does not reach into the next one.
    same(
        &t(&format!("{w}<div class=r>{w}</div>{w}")),
        &t(&format!("{row}{row}{row}")),
    );
    same(
        &t(&format!("{w}<div class=r>{w}</div>")),
        &t(&format!("{row}{row}")),
    );
    // `display: contents` nodes with table parts are looked through.
    same(
        &t(&format!("<div class=n>{w}<div class=n>{r}</div></div>")),
        &t(&format!("{row}{r}")),
    );
    same(
        &t(&format!(
            "<div class=n style='font-size:30px'>text{r}</div>"
        )),
        &t(&format!(
            "<div class=r><div class=c style='font-size:30px'>text</div></div>\
                     <div class=n style='font-size:30px'>{r}</div>"
        )),
    );
    same(
        &t(&format!("{w}<div class=n>{w}{r}</div>{w}")),
        &t(&format!(
            "<div class=r><div class=c>{w}{w}</div></div>{r}{row}"
        )),
    );
}

#[test]
fn children_without_a_box_in_the_flow_get_no_cell() {
    let empty = "<div title class=t> </div>";
    for inside in [
        " \n ",
        "<!-- comment -->",
        "<div class=x>text</div>",
        "<div class=a>text</div>",
        "<div class=n> <div class=x>text</div></div>",
        "<div style='display:table-column'>text</div>",
        "<div class=r> </div>",
    ] {
        let doc = load(&format!("<div title class=t>{inside}</div>"));
        assert_eq!(anonymous(&doc), 0, "{inside}");
        if !inside.contains("class=r") {
            same(&format!("<div title class=t>{inside}</div>"), empty);
        }
    }
    // HTML hides forms in tables, where the parser leaves them empty.
    let table = |form: &str| {
        format!("<table title>{form}<tbody>{form}<tr>{form}<td title>x</td></tr></table>")
    };
    same(&table("<form></form>"), &table(""));
}

#[test]
fn an_anonymous_row_takes_part_in_the_table() {
    // The column widths of a fixed table come from its first row.
    let cells = "<div title class=c style='width:30px'></div><div title class=c></div>";
    let page = |row: &str| {
        format!("<div title class=t style='table-layout:fixed;width:200px'>{row}</div>")
    };
    same(&page(cells), &page(&format!("<div class=r>{cells}</div>")));
    // Anonymous cells have no border to collapse, so the first real one counts.
    let page = |cell: &str| {
        format!(
            "<div title class=t style='border-collapse:collapse'>\
             <div class=r>{cell}<div title class=c style='border:4px solid'>x</div></div></div>"
        )
    };
    let doc = load(&page("text"));
    let cell = rects(&doc, ".c")[0];
    let table = rects(&doc, ".t")[0];
    assert_eq!(cell[1] - table[1], 4.);
}

fn anonymous(doc: &BaseDocument) -> usize {
    let nodes = doc.tree().iter();
    nodes
        .filter(|(_, node)| matches!(node.data, NodeData::AnonymousBlock(_)))
        .count()
}

/// The markup of the children of a node
fn serialize(doc: &BaseDocument, id: NodeId, out: &mut String) {
    for &child in &doc.get_node(id).unwrap().children {
        let node = doc.get_node(child).unwrap();
        if let Some(element) = node.element_data() {
            let tag = &element.name.local;
            *out += &format!("<{tag}");
            for attr in element.attrs() {
                *out += &format!(" {}='{}'", attr.name.local, attr.value);
            }
            *out += ">";
            serialize(doc, child, out);
            *out += &format!("</{tag}>");
        } else if let Some(text) = node.text_data() {
            *out += &text.content;
        }
    }
}

fn set_style(doc: &mut BaseDocument, id: NodeId, style: &str) {
    let name = blitz_dom::QualName::new(None, blitz_dom::ns!(), "style".into());
    doc.mutate().set_attribute(id, name, style);
}

/// After each change the page must equal a fresh one with the same markup, and own no more
/// anonymous boxes than that.
#[track_caller]
fn assert_fresh(doc: &mut BaseDocument, step: &str) {
    doc.resolve_at_time_origin();
    let body = doc.query_selector("body").unwrap().unwrap();
    let mut html = String::new();
    serialize(doc, body, &mut html);
    let fresh = load(&html);
    assert_eq!(
        rects(doc, "body *"),
        rects(&fresh, "body *"),
        "{step}: {html}"
    );
    assert_eq!(anonymous(doc), anonymous(&fresh), "{step}: {html}");
}

fn id(doc: &BaseDocument, selector: &str) -> NodeId {
    doc.query_selector(selector).unwrap().unwrap()
}

#[test]
fn inserting_and_removing_children() {
    let rows = "<div class=r id=r><div class=c id=c>cell</div></div>";
    let contexts = [
        ("t", format!("<div class=t id=p>{rows}</div>")),
        ("empty", "<div class=t id=p></div>".to_string()),
        (
            "text",
            "<div class=i id=p>text <b id=c>b</b></div>".to_string(),
        ),
        (
            "cells",
            "<div class=t id=p><div class=c id=c>cell</div></div>".to_string(),
        ),
        (
            "g",
            format!("<div class=t><div class=g id=p>{rows}</div></div>"),
        ),
        (
            "r",
            "<div class=t><div class=r id=p><div class=c id=c>cell</div></div></div>".into(),
        ),
        (
            "n",
            format!("<div class=t><div class=n id=p>{rows}</div></div>"),
        ),
    ];
    for (name, html) in &contexts {
        for child in [
            "text",
            "<div class=w></div>",
            "<span>s</span>",
            "<div class=c>c</div>",
        ] {
            let mut doc = load(&format!("{html}<p>after</p>"));
            let parent = id(&doc, "#p");
            let mut inserted = Vec::new();
            for step in ["append", "prepend", "again"] {
                let mut m = doc.mutate();
                let holder = m.create_element(blitz_dom::qual_name!("div", html), vec![]);
                m.set_inner_html(holder, child);
                let new = m.child_ids(holder)[0];
                m.remove_node(new);
                match m.child_ids(parent).first() {
                    Some(&first) if step == "prepend" => m.insert_nodes_before(first, &[new]),
                    _ => m.append_children(parent, &[new]),
                }
                m.remove_and_drop_node(holder);
                drop(m);
                inserted.push(new);
                assert_fresh(&mut doc, &format!("{name} {step}"));
            }
            for new in inserted {
                doc.mutate().remove_and_drop_node(new);
                assert_fresh(&mut doc, &format!("{name} remove"));
            }
        }
    }
}

#[test]
fn changing_the_display_of_parts_and_children() {
    let displays = [
        "block",
        "inline",
        "inline-table",
        "table",
        "table-row-group",
        "table-row",
        "table-cell",
        "table-caption",
        "contents",
        "none",
        "flex",
    ];
    for target in ["#t", "#g", "#r", "#c", "#d", "#s"] {
        let html = "one<div class=t id=t>text <div class=g id=g><b>bold</b><div class=r id=r>\
             <span id=s>span</span> text<div class=c id=c>cell</div><div class=w id=d>d</div>\
             </div></div>last</div>two";
        let mut doc = load(html);
        let target_id = id(&doc, target);
        for from in displays {
            for to in displays {
                for display in [from, to] {
                    set_style(&mut doc, target_id, &format!("display:{display}"));
                    assert_fresh(&mut doc, &format!("{target} {from} -> {to}"));
                }
            }
        }
        set_style(&mut doc, target_id, "");
        assert_fresh(&mut doc, target);
    }
}

#[test]
fn moving_a_row_out_of_its_table_frees_its_cells() {
    for display in ["", "display:none"] {
        let html = format!(
            "<div class=t><div class=r id=r>text<div class=c>cell</div>text</div></div>\
             <div id=to style='{display}'></div>"
        );
        let mut doc = load(&html);
        assert_eq!(anonymous(&doc), 2);
        let (row, to) = (id(&doc, "#r"), id(&doc, "#to"));
        doc.mutate().append_children(to, &[row]);
        assert_fresh(&mut doc, display);
        doc.mutate().remove_and_drop_node(row);
        assert_fresh(&mut doc, display);
        assert_eq!(anonymous(&doc), 0);
    }
}

#[test]
fn a_cell_inherits_from_its_row() {
    // The size comes from the row, in a first layout and after a change of the row alone.
    let html = "<div class=t><div class=g><div class=r id=r>text <b>b</b></div></div></div>";
    let mut doc = load(html);
    let row = id(&doc, "#r");
    let old = rects(&doc, ".t, b");
    for style in ["font-size:30px", "text-align:right", "color:red"] {
        set_style(&mut doc, row, style);
        assert_fresh(&mut doc, style);
    }
    set_style(&mut doc, row, "font-size:30px");
    assert_fresh(&mut doc, "font-size");
    assert_ne!(rects(&doc, ".t, b"), old);
}

/// The owners of generated content in and around a table
const OWNERS: [(&str, &str); 7] = [
    ("", "<div class=r><div title class=c>one</div></div>"),
    ("", "<div title class=c>one</div>"),
    ("", ""),
    (
        "<div class=r><div title class=c>one</div></div>",
        "<div title class=c>two</div>",
    ),
    ("<div title class=w></div>", "<div title class=w></div>"),
    ("<div title class=c>one</div>", "text <b title>two</b>"),
    ("text", " <b title>two</b>"),
];

#[test]
fn generated_content_is_wrapped_like_a_child() {
    for style in [
        "",
        "display:block;width:80px;height:20px",
        "display:table-cell;width:50px",
        "display:table-row",
        "display:table-row-group",
        "display:table-header-group",
        "display:table-footer-group",
        "display:table-caption",
        "display:table;border-spacing:2px",
        "display:contents",
        "display:none",
        "position:absolute",
        "float:left",
    ] {
        for (before, inside) in OWNERS {
            for owner in ["t", "g", "r", "n"] {
                for text in ["", "xx"] {
                    for (first, pseudo) in [(true, "before"), (false, "after")] {
                        let child = format!("<span style='{style}'>{text}</span>");
                        let (front, back) = if first { (&*child, "") } else { ("", &*child) };
                        let page = |attr: &str, front: &str, back: &str| {
                            let part =
                                format!("<div {attr} class={owner}>{front}{inside}{back}</div>");
                            if owner == "t" {
                                return part.replacen("<div", "<div title", 1);
                            }
                            format!("<div title class=t>{before}{part}{before}</div>")
                        };
                        let rule = format!("#o::{pseudo} {{ content: '{text}'; {style} }}");
                        let html = page("id=o", "", "");
                        same(
                            &format!("<style>{rule}</style>{html}"),
                            &format!("<style></style>{}", page("", front, back)),
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn generated_content_is_laid_out() {
    // css-display-3 2.5: "its children and pseudo-elements still generate boxes"
    for (rule, html) in [
        ("#t::before", "<div class=t id=t></div>"),
        ("#t::after", "<table class=t id=t></table>"),
        (
            "#x::before",
            "<div class=t id=t><div class=n id=x></div></div>",
        ),
        (
            "#x::after",
            "<div class=t id=t><div class=n><div class=n id=x></div></div></div>",
        ),
        (
            "#x::before",
            "<div class=t id=t><div class=g id=x></div></div>",
        ),
        (
            "#x::after",
            "<div class=t id=t><div class=r id=x></div></div>",
        ),
        (
            "#x::before",
            "<table class=t id=t><thead id=x></thead></table>",
        ),
        (
            "#x::after",
            "<table class=t id=t><tfoot id=x></tfoot></table>",
        ),
    ] {
        let style = "content: ''; display: block; width: 80px; height: 20px";
        let doc = load(&format!("<style>{rule} {{ {style} }}</style>{html}"));
        // With the spacing and the border
        assert_eq!(rects(&doc, "#t"), [[0., 0., 88., 28.]], "{rule} {html}");
    }
}

#[test]
fn changing_generated_content() {
    let style = "<style>
        .text::before { content: 'text' } .long::before { content: 'longer text' }
        .block::before { content: ''; display: block; width: 80px; height: 20px }
        .wide::before { content: ''; display: block; width: 90px; height: 20px }
        .cell::after { content: 'cell'; display: table-cell }
        .row::after { content: 'row'; display: table-row }
        .both::before { content: 'a' } .both::after { content: 'b' }
        .none::before { content: 'text'; display: none }
        .abs::before { content: 'text'; position: absolute }
        </style>";
    let classes = [
        "", "text", "long", "block", "wide", "cell", "row", "both", "none", "abs",
    ];
    let displays = [
        "table",
        "table-row-group",
        "table-row",
        "table-cell",
        "table-column",
        "contents",
        "none",
        "block",
    ];
    let rows = "<div class=g id=g><div class=r id=r><div class=c>cell</div></div></div>";
    for html in [
        format!("<div class=t id=t><div class=n id=n>{rows}</div></div>end"),
        "<div class=t id=t><div class=g id=g><div class=n id=n></div></div><div class=r id=r>\
         </div></div>end"
            .to_string(),
    ] {
        for target in ["#t", "#g", "#r", "#n"] {
            let mut doc = load(&format!("{html}{style}"));
            let target_id = id(&doc, target);
            let own = doc.get_node(target_id).unwrap();
            let own = own
                .attr(blitz_dom::local_name!("class"))
                .unwrap()
                .to_string();
            for from in classes {
                for to in classes {
                    for class in [from, to] {
                        let name = blitz_dom::QualName::new(None, blitz_dom::ns!(), "class".into());
                        let class = format!("{own} {class}");
                        doc.mutate().set_attribute(target_id, name, &class);
                        assert_fresh(&mut doc, &format!("{target} {from} -> {to}"));
                    }
                }
                // The boxes of the content come and go with its owner.
                for display in displays.into_iter().chain(displays.into_iter().rev()) {
                    set_style(&mut doc, target_id, &format!("display:{display}"));
                    if display == "table-column" {
                        // Its content stays around without boxes.
                        doc.resolve_at_time_origin();
                        continue;
                    }
                    assert_fresh(&mut doc, &format!("{target} {from} {display}"));
                }
                set_style(&mut doc, target_id, "");
            }
        }
    }
}
