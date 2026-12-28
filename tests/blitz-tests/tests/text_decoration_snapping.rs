//! Axis-aligned `solid` and `double` text-decoration lines must snap their
//! edges to device pixels so 1px lines render crisply instead of straddling two
//! rows with anti-aliased blur, and lines that meet show no seam.

use anyrender::render_to_buffer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_paint::paint_scene;
use blitz_test_harness::{Harness, HarnessOptions};

fn render_html(html: &str, width: u32, height: u32, scale: f32) -> (Vec<u8>, u32, u32) {
    let mut harness = Harness::from_html_with(
        html,
        HarnessOptions {
            width,
            height,
            scale,
            ..Default::default()
        },
    );
    let device_w = (width as f32 * scale).round() as u32;
    let device_h = (height as f32 * scale).round() as u32;
    let rgba = render_to_buffer::<VelloCpuImageRenderer, _>(
        |scene| {
            paint_scene(
                scene,
                &mut harness.base_mut(),
                1.0,
                device_w,
                device_h,
                0,
                0,
            )
        },
        device_w,
        device_h,
    );
    (rgba, device_w, device_h)
}

/// Inspect a vertical column `x` and return `(solid_black_rows, gray_antialiased_rows)`.
fn classify_column(rgba: &[u8], w: u32, h: u32, x: u32) -> (Vec<u32>, Vec<(u32, u8)>) {
    let mut black = Vec::new();
    let mut gray = Vec::new();
    for y in 0..h {
        let i = ((y * w + x) * 4) as usize;
        let r = rgba[i];
        if r == 0 {
            black.push(y);
        } else if r < 255 {
            gray.push((y, r));
        }
    }
    (black, gray)
}

#[test]
fn solid_text_decorations_snap_to_device_pixels() {
    let html = r#"<html><body style="margin:0;background:#fff;font:20px/40px sans-serif">
        <div style="color:transparent;text-decoration:underline solid #000 1px;text-underline-offset:2.3px">MMMMMMMM</div>
        <div style="color:transparent;text-decoration:overline solid #000 1px">MMMMMMMM</div>
        <div style="color:transparent;text-decoration:line-through solid #000 1px">MMMMMMMM</div>
    </body></html>"#;

    let (rgba, w, h) = render_html(html, 200, 120, 1.0);
    let (black, gray) = classify_column(&rgba, w, h, 40);
    assert_eq!(
        gray,
        Vec::new(),
        "solid 1px text decorations should not blur across adjacent rows"
    );
    assert_eq!(
        black.len(),
        3,
        "expected 3 crisp 1px lines (underline, overline, line-through), got rows {black:?}"
    );
}

#[test]
fn solid_text_decorations_end_at_a_device_pixel() {
    // Six boxes that meet between two pixels: WPT css/css-text-decor/text-underline-offset-calc.html.
    let page = |spans: &str, style: &str| {
        format!(
            "<body style='margin:0;background:#fff'><style>span {{ text-decoration: \
             underline solid #000 4px }}</style><div style='display:flex;color:transparent;\
             font:22px/40px sans-serif;{style}'>{spans}</div>"
        )
    };
    let count = |rgba: &[u8], test: fn(u8) -> bool| {
        rgba.chunks_exact(4).filter(|p| test(p[0])).count() as u32
    };
    let split = "<span>X</span>".repeat(6);
    for style in ["", "margin-left:10.4px", "transform:translateX(10.4px)"] {
        for scale in [1.0, 1.25] {
            let (rgba, ..) = render_html(&page(&split, style), 200, 40, scale);
            let gray = count(&rgba, |r| r > 0 && r < 255);
            assert_eq!(gray, 0, "{style} at {scale}");
            let (whole, ..) = render_html(&page("<span>XXXXXX</span>", style), 200, 40, scale);
            let black = [&rgba, &whole].map(|rgba| count(rgba, |r| r == 0));
            assert!(black[0] > 0, "{style} at {scale}");
            assert_eq!(black[0], black[1], "{style} at {scale}");
        }
    }
}

#[test]
fn the_shadow_of_a_decoration_has_no_seam() {
    // Each letter casts the part of the line that is under it.
    let letters = "<b style='text-shadow:0 0 #000'>X</b>".repeat(6);
    for style in ["", "margin-left:10.4px", "transform:translateX(10.4px)"] {
        let html = format!(
            "<body style='margin:0;background:#fff'><div style='font:22px/40px sans-serif;\
             color:transparent;text-decoration:underline solid transparent 4px;\
             text-underline-offset:7px;{style}'>{letters}"
        );
        let (rgba, w, _) = render_html(&html, 200, 40, 1.0);
        let row = &rgba[36 * w as usize * 4..][..w as usize * 4];
        let count = |test: fn(u8) -> bool| row.chunks_exact(4).filter(|p| test(p[0])).count();
        assert!(count(|r| r == 0) > 80, "{style}");
        assert_eq!(count(|r| r > 0 && r < 255), 0, "{style}");
    }
    // A turned line has no pixel columns to end at, but keeps its shadow.
    let html = "<body style='margin:0;background:#fff'><div style='font:22px/40px sans-serif;\
                width:100px;margin:30px;transform:rotate(90deg);color:transparent;\
                text-decoration:underline solid transparent 4px'>\
                X<b style='text-shadow:0 0 #000'>&nbsp;&nbsp;&nbsp;&nbsp;</b>X";
    let (rgba, ..) = render_html(html, 200, 100, 1.0);
    let black = rgba.chunks_exact(4).filter(|p| p[0] < 50).count();
    assert!(black > 50, "{black}");
}

#[test]
fn an_automatic_inset_is_in_css_pixels() {
    let black = |inset: &str| {
        let html = format!(
            "<body style='margin:0;background:#fff'><span style='font:25px/40px sans-serif;\
             color:transparent;text-decoration:underline solid #000 1px;\
             text-decoration-inset:{inset}'>XXXX"
        );
        let (rgba, ..) = render_html(&html, 200, 40, 2.0);
        rgba.chunks_exact(4).filter(|p| p[0] == 0).count()
    };
    // 2px at each end of a line that is two rows thick.
    assert_eq!(black("auto") + 2 * (2 * 2) * 2, black("0px"));
}

#[test]
fn double_text_decoration_snaps_at_fractional_scale() {
    let html = r#"<html><body style="margin:0;background:#fff;font:20px/40px sans-serif">
        <div style="color:transparent;text-decoration:underline double #000 1px;text-underline-offset:2.3px">MMMMMMMM</div>
    </body></html>"#;

    for scale in [1.0f32, 1.25, 1.5] {
        let (rgba, w, h) = render_html(html, 200, 60, scale);
        let (black, gray) = classify_column(&rgba, w, h, (40.0 * scale) as u32);
        assert_eq!(
            gray,
            Vec::new(),
            "scale {scale}: double 1px underline should not blur across adjacent rows"
        );
        assert_eq!(
            black.len(),
            2,
            "scale {scale}: expected 2 crisp 1px rows for double underline, got {black:?}"
        );
        assert!(
            black[1] - black[0] >= 2,
            "scale {scale}: double underline lines should have at least a 1px gap, got {black:?}"
        );
    }
}

#[test]
fn rotated_text_decoration_still_paints() {
    let html = r#"<html><body style="margin:0;background:#fff;font:20px/40px sans-serif">
        <div style="margin:30px;transform:rotate(15deg);color:transparent;text-decoration:underline solid #000 2px">MMMMMMMM</div>
    </body></html>"#;

    let (rgba, _w, _h) = render_html(html, 200, 120, 1.0);
    let non_white = rgba.chunks_exact(4).filter(|px| px[0] < 250).count();
    assert!(
        non_white > 50,
        "rotated solid text decoration should still paint via stroke fallback (got {non_white} pixels)"
    );
}
