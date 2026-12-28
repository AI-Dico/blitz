//! A block places its floats in the block formatting context around it and flows around the
//! floats that are already there, so its cached layout only holds away from floats.

use blitz_test_harness::Harness;

#[test]
fn flex_item_contains_a_nested_float_in_every_measurement() {
    // The base size and the automatic minimum size of the item are two measurements of it.
    let harness = Harness::from_html(
        r#"<div style="display:flex;flex-direction:column;width:100px;height:60px">
            <div id="item"><div>
                <div style="height:10px"></div>
                <div style="float:left;width:50px;height:100px"></div>
            </div></div>
        </div>"#,
    );
    assert_eq!(harness.layout_rect("#item").height, 110.0);
}

#[test]
fn blocks_away_from_floats_are_cached() {
    let is_cached = |html: &str| {
        let harness = Harness::from_html(html);
        let doc = harness.base();
        let node = doc.get_node(harness.node("#block")).unwrap();
        !node.cache().is_empty()
    };
    let reaches_up = r#"<div id="block" style="padding-top:1px">
        <div style="margin-top:-30px;height:50px"></div>
    </div>"#;
    let float =
        r#"<div style="float:left;width:50px;height:10px"></div><div style="height:40px"></div>"#;
    assert!(is_cached(reaches_up));
    assert!(!is_cached(&format!("{float}{reaches_up}")));
    // A line never starts above its block
    assert!(is_cached(&format!(
        r#"{float}<div id="block">x<img style="margin-top:-30px;width:10px;height:10px"></div>"#
    )));
}
