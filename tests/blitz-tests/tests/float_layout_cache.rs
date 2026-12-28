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
