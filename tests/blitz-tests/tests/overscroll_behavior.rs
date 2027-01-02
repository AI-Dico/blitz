use blitz_dom::{
    DocGuard, DocGuardMut, Document, DocumentConfig, EventDriver, EventHandler, NodeId, Point,
};
use blitz_html::{HtmlDocument, HtmlProvider};
use blitz_test_harness::Harness;
use blitz_traits::events::{DomEvent, EventState, UiEvent};
use blitz_traits::shell::{ColorScheme, Viewport};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

/// Scroll a 100px scroller holding a 1000px child past its end on both axes, returning the
/// page's scroll offset.
fn overscroll(scroller_style: &str) -> (f64, f64) {
    let mut harness = Harness::from_html(&format!(
        r#"<html><body style="margin:0; width:3000px; height:3000px">
            <div style="width:100px; height:100px; overflow:auto; {scroller_style}">
                <div style="width:1000px; height:1000px"></div>
            </div>
        </body></html>"#
    ));
    harness.wheel_at(50.0, 50.0, -1000.0, -1000.0);
    let page = harness.base().viewport_scroll();
    (page.x, page.y)
}

#[test]
fn contain_stops_scroll_chaining() {
    assert_eq!(overscroll(""), (100.0, 100.0));
    assert_eq!(overscroll("overscroll-behavior: contain"), (0.0, 0.0));
}

#[test]
fn overscroll_behavior_applies_per_axis() {
    assert_eq!(overscroll("overscroll-behavior-y: contain"), (100.0, 0.0));
}

#[test]
fn overscroll_behavior_ignored_on_non_scroll_container() {
    let mut harness = Harness::from_html(
        r#"<html><body style="margin:0; height:3000px">
            <div style="overscroll-behavior: contain">
                <div style="height:100px"></div>
            </div>
        </body></html>"#,
    );
    harness.wheel_at(50.0, 50.0, 0.0, -100.0);
    assert_eq!(harness.base().viewport_scroll().y, 100.0);
}

/// What a nested document does not scroll goes on to the scrollers around it.
#[test]
fn nested_documents_chain_to_the_page() {
    // The offsets of the nested document and of the page after two wheel events by 100px
    for (html, body, height, offsets) in [
        ("", "overflow:hidden", 300, (0.0, 200.0)),
        ("", "", 50, (0.0, 200.0)),
        ("", "", 300, (150.0, 50.0)),
        ("overscroll-behavior:contain", "", 300, (150.0, 0.0)),
        ("", "overscroll-behavior:contain", 300, (150.0, 50.0)),
        (
            "overscroll-behavior:contain",
            "overflow:hidden",
            300,
            (0.0, 200.0),
        ),
    ] {
        let inner = format!(
            "<!DOCTYPE html><html style='{html}'><body style='margin:0;{body}'><div style='height:{height}px'></div></body></html>"
        );
        let mut harness = Harness::from_html(&format!(
            "<!DOCTYPE html><body style='margin:0;height:3000px'><iframe srcdoc=\"{inner}\" style='display:block;border:0;width:150px;height:150px'></iframe></body>"
        ));
        harness.pump();
        let iframe = harness.node("iframe");
        for _ in 0..2 {
            let y = harness.base().viewport_scroll().y;
            // The page moves away from under the pointer
            harness.base_mut().set_viewport_scroll(Point::ZERO);
            harness.wheel_at(50.0, 50.0, 0.0, -100.0);
            let moved = harness.base().viewport_scroll().y;
            (harness.base_mut()).set_viewport_scroll(Point {
                x: 0.0,
                y: y + moved,
            });
        }
        let doc = harness.base();
        let nested = doc.get_node(iframe).unwrap().subdoc().unwrap().inner();
        let found = (nested.viewport_scroll().y, doc.viewport_scroll().y);
        assert_eq!(found, offsets, "{html:?} {body:?} {height}");
    }
}

/// A document whose page prevents the default action of events while the flag is set
struct Page(HtmlDocument, Rc<Cell<bool>>);

struct Listener(Rc<Cell<bool>>);

impl EventHandler for Listener {
    fn handle_event(
        &mut self,
        _: &[NodeId],
        _: &mut DomEvent,
        _: &mut dyn Document,
        state: &mut EventState,
    ) {
        if self.0.get() {
            state.prevent_default();
        }
    }
}

impl Document for Page {
    fn inner(&self) -> DocGuard<'_> {
        self.0.inner()
    }

    fn inner_mut(&mut self) -> DocGuardMut<'_> {
        self.0.inner_mut()
    }

    fn handle_ui_event(&mut self, event: UiEvent) {
        let listener = Listener(self.1.clone());
        EventDriver::new(&mut self.0, listener).handle_ui_event(event);
    }
}

#[test]
fn a_nested_page_that_handles_the_wheel_keeps_it() {
    let nested = HtmlDocument::from_html(
        "<!DOCTYPE html><body style='margin:0;overflow:hidden'><div style='height:300px'></div>",
        DocumentConfig {
            viewport: Some(Viewport::new(150, 150, 1.0, ColorScheme::Light)),
            html_parser_provider: Some(Arc::new(HtmlProvider) as _),
            ..Default::default()
        },
    );
    let prevents = Rc::new(Cell::new(false));
    let mut harness = Harness::from_html(
        "<!DOCTYPE html><body style='margin:0;height:3000px'><div id=host style='width:150px;height:150px'></div></body>",
    );
    let host = harness.node("#host");
    (harness.base_mut()).set_sub_document(host, Box::new(Page(nested, prevents.clone())));
    harness.pump();
    harness.wheel_at(50.0, 50.0, 0.0, -20.0);
    assert_eq!(harness.base().viewport_scroll().y, 20.0);
    prevents.set(true);
    harness.wheel_at(50.0, 50.0, 0.0, -20.0);
    assert_eq!(harness.base().viewport_scroll().y, 20.0);
}
