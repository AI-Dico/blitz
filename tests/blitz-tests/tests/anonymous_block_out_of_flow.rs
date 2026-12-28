//! Floats, absolutely positioned boxes and `display: none` elements that follow inline content
//! belong to its anonymous block (CSS2 §9.2.1.1): they do not end the line.

use blitz_dom::node::Marker;
use blitz_test_harness::Harness;

/// `content` follows a 50px high block in a 200px wide container.
fn harness(content: &str) -> Harness {
    Harness::from_html(&format!(
        r#"<!DOCTYPE html><style>
            body {{ margin: 0; font-size: 0; line-height: 0; }}
            i, b {{ display: inline-block; vertical-align: top; width: 40px; height: 20px; }}
            .float {{ float: left; }}
            .abs {{ position: absolute; }}
            .none {{ display: none; }}
        </style>
        <div style="width: 200px"><div style="height: 50px"></div>{content}</div>"#
    ))
}

fn position(harness: &Harness, selector: &str) -> (f32, f32) {
    let rect = harness.layout_rect(selector);
    (rect.x, rect.y)
}

#[test]
fn float_after_inline_content_is_beside_it() {
    let harness = harness(r#"<i id="a"></i> <b id="float" class="float"></b> <i id="b"></i>"#);
    assert_eq!(position(&harness, "#float"), (0.0, 50.0));
    assert_eq!(position(&harness, "#a"), (40.0, 50.0));
    assert_eq!(position(&harness, "#b"), (80.0, 50.0));
    assert_eq!(harness.hit_node(20.0, 60.0), harness.node("#float"));
}

#[test]
fn absolute_box_after_inline_content_has_its_static_position_on_the_line() {
    let harness = harness(r#"<i></i><b id="abs" class="abs"></b><i id="b"></i>"#);
    assert_eq!(position(&harness, "#abs"), (40.0, 50.0));
    assert_eq!(position(&harness, "#b"), (40.0, 50.0));
}

#[test]
fn hidden_element_does_not_end_the_line() {
    let harness = harness(r#"<i></i><script></script><div class="none"></div><i id="b"></i>"#);
    assert_eq!(position(&harness, "#b"), (40.0, 50.0));
}

#[test]
fn float_after_inline_content_in_display_contents_is_beside_it() {
    let harness = harness(
        r#"<div style="display: contents">
            <i id="a"></i><b id="float" class="float"></b><i id="b"></i><div></div>
        </div>"#,
    );
    assert_eq!(position(&harness, "#a"), (40.0, 50.0));
    assert_eq!(position(&harness, "#b"), (80.0, 50.0));
}

#[test]
fn whitespace_before_a_float_takes_no_anonymous_block() {
    for content in [
        r#" <b id="float" class="float"></b> <i id="a"></i>"#,
        r#" <div style="display: contents">
            <b id="float" class="float"></b><i id="a"></i><div></div>
        </div>"#,
    ] {
        let harness = harness(content);
        let doc = harness.base();
        let float = doc.get_node(harness.node("#float")).unwrap();
        let parent = doc.get_node(float.layout_parent.get().unwrap()).unwrap();
        assert!(!parent.is_anonymous());
        assert_eq!(position(&harness, "#a"), (40.0, 50.0));
    }
}

#[test]
fn list_item_after_inline_content_keeps_its_number() {
    for class in ["float", "abs"] {
        let harness = harness(&format!(
            r#"<ol start="5"><li></li>Text<li id="item" class="{class}"></li><li id="last"></li></ol>"#
        ));
        let doc = harness.base();
        let marker = |selector| {
            let item = doc.get_node(harness.node(selector)).unwrap();
            let list_item = item.element_data().unwrap().list_item_data.as_ref();
            list_item.unwrap().marker.clone()
        };
        assert_eq!(marker("#item"), Marker::String("6. ".into()), "{class}");
        assert_eq!(marker("#last"), Marker::String("7. ".into()), "{class}");
    }
}
