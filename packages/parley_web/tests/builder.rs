//! `InlineBuilder` driving Parley the way a document engine would.

use parley::{
    BaseDirection, FontContext, InlineBox, Layout, LayoutContext, OverflowWrap, StyleProperty,
    TextStyle, TextWrapMode, WhiteSpaceCollapse, WordBreak,
};
use parley_web::{
    CaseTransform, EDGE_LEN, InlineBuilder, InlineBuilderScratch, TextCase, TextOffsetMap,
    TextTransform,
};
use std::range::Range;

fn build(
    root_transform: CaseTransform,
    f: impl FnOnce(&mut InlineBuilder<'_, ()>),
) -> (String, Layout<()>, TextOffsetMap) {
    build_with(&mut FontContext::new(), root_transform, f)
}

fn build_with(
    font_cx: &mut FontContext,
    root_transform: CaseTransform,
    f: impl FnOnce(&mut InlineBuilder<'_, ()>),
) -> (String, Layout<()>, TextOffsetMap) {
    let mut layout_cx = LayoutContext::new();
    let mut scratch = InlineBuilderScratch::default();
    let runs = layout_cx.style_run_builder(font_cx, 1.0, true);
    let mut builder =
        InlineBuilder::new(runs, &mut scratch, normal(), root_transform, String::new());
    f(&mut builder);
    let mut layout = Layout::new();
    let (text, map) = builder.build_into(&mut layout);
    (text, layout, map)
}

/// `white-space-collapse: collapse` (Parley's default preserves white space).
fn normal() -> TextStyle<'static, 'static, ()> {
    TextStyle {
        white_space_collapse: WhiteSpaceCollapse::Collapse,
        ..TextStyle::default()
    }
}

fn wrap_mode(wrap: TextWrapMode) -> TextStyle<'static, 'static, ()> {
    TextStyle {
        text_wrap_mode: wrap,
        ..normal()
    }
}

fn inline_box(id: u64) -> InlineBox {
    InlineBox {
        id,
        index: 0,
        width: 1.0,
        height: 1.0,
        baseline: None,
        vertical_align: Default::default(),
    }
}

#[test]
fn white_space_collapses_across_spans() {
    // `a <b> b </b> c`
    let (text, _, map) = build(CaseTransform::NONE, |b| {
        b.push_text(1, "a ");
        b.push_span(normal(), CaseTransform::NONE);
        b.push_text(2, " b ");
        b.pop_span();
        b.push_text(3, " c ");
    });
    assert_eq!(text, "a b c");
    assert_eq!(map.layout_offset(2, 1), Some(2));
    assert_eq!(map.layout_offset(3, 1), Some(4));
}

#[test]
fn wrappable_space_after_nowrap_span() {
    // `<nobr>a<i> </i>b<i> </i>c</nobr>` with `i { white-space: normal }`: each kept space
    // starts in the `nobr` but wraps.
    let (text, mut layout, _) = build(CaseTransform::NONE, |b| {
        b.push_span(wrap_mode(TextWrapMode::NoWrap), CaseTransform::NONE);
        b.push_text(1, "a ");
        b.push_span(wrap_mode(TextWrapMode::Wrap), CaseTransform::NONE);
        b.push_text(2, " ");
        b.pop_span();
        b.push_text(3, "b ");
        b.push_span(wrap_mode(TextWrapMode::Wrap), CaseTransform::NONE);
        b.push_text(4, " ");
        b.pop_span();
        b.push_text(5, "c");
        b.pop_span();
    });
    assert_eq!(text, "a b c");
    // Root, `nobr`, two `i`s, and one wrappable copy of `nobr` shared by both spaces.
    assert_eq!(layout.styles().len(), 5);
    layout.break_all_lines(Some(0.0));
    assert_eq!(layout.len(), 3);
}

#[test]
fn pending_space_outlives_its_span() {
    // `<nobr>a </nobr>b`: the space is kept with the `nobr`'s style, so no line break.
    let (text, mut layout, map) = build(CaseTransform::NONE, |b| {
        b.push_span(wrap_mode(TextWrapMode::NoWrap), CaseTransform::NONE);
        b.push_text(1, "a ");
        b.pop_span();
        b.push_text(2, "b");
    });
    assert_eq!(text, "a b");
    assert_eq!(map.layout_offset(2, 0), Some(2));
    layout.break_all_lines(Some(0.0));
    assert_eq!(layout.len(), 1);
}

#[test]
fn pending_space_keeps_its_span_after_a_sibling_opens() {
    // `<nobr>a </nobr><i>b</i>`: the space keeps the `nobr`'s style, not the `i`'s.
    let (text, mut layout, _) = build(CaseTransform::NONE, |b| {
        b.push_span(wrap_mode(TextWrapMode::NoWrap), CaseTransform::NONE);
        b.push_text(1, "a ");
        b.pop_span();
        b.push_span(wrap_mode(TextWrapMode::Wrap), CaseTransform::NONE);
        b.push_text(2, "b");
        b.pop_span();
    });
    assert_eq!(text, "a b");
    layout.break_all_lines(Some(0.0));
    assert_eq!(layout.len(), 1);
}

#[test]
fn modified_span_white_space() {
    // `display: contents` with `white-space: pre` on its own text only.
    let (text, _, _) = build(CaseTransform::NONE, |b| {
        b.push_modified_span(
            [StyleProperty::WhiteSpaceCollapse(
                WhiteSpaceCollapse::Preserve,
            )],
            CaseTransform::NONE,
        );
        b.push_text(1, "a  b");
        b.pop_span();
        b.push_text(2, "  c");
    });
    assert_eq!(text, "a  b c");
}

#[test]
fn capitalize_restarts_after_inline_boxes() {
    let capitalize = CaseTransform::new(
        TextTransform {
            case: TextCase::Capitalize,
            ..TextTransform::NONE
        },
        WhiteSpaceCollapse::Collapse,
        "",
    );
    let (text, layout, map) = build(capitalize, |b| {
        b.push_text(1, "ab");
        let index = b.push_inline_box(2, inline_box(2));
        assert_eq!(index, 2);
        b.push_text(3, "cd");
    });
    assert_eq!(text, "Ab\u{FFFC}Cd");
    assert_eq!(map.layout_range(2), Some(Range::from(2..5)));
    assert_eq!(layout.inline_boxes().len(), 1);
}

#[test]
fn first_letter_override_preserves_later_changes() {
    let uppercase = CaseTransform::new(
        TextTransform {
            case: TextCase::Uppercase,
            ..TextTransform::NONE
        },
        WhiteSpaceCollapse::Collapse,
        "",
    );
    let (text, _, map) = build(uppercase, |b| {
        b.push_text_with_first_letter(
            1,
            "  aß  z",
            2..3,
            normal(),
            CaseTransform::new(
                TextTransform {
                    full_width: true,
                    ..TextTransform::NONE
                },
                WhiteSpaceCollapse::Collapse,
                "",
            ),
        );
        b.push_text(2, " tail");
    });
    assert_eq!(text, "ａSS Z TAIL");
    assert_eq!(map.layout_offset(1, 3), Some(3));
    assert_eq!(map.layout_offset(1, 4), Some(5));
    assert_eq!(map.layout_offset(2, 0), Some(7));
    assert_eq!(
        map.source_position(3, parley_web::Affinity::Downstream),
        Some((1, 3))
    );
}

/// An edge without a width.
fn edge() -> InlineBox {
    InlineBox {
        width: 0.0,
        height: 0.0,
        ..inline_box(9)
    }
}

/// `text` with `|` for the four characters of each edge.
fn plain(text: &str) -> String {
    text.replace("\u{FFFC}\u{FFFC}\u{FFFC}\u{FFFC}", "|")
}

#[test]
fn white_space_collapses_through_edges() {
    // `a <b> b </b> c<b> </b>`
    let (text, layout, map) = build(CaseTransform::NONE, |b| {
        b.push_text(1, "a ");
        b.push_span(normal(), CaseTransform::NONE);
        b.push_start_edge(edge());
        b.push_text(2, " b ");
        b.push_end_edge(edge(), false);
        b.pop_span();
        b.push_text(3, " c");
        b.push_span(normal(), CaseTransform::NONE);
        b.push_start_edge(edge());
        b.push_text(4, " ");
        b.push_end_edge(edge(), false);
        b.pop_span();
    });
    assert_eq!(plain(&text), "a |b |c||");
    assert_eq!(layout.inline_boxes().len(), 4);
    let at = |c| text.find(c);
    assert_eq!(map.layout_offset(1, 2), Some(2));
    assert_eq!(map.layout_offset(2, 1), at('b'));
    assert_eq!(map.layout_offset(3, 1), at('c'));
    // Between the edges
    assert_eq!(map.layout_offset(4, 1), Some(text.len() - EDGE_LEN));
}

#[test]
fn an_end_edge_goes_before_the_break_that_ends_the_span() {
    // `<b>a<br> </b>` and `<b>a\n</b>`, both with ` c` after them
    let (text, _, map) = build(CaseTransform::NONE, |b| {
        b.push_span(normal(), CaseTransform::NONE);
        b.push_text(1, "a");
        b.push_line_break(2);
        b.push_text(3, " ");
        b.push_end_edge(edge(), false);
        b.pop_span();
        b.push_text(4, " c");
    });
    assert_eq!(plain(&text), "a|\nc");
    let end = text.find('\n').unwrap();
    assert_eq!(map.layout_offset(2, 0), Some(end));
    assert_eq!(map.layout_offset(2, 1), Some(end + 1));
    assert_eq!(map.layout_offset(4, 1), Some(end + 1));

    let (text, _, map) = build(CaseTransform::NONE, |b| {
        b.push_span(TextStyle::default(), CaseTransform::NONE);
        b.push_text(1, "a\n");
        b.push_end_edge(edge(), false);
        b.pop_span();
        b.push_text(2, " c");
    });
    assert_eq!(plain(&text), "a|\nc");
    assert_eq!(map.layout_offset(1, 2), Some(text.len() - 1));
}

#[test]
fn edges_keep_the_opportunities_to_wrap() {
    let texts = [
        "aa bb-cc  dd",
        "漢字kana漢字",
        "한글 text",
        "(a) b, c",
        "a\u{200b}b\u{2060} c",
    ];
    let mut font_cx = FontContext::new();
    for (word_break, overflow_wrap) in [
        (WordBreak::Normal, OverflowWrap::Normal),
        (WordBreak::BreakAll, OverflowWrap::Normal),
        (WordBreak::KeepAll, OverflowWrap::Normal),
        (WordBreak::Normal, OverflowWrap::Anywhere),
    ] {
        let style = || TextStyle {
            word_break,
            overflow_wrap,
            ..normal()
        };
        let mut lines = |text: &str, span: std::ops::Range<usize>, with_edges: bool| {
            let (laid_out, mut layout, _) = build_with(&mut font_cx, CaseTransform::NONE, |b| {
                b.push_span(style(), CaseTransform::NONE);
                b.push_text(1, &text[..span.start]);
                b.push_span(style(), CaseTransform::NONE);
                if with_edges {
                    b.push_start_edge(edge());
                }
                b.push_text(2, &text[span.clone()]);
                if with_edges {
                    b.push_end_edge(edge(), false);
                }
                b.pop_span();
                b.push_text(3, &text[span.end..]);
            });
            layout.break_all_lines(Some(0.0));
            layout
                .lines()
                .map(|line| plain(&laid_out[line.text_range()]))
                .collect::<Vec<_>>()
        };
        for text in texts {
            let ends = || (text.char_indices().map(|(i, _)| i)).chain([text.len()]);
            for start in ends() {
                for end in ends().filter(|end| *end > start) {
                    let expected = lines(text, start..end, false);
                    let actual = lines(text, start..end, true);
                    let stripped: Vec<_> = actual.iter().map(|l| l.replace('|', "")).collect();
                    // White space before an end edge doesn't hang at the end of a line, so an
                    // emergency break can go before it
                    if overflow_wrap == OverflowWrap::Normal || !text[start..end].ends_with(' ') {
                        assert_eq!(stripped, expected, "{word_break:?} {text:?} {start}..{end}");
                    }
                    // Neither edge is alone at the other side of a break
                    for line in &actual {
                        assert!(line.trim_end().trim_matches('|') != "", "{actual:?}");
                    }
                }
            }
        }
    }
}

#[test]
fn the_parent_wraps_beside_the_edges_of_a_span_that_does_not() {
    let cases: [([&str; 3], &[&str]); 3] = [
        (["aa ", "b b", " cc"], &["aa ", "|b b| ", "cc"]),
        // The white space around the edges is that of the span
        (["aa", " b b ", "cc"], &["aa| b b |cc"]),
        (["a-", "b b-", "c"], &["a-", "|b b-|", "c"]),
    ];
    for (texts, expected) in cases {
        let (text, mut layout, _) = build(CaseTransform::NONE, |b| {
            b.push_text(1, texts[0]);
            let nowrap = TextStyle {
                text_wrap_mode: TextWrapMode::NoWrap,
                ..normal()
            };
            b.push_span(nowrap, CaseTransform::NONE);
            b.push_start_edge(edge());
            b.push_text(2, texts[1]);
            b.push_end_edge(edge(), false);
            b.pop_span();
            b.push_text(3, texts[2]);
        });
        layout.break_all_lines(Some(0.0));
        let lines = layout.lines().map(|line| plain(&text[line.text_range()]));
        assert_eq!(lines.collect::<Vec<_>>(), expected);
    }
}

/// Boxes at all places of many short texts. The edges must leave the order of the text alone, and be
/// beside the content of their own box.
#[test]
fn edges_stay_beside_their_content_in_bidirectional_text() {
    let mut font_cx = FontContext::new();
    let alphabet = [
        "a", "b", "א", "ב", "ع", "1", "2", " ", " ", ".", "(", ")", "%", ",",
    ];
    let mut state = 1u32;
    let mut random = |n: usize| {
        state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (state >> 16) as usize % n
    };
    let (mut count, mut torn_numbers) = (0, 0);
    for round in 0..500 {
        let chars: Vec<&str> = (0..7).map(|_| alphabet[random(alphabet.len())]).collect();
        let base_direction = [BaseDirection::Ltr, BaseDirection::Rtl][round % 2];
        // An outer box and one in it, either of which can be empty
        let mut at = [random(8), random(8), random(8), random(8)];
        at.sort();
        let [start, inner_start, inner_end, end] = at;
        let lay_out = |font_cx: &mut FontContext, with_edges: bool| {
            let mut layout_cx = LayoutContext::new();
            let mut scratch = InlineBuilderScratch::default();
            let runs = layout_cx.style_run_builder(font_cx, 1.0, true);
            let style = TextStyle::default();
            let mut b = InlineBuilder::new(
                runs,
                &mut scratch,
                style,
                CaseTransform::NONE,
                String::new(),
            );
            b.set_base_direction(base_direction);
            for index in 0..=chars.len() {
                // The inner box is in the outer one when both start or end here
                for starts in [start, inner_start] {
                    if index == starts && with_edges {
                        b.push_span(TextStyle::default(), CaseTransform::NONE);
                        b.push_start_edge(edge());
                    }
                }
                if with_edges {
                    if index == inner_end {
                        b.push_end_edge(edge(), false);
                        b.pop_span();
                    }
                    if index == end {
                        b.push_end_edge(edge(), false);
                        b.pop_span();
                    }
                }
                if let Some(text) = chars.get(index) {
                    b.push_text(index as u64, text);
                }
            }
            let mut layout = Layout::new();
            let (text, map) = b.build_into(&mut layout);
            layout.break_all_lines(None);
            let edges: Vec<_> = scratch.edges().collect();
            (text, layout, map, edges)
        };
        // Each character or edge in visual order
        let order = |(text, layout, map, edges): &(String, Layout<()>, TextOffsetMap, Vec<_>)| {
            let _ = text;
            let mut order = Vec::new();
            for line in layout.lines() {
                for cluster in line
                    .runs()
                    .flat_map(|run| run.visual_clusters().collect::<Vec<_>>())
                {
                    let at = cluster.text_range().start;
                    let edge = edges.iter().position(|&(start, _): &(usize, bool)| {
                        (start..start + EDGE_LEN).contains(&at)
                    });
                    match edge {
                        Some(edge) => {
                            if layout.inline_boxes().any(|it| it.index == at) {
                                order.push(Err(edge));
                            }
                        }
                        None => {
                            let node = (0..chars.len()).find(|&node| {
                                map.layout_range(node as u64)
                                    .is_some_and(|r| r.contains(&at))
                            });
                            order.push(Ok(node.unwrap()));
                        }
                    }
                }
            }
            order
        };
        let expected = order(&lay_out(&mut font_cx, false));
        let laid_out = lay_out(&mut font_cx, true);
        let actual = order(&laid_out);
        let name = format!("{base_direction:?} {chars:?} {at:?} {actual:?}");
        count += 1;
        if actual.iter().filter(|it| it.is_ok()).ne(expected.iter()) {
            torn_numbers += 1;
            // Only where a box starts or ends right beside a number, with no space there
            let is_number = |at: usize| {
                let [before, after] = [at.wrapping_sub(1), at].map(|at| chars.get(at));
                (before.zip(after)).is_some_and(|(before, after)| {
                    [before, after].into_iter().any(|c| "12%,.".contains(*c))
                        && [before, after].into_iter().all(|c| *c != " ")
                })
            };
            assert!(at.into_iter().any(is_number), "{name} {expected:?}");
            continue;
        }
        // The edges in the text are those of the outer start, inner start, inner end and outer end,
        // unless the inner box is empty at the end of the outer one
        assert_eq!(laid_out.3.len(), 4);
        for (edge, range) in [
            (0, start..end),
            (1, inner_start..inner_end),
            (2, inner_start..inner_end),
            (3, start..end),
        ] {
            let position = actual.iter().position(|it| *it == Err(edge)).unwrap();
            let is_left = laid_out.3[edge].1;
            let beside = if is_left {
                actual[position..].iter().find_map(|it| it.ok())
            } else {
                actual[..position].iter().rev().find_map(|it| it.ok())
            };
            if !range.is_empty() {
                assert!(
                    beside.is_some_and(|it| range.contains(&it)),
                    "edge {edge} of {name}"
                );
            }
        }
    }
    println!("{torn_numbers} of {count} tear a number apart");
}
