//! What Parley has to know about the edges of spans.
//!
//! Parley only knows atomic inlines, which it lets lines wrap before and after, and which are neutral
//! in the bidirectional algorithm. The edges of a span (its margins, borders and padding) must leave
//! the opportunities to wrap as they are without them, and stay beside the content that they enclose.
//! So the text is analyzed without its edges, and what that finds at an edge is told to Parley by the
//! characters around that of the edge's box. All of them are default ignorable, so they have no width.

use std::ops::Range;

use parley::{BaseDirection, LineBreakContext, LineBreakOverrideFn};
use parley_engine::{Analysis, AnalysisDataSources, AnalysisOptions, Analyzer, LineBreakConfig};

use crate::INLINE_BOX_CHAR;
use crate::collapse::{EDGE_CHARS, EDGE_LEN, Edge, edge_box_char};

// The first character of an edge tells whether a line can wrap before it, and the last one whether it
// can after it. Between them are that of the box and, on its outer side, one of a direction or `FILL`.
const START: char = '\u{206a}';
const START_WRAP: char = '\u{206b}';
const FILL: char = '\u{206e}';
const END: char = '\u{206d}';
const END_WRAP: char = '\u{206c}';
const LEFT_TO_RIGHT: char = '\u{200e}';
const RIGHT_TO_LEFT: char = '\u{200f}';

pub(crate) static EDGE_BREAKS: &LineBreakOverrideFn =
    &(edge_break as fn(LineBreakContext) -> Option<bool>);

fn edge_break(context: LineBreakContext) -> Option<bool> {
    let is_start = |c| matches!(c, START | START_WRAP);
    let (before, after) = (context.before, context.after);
    if is_start(after) {
        Some(after == START_WRAP || before == END_WRAP)
    } else if matches!(after, FILL | END | END_WRAP) || is_start(before) || before == FILL {
        Some(false)
    } else if matches!(before, END | END_WRAP) {
        Some(before == END_WRAP)
    } else {
        // Between the box and a direction
        (context.before_before.is_some_and(is_start)).then_some(false)
    }
}

/// Finds the opportunities and the levels at the edges of one inline formatting context.
#[derive(Default)]
pub(crate) struct EdgeBreaks {
    /// The line breaking rules of the text, where they are not the default.
    configs: Vec<(Range<usize>, LineBreakConfig)>,
    /// The characters of each edge and where they go.
    markers: Vec<(usize, [char; EDGE_CHARS])>,
    left_edges: Vec<bool>,
    pub(crate) base_direction: BaseDirection,
    analyzer: Analyzer,
    analysis: Analysis,
}

impl std::fmt::Debug for EdgeBreaks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EdgeBreaks").finish_non_exhaustive()
    }
}

impl EdgeBreaks {
    pub(crate) fn clear(&mut self) {
        self.configs.clear();
        self.markers.clear();
        self.left_edges.clear();
        self.base_direction = AnalysisOptions::default().base_direction;
    }

    pub(crate) fn edges(&self) -> impl Iterator<Item = (usize, bool)> {
        let starts = self.markers.iter().map(|&(start, _)| start);
        starts.zip(self.left_edges.iter().copied())
    }

    pub(crate) fn push_text(&mut self, range: Range<usize>, config: LineBreakConfig) {
        if config != LineBreakConfig::default() && !range.is_empty() {
            self.configs.push((range, config));
        }
    }

    /// Finds the characters of each of the `edges` of `text`, which are in text order.
    pub(crate) fn resolve(&mut self, text: &str, edges: &[Edge], bounds: &[(usize, usize)]) {
        if edges.is_empty() {
            return;
        }
        // The text without edges. They are all of the same length, so an offset only has to go
        // back by the edges before it.
        let mut plain = String::with_capacity(text.len() - edges.len() * EDGE_LEN);
        let mut end = 0;
        for &Edge { start, .. } in edges {
            plain.push_str(&text[end..start]);
            end = start + EDGE_LEN;
        }
        plain.push_str(&text[end..]);
        let plain_offset = |offset: usize| {
            let before = edges.partition_point(|edge| edge.start < offset);
            let inside = before.checked_sub(1).map_or(0, |last| {
                (edges[last].start + EDGE_LEN).saturating_sub(offset)
            });
            offset + inside - before * EDGE_LEN
        };
        for (range, _) in &mut self.configs {
            *range = plain_offset(range.start)..plain_offset(range.end);
        }
        let options = AnalysisOptions {
            line_break: &self.configs,
            base_direction: self.base_direction,
            ..AnalysisOptions::default()
        };
        let sources = AnalysisDataSources::default();
        self.analyzer
            .analyze(&plain, &options, &mut self.analysis, &sources);

        let mut chars = plain.char_indices().zip(self.analysis.char_info());
        let mut previous = None;
        let mut next = chars.next();
        // The edges with no text between them share one opportunity: before the first start edge,
        // or else after the last end edge.
        for (index, group) in groups(edges) {
            let offset = group[0].start - index * EDGE_LEN;
            while let Some(((_, c), _)) = next.filter(|((at, _), _)| *at < offset) {
                previous = Some(c);
                next = chars.next();
            }
            let is_forced = |c| matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}');
            let can_wrap = group.iter().all(|edge| edge.wraps)
                && match (previous, next) {
                    // Parley has an opportunity on both sides of each atomic inline
                    (Some(INLINE_BOX_CHAR), Some(((_, after), _))) => !is_forced(after),
                    (Some(before), Some(((_, INLINE_BOX_CHAR), _))) => !is_forced(before),
                    (Some(_), Some((_, info))) => info.is_soft_wrap_opportunity(),
                    _ => false,
                };
            let first_start = group.iter().position(|edge| !edge.is_end);
            self.markers
                .extend(group.iter().enumerate().map(|(i, edge)| {
                    let start = match first_start {
                        Some(start) if can_wrap && i == start => START_WRAP,
                        _ => START,
                    };
                    let end = match first_start {
                        None if can_wrap && i + 1 == group.len() => END_WRAP,
                        _ => END,
                    };
                    let mut chars = [start, FILL, FILL, end];
                    chars[edge_box_char(edge.is_end)] = INLINE_BOX_CHAR;
                    (edge.start, chars)
                }));
        }
        self.resolve_levels(text, &plain, edges, bounds, plain_offset);
    }

    /// Finds the side that each edge is on, and gives it a direction if that is what it takes to be
    /// beside the content of its span.
    fn resolve_levels(
        &mut self,
        text: &str,
        plain: &str,
        edges: &[Edge],
        bounds: &[(usize, usize)],
        plain_offset: impl Fn(usize) -> usize,
    ) {
        let is_left = |edge: &Edge, level: u8| edge.is_end == is_rtl(level);
        let base = self.analysis.paragraph_level().to_u8();
        let levels = levels_of(&self.analysis);
        if levels.is_empty() {
            self.left_edges
                .extend(edges.iter().map(|edge| is_left(edge, base)));
            return;
        }
        let offsets: Vec<usize> = plain.char_indices().map(|(at, _)| at).collect();
        let char_at = |offset: usize| {
            let offset = plain_offset(offset.min(text.len()));
            offsets.partition_point(|&at| at < offset)
        };
        let mut wanted = Vec::with_capacity(edges.len());
        for (index, group) in groups(edges) {
            let at = char_at(group[0].start);
            let first = wanted.len();
            let around = [
                at.checked_sub(1).map_or(base, |before| levels[before]),
                levels.get(at).copied().unwrap_or(base),
            ];
            let mut is_empty = Vec::with_capacity(group.len());
            for edge in group {
                let (start, end) = bounds[edge.bounds];
                let (start, end) = (char_at(start), char_at(end));
                is_empty.push(start >= end);
                wanted.push(edge_level(&levels, around, at, (start, end), edge.is_end));
            }
            // A span without content goes with the end of the one around it if that is here, and
            // else with the letter after it. Other characters could be changed by a direction there.
            let is_letter =
                (offsets.get(at)).is_some_and(|&at| plain[at..].starts_with(char::is_alphabetic));
            let wanted = &mut wanted[first..];
            for i in (0..group.len()).filter(|&i| is_empty[i]) {
                let end = (i + 1..group.len()).find(|&j| group[j].is_end && !is_empty[j]);
                let start = (0..i).rev().find(|&j| !group[j].is_end && !is_empty[j]);
                wanted[i] = match (end, start) {
                    (Some(end), _) => wanted[end],
                    _ if is_letter => around[1],
                    (_, Some(start)) => wanted[start],
                    _ => around[0].min(around[1]),
                };
            }
            debug_assert_eq!(first, index);
        }

        // An edge without a direction is neutral, which mostly gives it the level that it should
        // have and never changes that of other text. Only add a direction where it does not.
        let box_level = |levels: &[u8], index: usize, edge: &Edge| {
            let at = char_at(edge.start) + index * EDGE_CHARS + edge_box_char(edge.is_end);
            levels.get(at).copied().unwrap_or(base)
        };
        let options = AnalysisOptions {
            base_direction: self.base_direction,
            ..AnalysisOptions::default()
        };
        let sources = AnalysisDataSources::default();
        let mut analysis = Analysis::default();
        let mut text = text.to_owned();
        let mut marked_levels = Vec::new();
        // A direction can change the level of a neutral edge beside it
        for _ in 0..3 {
            write_markers(&self.markers, &mut text);
            self.analyzer
                .analyze(&text, &options, &mut analysis, &sources);
            marked_levels = levels_of(&analysis);
            let mut is_right = true;
            for (index, edge) in edges.iter().enumerate() {
                let wanted = wanted[index];
                let direction = &mut self.markers[index].1[3 - edge_box_char(edge.is_end)];
                // Only numbers on both sides have a higher level, and a direction would tear them apart
                if *direction == FILL
                    && wanted <= base + 1
                    && box_level(&marked_levels, index, edge) != wanted
                {
                    *direction = if is_rtl(wanted) {
                        RIGHT_TO_LEFT
                    } else {
                        LEFT_TO_RIGHT
                    };
                    is_right = false;
                }
            }
            if is_right {
                break;
            }
        }
        self.left_edges.extend(
            (edges.iter().enumerate())
                .map(|(index, edge)| is_left(edge, box_level(&marked_levels, index, edge))),
        );
    }

    pub(crate) fn mark(&self, text: &mut String) -> bool {
        write_markers(&self.markers, text);
        !self.markers.is_empty()
    }

    /// Only Parley needs the markers. The rest sees object replacement characters.
    pub(crate) fn unmark(&self, text: &mut String) {
        for &(start, _) in &self.markers {
            text.replace_range(start..start + EDGE_LEN, "\u{fffc}\u{fffc}\u{fffc}\u{fffc}");
        }
    }
}

fn write_markers(markers: &[(usize, [char; EDGE_CHARS])], text: &mut String) {
    for &(start, chars) in markers {
        let mut at = start;
        for char in chars {
            let end = at + char.len_utf8();
            text.replace_range(at..end, char.encode_utf8(&mut [0; 4]));
            at = end;
        }
    }
}

/// The level for an edge at `at` of a span with these bounds, between text with the levels `around`.
///
/// Anything between these two is beside the text there on one side. The lower it is, the further it
/// goes beyond the text on the side with the higher level, up to the end of all of its span if that is
/// one piece. But it must not go beyond other text.
fn edge_level(
    levels: &[u8],
    around: [u8; 2],
    at: usize,
    (start, end): (usize, usize),
    is_end: bool,
) -> u8 {
    let [outer, inner] = if is_end {
        [around[1], around[0]]
    } else {
        around
    };
    let stays_in_span = |lowest: u8| {
        let is_higher = |&level: &u8| level > lowest;
        if is_end {
            let count = (levels[..at].iter().rev()).take_while(|level| is_higher(level));
            count.take(at - start + 1).count() <= at - start
        } else {
            let count = levels[at..].iter().take_while(|level| is_higher(level));
            count.take(end - at + 1).count() <= end - at
        }
    };
    (outer..inner)
        .find(|&level| stays_in_span(level))
        .unwrap_or(inner)
}

fn levels_of(analysis: &Analysis) -> Vec<u8> {
    analysis.bidi_levels().iter().map(|it| it.to_u8()).collect()
}

fn is_rtl(level: u8) -> bool {
    level % 2 == 1
}

/// Splits `edges` where there is text between two of them, with the index of each first edge.
fn groups(edges: &[Edge]) -> impl Iterator<Item = (usize, &[Edge])> {
    let mut index = 0;
    edges
        .chunk_by(|a, b| a.start + EDGE_LEN == b.start)
        .map(move |group| {
            index += group.len();
            (index - group.len(), group)
        })
}
