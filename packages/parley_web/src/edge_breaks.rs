//! What Parley has to know about the edges of spans.
//!
//! Parley only knows atomic inlines, which it lets lines wrap before and after, and which are neutral
//! in the bidirectional algorithm. The edges of a span (its margins, borders and padding) must leave
//! the opportunities to wrap as they are without them, and stay beside the content that they enclose.
//! So the text is analyzed without its edges, and what that finds at an edge is told to Parley by the
//! characters around that of the edge's box. All of them are default ignorable, so they have no width.

use std::ops::Range;

use parley::{BaseDirection, LineBreakContext, LineBreakOverrideFn, WhiteSpaceCollapse};
use parley_engine::{
    Analysis, AnalysisDataSources, AnalysisOptions, Analyzer, CharInfo, LineBreakConfig,
};

use crate::INLINE_BOX_CHAR;
use crate::collapse::{
    EDGE_BOX_CHAR, EDGE_CHARS, EDGE_LEN, Edge, EdgeContent, NO_CONTROL, WhiteSpace,
};
use crate::embedding::{
    embedding_levels, ends_paragraph, has_no_level, is_isolate_control, is_segment_separator,
};

// The first character of an edge tells whether a line can wrap before it, and the last one whether it
// can after it. Between them is that of the box, with a direction or `FILL` on both sides. An edge
// that is left out has `FILL` in place of its box too. The bidirectional algorithm then ignores all of
// it, so this never changes the order of the text. The controls of a `BidiEmbedding` are in the places
// of the box and the one before it.
const START: char = '\u{206a}';
const START_WRAP: char = '\u{206b}';
const FILL: char = NO_CONTROL;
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
        // Beside the box
        (context
            .before_before
            .is_some_and(|c| is_start(c) || c == FILL))
        .then_some(false)
    }
}

/// Finds the opportunities and the levels at the edges of one inline formatting context.
#[derive(Default)]
pub(crate) struct EdgeBreaks {
    /// The line breaking rules of the text, where they are not the default.
    configs: Vec<(Range<usize>, LineBreakConfig)>,
    /// The text that lines do not wrap in
    unwrapped: Vec<Range<usize>>,
    /// The text that lines can wrap in after each space
    break_spaces: Vec<Range<usize>>,
    /// Where the text in one piece with each edge starts, if it is one that yields.
    unit_starts: Vec<usize>,
    /// The characters of each edge and where they go.
    markers: Vec<(usize, [char; EDGE_CHARS])>,
    /// Whether each edge is on the left, or `None` if it is left out.
    left_edges: Vec<Option<bool>>,
    /// Whether each of them is not an edge, but the controls of an embedding.
    are_controls: Vec<bool>,
    pub(crate) base_direction: BaseDirection,
    /// The direction that the text without edges has, if it is bidirectional.
    direction: Option<BaseDirection>,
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
        self.unwrapped.clear();
        self.break_spaces.clear();
        self.unit_starts.clear();
        self.markers.clear();
        self.left_edges.clear();
        self.are_controls.clear();
        self.direction = None;
        self.base_direction = AnalysisOptions::default().base_direction;
    }

    pub(crate) fn direction(&self) -> Option<BaseDirection> {
        self.direction
    }

    pub(crate) fn edges(&self) -> impl Iterator<Item = (usize, Option<bool>)> {
        let sides = self.starts(false).zip(&self.left_edges);
        sides.filter_map(|(start, side)| Some((start?, *side)))
    }

    pub(crate) fn bidi_controls(&self) -> impl Iterator<Item = usize> {
        self.starts(true).flatten()
    }

    /// Where each of the edges or the controls starts, and `None` for the others
    fn starts(&self, controls: bool) -> impl Iterator<Item = Option<usize>> {
        let kinds = self.markers.iter().zip(&self.are_controls);
        kinds.map(move |(&(start, _), &kind)| (kind == controls).then_some(start))
    }

    pub(crate) fn is_left_out(&self, index: usize) -> bool {
        self.left_edges[index].is_none()
    }

    pub(crate) fn unit_starts(&self) -> &[usize] {
        &self.unit_starts
    }

    pub(crate) fn push_text(
        &mut self,
        range: Range<usize>,
        config: LineBreakConfig,
        white_space: WhiteSpace,
    ) {
        if range.is_empty() {
            return;
        }
        if !white_space.wrap {
            self.unwrapped.push(range.clone());
        }
        if white_space.collapse == WhiteSpaceCollapse::BreakSpaces {
            self.break_spaces.push(range.clone());
        }
        if config != LineBreakConfig::default() {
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
        let plain_offset = |offset| plain_offset(edges, |edge| edge.start, offset);
        let configs = self.configs.iter_mut().map(|(range, _)| range);
        let others = self.unwrapped.iter_mut().chain(&mut self.break_spaces);
        for range in configs.chain(others) {
            *range = plain_offset(range.start)..plain_offset(range.end);
        }
        let options = AnalysisOptions {
            line_break: &self.configs,
            break_spaces: &self.break_spaces,
            base_direction: self.base_direction,
            ..AnalysisOptions::default()
        };
        let sources = AnalysisDataSources::default();
        self.analyzer
            .analyze(&plain, &options, &mut self.analysis, &sources);

        let unwrapped = &self.unwrapped;
        let is_wrapped = |at: usize| {
            let after = unwrapped.partition_point(|range| range.end <= at);
            unwrapped.get(after).is_none_or(|range| at < range.start)
        };
        let is_forced = |c| matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}');
        // Whether a line can wrap between two characters
        let is_opportunity =
            |before: Option<(usize, char)>, after: Option<((usize, char), CharInfo)>| {
                match (before, after) {
                    // Parley has an opportunity on both sides of each atomic inline
                    (Some((_, INLINE_BOX_CHAR)), Some(((_, after), _))) => !is_forced(after),
                    (Some((_, before)), Some(((_, INLINE_BOX_CHAR), _))) => !is_forced(before),
                    (Some(_), Some((_, info))) => info.is_soft_wrap_opportunity(),
                    _ => false,
                }
            };
        let has_units = (edges.iter())
            .any(|edge| matches!(edge.content, EdgeContent::Box { yields: true, .. }));
        let mut unit_start = 0;
        let mut last_place = None;
        let infos = self.analysis.char_info().iter().copied();
        let mut chars = plain.char_indices().zip(infos);
        let mut previous = None;
        let mut next = chars.next();
        // The edges with no text between them share one opportunity: before the first start edge,
        // or else after the last end edge. Controls do not matter, but white space before them only hangs
        // at the end of a line if they are on the next one.
        for (index, group) in groups(edges, |edge| edge.start) {
            let offset = group[0].start - index * EDGE_LEN;
            // Whether a new unit starts between the previous character and the next one
            let starts_unit =
                |previous: Option<(usize, char)>, next: Option<((usize, char), CharInfo)>| {
                    previous.is_some_and(|(at, c)| {
                        let wraps =
                            || is_wrapped(at) && next.is_some_and(|((at, _), _)| is_wrapped(at));
                        is_forced(c) || (is_opportunity(previous, next) && wraps())
                    })
                };
            while let Some((character, _)) = next.filter(|((at, _), _)| *at < offset) {
                let at = character.0;
                if has_units && last_place != Some(at) && starts_unit(previous, next) {
                    unit_start = at + index * EDGE_LEN;
                }
                previous = Some(character);
                next = chars.next();
            }
            let can_wrap = group.iter().all(|edge| edge.wraps) && is_opportunity(previous, next);
            let side = |edge: &Edge| match edge.content {
                EdgeContent::Box { is_end, .. } => Some(is_end),
                EdgeContent::Controls(_) => None,
            };
            let first_start = group.iter().position(|edge| side(edge) == Some(false));
            let ends = &group[..first_start.unwrap_or(group.len())];
            let last_end = ends.iter().rposition(|edge| side(edge).is_some());
            let before = last_end.map_or(0, |last| last + 1);
            if has_units {
                last_place = Some(offset);
                if previous.is_some_and(|(_, c)| is_forced(c)) {
                    unit_start = group[0].start;
                }
                self.unit_starts
                    .extend(std::iter::repeat_n(unit_start, before));
                if can_wrap && starts_unit(previous, next) {
                    unit_start = group[0].start + before * EDGE_LEN;
                }
                let after = group.len() - before;
                self.unit_starts
                    .extend(std::iter::repeat_n(unit_start, after));
            }
            self.markers
                .extend(group.iter().enumerate().map(|(i, edge)| {
                    let start = if can_wrap && i == before {
                        START_WRAP
                    } else {
                        START
                    };
                    let end = if can_wrap && before == group.len() && i + 1 == before {
                        END_WRAP
                    } else {
                        END
                    };
                    let [first, second] = match edge.content {
                        EdgeContent::Box { .. } => [FILL, INLINE_BOX_CHAR],
                        EdgeContent::Controls(controls) => controls,
                    };
                    (edge.start, [start, first, second, FILL, end])
                }));
        }
        let is_controls = |edge: &Edge| matches!(edge.content, EdgeContent::Controls(_));
        self.are_controls.extend(edges.iter().map(is_controls));
        self.left_edges.resize(edges.len(), None);
        if !self.are_controls.contains(&true) {
            let edges = (edges.iter().enumerate())
                .filter_map(|(index, edge)| BoxEdge::new(index, edge, bounds, |offset| offset));
            self.resolve_levels(text, &plain, &edges.collect::<Vec<_>>());
            return;
        }

        // The levels are those with the controls, but without the characters around them, which the
        // bidirectional algorithm ignores.
        let mut embedded = String::with_capacity(text.len());
        let mut end = 0;
        // Where the text after each of the controls starts, and where that was
        let mut moved = vec![(0, 0)];
        for Edge { start, content, .. } in edges {
            if let EdgeContent::Controls(controls) = content {
                embedded.push_str(&text[end..*start]);
                embedded.extend(controls.iter().filter(|c| **c != NO_CONTROL));
                end = start + EDGE_LEN;
                moved.push((end, embedded.len()));
            }
        }
        embedded.push_str(&text[end..]);
        let new_offset = |offset: usize| {
            let offset = offset.min(text.len());
            let (from, to) = moved[moved.partition_point(|&(from, _)| from <= offset) - 1];
            to + offset - from
        };
        let boxes = (edges.iter().enumerate())
            .filter_map(|(index, edge)| BoxEdge::new(index, edge, bounds, new_offset));
        let mut boxes: Vec<BoxEdge> = boxes.collect();
        plain.clear();
        let mut end = 0;
        for &BoxEdge { start, .. } in &boxes {
            plain.push_str(&embedded[end..start]);
            end = start + EDGE_LEN;
        }
        plain.push_str(&embedded[end..]);
        let options = AnalysisOptions {
            base_direction: self.base_direction,
            ..AnalysisOptions::default()
        };
        self.analyzer
            .analyze(&plain, &options, &mut self.analysis, &sources);
        let base = self.analysis.paragraph_level().to_u8();
        let starts = boxes.iter().map(|edge| edge.start);
        let lowest = embedding_levels(&embedded, base, starts);
        for (edge, lowest) in boxes.iter_mut().zip(lowest) {
            edge.lowest = lowest;
        }
        self.resolve_levels(&embedded, &plain, &boxes);
    }

    /// Finds the side that each edge is on, and gives it a direction if that is what it takes to be
    /// beside the content of its span.
    fn resolve_levels(&mut self, text: &str, plain: &str, edges: &[BoxEdge]) {
        let is_left = |edge: &BoxEdge, level: u8| edge.is_end == is_rtl(level);
        let base = self.analysis.paragraph_level().to_u8();
        let levels = levels_of(&self.analysis, plain);
        if levels.is_empty() {
            for edge in edges {
                self.left_edges[edge.index] = Some(is_left(edge, base));
            }
            return;
        }
        let direction = if is_rtl(base) {
            BaseDirection::Rtl
        } else {
            BaseDirection::Ltr
        };
        self.direction = Some(direction);
        let with_level = plain.char_indices().filter(|&(_, c)| !has_no_level(c));
        let offsets: Vec<usize> = with_level.map(|(at, _)| at).collect();
        let char_at = |offset: usize| {
            let offset = plain_offset(edges, |edge| edge.start, offset.min(text.len()));
            offsets.partition_point(|&at| at < offset)
        };
        let mut wanted = Vec::with_capacity(edges.len());
        let mut places = Vec::new();
        let mut is_hollow = Vec::with_capacity(edges.len());
        for (index, group) in groups(edges, |edge| edge.start) {
            let at = char_at(group[0].start);
            let first = wanted.len();
            let around = [
                at.checked_sub(1).map_or(base, |before| levels[before]),
                levels.get(at).copied().unwrap_or(base),
            ];
            let mut is_empty = Vec::with_capacity(group.len());
            for edge in group {
                let span = (char_at(edge.bounds.0), char_at(edge.bounds.1));
                is_empty.push(span.0 >= span.1);
                wanted.push(edge_level(&levels, around, at, span, edge));
            }
            // A span without content goes with the end of the one around it if that is here, and
            // else with the letter after it. Other characters could be changed by a direction there.
            let is_letter =
                (offsets.get(at)).is_some_and(|&at| plain[at..].starts_with(char::is_alphabetic));
            let wanted = &mut wanted[first..];
            let mut level = around[0].min(around[1]);
            for i in 0..group.len() {
                if is_empty[i] {
                    wanted[i] = if is_letter { around[1] } else { level };
                } else if !group[i].is_end {
                    level = wanted[i];
                }
            }
            let mut end = None;
            for i in (0..group.len()).rev() {
                if !is_empty[i] && group[i].is_end {
                    end = Some(wanted[i]);
                } else if is_empty[i] {
                    wanted[i] = end.unwrap_or(wanted[i]).max(group[i].lowest);
                }
            }
            places.push(Place {
                at,
                edges: index..index + group.len(),
                around,
            });
            is_hollow.extend(is_empty);
        }

        // White space at the end of a paragraph or before a tab has the level of the paragraph, but not
        // with an edge after it (UAX #9 L1). That is no change of the order.
        let char_of = |index: usize| plain[*offsets.get(index)?..].chars().next();
        let mut is_reset = vec![false; levels.len()];
        for place in &places {
            if char_of(place.at).is_some_and(|c| ends_paragraph(c) || is_segment_separator(c)) {
                for at in (0..place.at).rev() {
                    let is_space = |c: char| c.is_whitespace() && !ends_paragraph(c);
                    // What is before one that has been here is done already
                    if is_reset[at]
                        || !char_of(at).is_some_and(|c| is_space(c) || is_isolate_control(c))
                    {
                        break;
                    }
                    is_reset[at] = true;
                }
            }
        }

        // An edge without a direction is neutral, which mostly gives it the level that it should
        // have. If not, it gets a direction. If that does not help either, or if it changes the
        // level of any other text, it is left out. All of them take part in each analysis, and an
        // edge never goes back, so this takes a few of them however many edges there are.
        let options = AnalysisOptions {
            base_direction: direction,
            ..AnalysisOptions::default()
        };
        let sources = AnalysisDataSources::default();
        let mut analysis = Analysis::default();
        let mut marked = String::with_capacity(text.len());
        let mut states = vec![State::Neutral; edges.len()];
        let mut markers: Vec<_> = (edges.iter())
            .map(|edge| (edge.start, self.markers[edge.index].1))
            .collect();
        for round in 0.. {
            marked.clear();
            push_marked(&markers, text, &mut marked);
            self.analyzer
                .analyze(&marked, &options, &mut analysis, &sources);
            let marked_levels = levels_of(&analysis, &marked);
            let level_of = |index: usize, place: &Place| {
                marked_levels[place.at + index * EDGE_CHARS + EDGE_BOX_CHAR]
            };
            let changed = changed_text(&levels, &marked_levels, &places, &is_reset);
            let next_state = |index: usize, place: &Place, state: State| {
                let level = level_of(index, place);
                let [before, after] = place.around;
                let is_beside_text = level >= before.min(after)
                    && level <= before.max(after).max(edges[index].lowest);
                match state {
                    _ if level == wanted[index] => state,
                    State::Neutral => State::Direction,
                    State::Direction if is_hollow[index] && is_beside_text => state,
                    State::Direction | State::LeftOut => State::LeftOut,
                }
            };
            let mut is_done = changed.is_empty();
            if round < MAX_ROUNDS {
                for number in culprits(plain, &offsets, &places, &states, &changed) {
                    states[places[number].edges.clone()].fill(State::LeftOut);
                }
                for place in &places {
                    for index in place.edges.clone() {
                        let next = next_state(index, place, states[index]);
                        is_done &= next == states[index];
                        states[index] = next;
                    }
                }
            } else {
                // Without any edges, a paragraph is as it was
                let is_wrong = |place: &&Place| {
                    let mut edges = place.edges.clone();
                    edges.any(|index| next_state(index, place, states[index]) != states[index])
                };
                let mut wrong: Vec<usize> = (places.iter().filter(is_wrong))
                    .map(|place| place.at)
                    .chain(changed.iter().map(|(_, range)| range.start))
                    .collect();
                wrong.sort_unstable();
                is_done = wrong.is_empty();
                let is_separator = |at: &usize| {
                    let next = offsets.get(*at).and_then(|&at| plain[at..].chars().next());
                    next.is_some_and(ends_paragraph)
                };
                let mut end = 0;
                for at in wrong {
                    if at < end {
                        continue;
                    }
                    let start = (end..at).rev().find(is_separator).map_or(end, |at| at + 1);
                    end = (at..offsets.len())
                        .find(is_separator)
                        .unwrap_or(offsets.len())
                        + 1;
                    let first = places.partition_point(|place| place.at < start);
                    for place in places[first..].iter().take_while(|place| place.at < end) {
                        states[place.edges.clone()].fill(State::LeftOut);
                    }
                }
            }
            if is_done {
                for place in &places {
                    for index in place.edges.clone() {
                        if states[index] != State::LeftOut {
                            let level = level_of(index, place);
                            let edge = &edges[index];
                            self.left_edges[edge.index] = Some(is_left(edge, level));
                        }
                    }
                }
                for (edge, (_, chars)) in edges.iter().zip(markers) {
                    self.markers[edge.index].1 = chars;
                }
                return;
            }
            for (index, (_, chars)) in markers.iter_mut().enumerate() {
                chars[1..4].copy_from_slice(&states[index].chars(wanted[index]));
            }
        }
    }

    pub(crate) fn mark(&self, text: &mut String) -> bool {
        if self.markers.is_empty() {
            return false;
        }
        let mut marked = String::with_capacity(text.len());
        push_marked(&self.markers, text, &mut marked);
        *text = marked;
        true
    }

    /// Only Parley needs the markers. The rest sees object replacement characters.
    pub(crate) fn unmark(&self, text: &mut String) {
        for &(start, _) in &self.markers {
            text.replace_range(start..start + EDGE_LEN, OBJECTS);
        }
    }
}

const OBJECTS: &str = "\u{fffc}\u{fffc}\u{fffc}\u{fffc}\u{fffc}";

/// How often the edges are changed before those in paragraphs that are still wrong are left out
const MAX_ROUNDS: usize = 8;

/// What is done to have an edge at its level, in the order of trying
#[derive(Clone, Copy, PartialEq)]
enum State {
    Neutral,
    /// It has a direction on both sides of its box.
    Direction,
    LeftOut,
}

impl State {
    /// The characters between the first and the last one of the edge.
    fn chars(self, level: u8) -> [char; 3] {
        let direction = if is_rtl(level) {
            RIGHT_TO_LEFT
        } else {
            LEFT_TO_RIGHT
        };
        match self {
            Self::Neutral => [FILL, INLINE_BOX_CHAR, FILL],
            Self::Direction => [direction, INLINE_BOX_CHAR, direction],
            Self::LeftOut => [FILL; 3],
        }
    }
}

/// The edge of a box, in text where controls can have another length.
struct BoxEdge {
    /// Its index with the controls.
    index: usize,
    start: usize,
    is_end: bool,
    /// Where its span starts and ends.
    bounds: (usize, usize),
    /// The level of the embedding that it is in. It cannot have a lower one.
    lowest: u8,
}

impl BoxEdge {
    fn new(
        index: usize,
        edge: &Edge,
        all_bounds: &[(usize, usize)],
        new_offset: impl Fn(usize) -> usize,
    ) -> Option<Self> {
        let EdgeContent::Box { is_end, bounds, .. } = edge.content else {
            return None;
        };
        let (start, end) = all_bounds[bounds];
        Some(Self {
            index,
            start: new_offset(edge.start),
            is_end,
            bounds: (new_offset(start), new_offset(end)),
            lowest: 0,
        })
    }
}

/// Edges without text between them.
struct Place {
    /// The index of the character of the text without edges that they are before.
    at: usize,
    edges: Range<usize>,
    /// The levels of the text before and after them.
    around: [u8; 2],
}

/// Appends `text` with the characters of its edges.
fn push_marked(markers: &[(usize, [char; EDGE_CHARS])], text: &str, marked: &mut String) {
    let mut end = 0;
    for &(start, chars) in markers {
        marked.push_str(&text[end..start]);
        marked.extend(chars);
        end = start + EDGE_LEN;
    }
    marked.push_str(&text[end..]);
}

/// The parts of the text that have other levels with the edges, except for what is `ignored`: the number
/// of places before each, and the characters from the first to the last one that differs.
fn changed_text(
    levels: &[u8],
    marked: &[u8],
    places: &[Place],
    ignored: &[bool],
) -> Vec<(usize, Range<usize>)> {
    let mut changed = Vec::new();
    for number in 0..=places.len() {
        let before = number.checked_sub(1).map(|before| &places[before]);
        let (start, edges) = before.map_or((0, 0), |place| (place.at, place.edges.end));
        let end = places.get(number).map_or(levels.len(), |place| place.at);
        let differs = |&at: &usize| !ignored[at] && levels[at] != marked[at + edges * EDGE_CHARS];
        if let Some(first) = (start..end).find(differs) {
            let last = (first..end).rev().find(differs).unwrap_or(first);
            changed.push((number, first..last + 1));
        }
    }
    changed
}

/// The places whose edges change text, in order. This can be only that before or after it.
fn culprits(
    plain: &str,
    offsets: &[usize],
    places: &[Place],
    states: &[State],
    changed: &[(usize, Range<usize>)],
) -> Vec<usize> {
    let is_active = |place: &Place| {
        let states = &states[place.edges.clone()];
        states.iter().any(|&state| state != State::LeftOut)
    };
    // A place inside a number, or at the end of one, is more likely to be the reason
    let score = |place: &Place| {
        let char_at = |at: usize| plain[*offsets.get(at)?..].chars().next();
        let around = [place.at.checked_sub(1).and_then(char_at), char_at(place.at)];
        let has_number = around.into_iter().flatten().any(char::is_numeric);
        let has_space = around
            .into_iter()
            .any(|c| c.is_none_or(char::is_whitespace));
        let has_direction = states[place.edges.clone()].contains(&State::Direction);
        [
            !has_space && has_number,
            !has_space,
            has_number,
            has_direction,
        ]
    };
    let mut active_before = Vec::with_capacity(places.len() + 1);
    active_before.push(None);
    for (number, place) in places.iter().enumerate() {
        let last = active_before[number];
        active_before.push(if is_active(place) { Some(number) } else { last });
    }
    let mut active_after = vec![None; places.len() + 1];
    for (number, place) in places.iter().enumerate().rev() {
        active_after[number] = if is_active(place) {
            Some(number)
        } else {
            active_after[number + 1]
        };
    }
    let mut culprits = Vec::new();
    for (segment, _) in changed {
        match (active_before[*segment], active_after[*segment]) {
            (Some(before), Some(after)) => {
                let scores = [score(&places[before]), score(&places[after])];
                if scores[0] >= scores[1] {
                    culprits.push(before);
                }
                if scores[1] >= scores[0] {
                    culprits.push(after);
                }
            }
            (before, after) => culprits.extend(before.or(after)),
        }
    }
    culprits.sort_unstable();
    culprits.dedup();
    culprits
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
    edge: &BoxEdge,
) -> u8 {
    let is_end = edge.is_end;
    let [outer, inner] = if is_end {
        [around[1], around[0]]
    } else {
        around
    }
    .map(|level| level.max(edge.lowest));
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

/// The levels of the characters of `text` that have one, or none if all of it is left-to-right.
fn levels_of(analysis: &Analysis, text: &str) -> Vec<u8> {
    let levels = analysis.bidi_levels().iter().zip(text.chars());
    (levels.filter(|&(_, c)| !has_no_level(c)))
        .map(|(level, _)| level.to_u8())
        .collect()
}

fn is_rtl(level: u8) -> bool {
    level % 2 == 1
}

/// Where `offset` is without the `edges` of the text.
fn plain_offset<E>(edges: &[E], start: impl Fn(&E) -> usize, offset: usize) -> usize {
    let before = edges.partition_point(|edge| start(edge) < offset);
    let inside = before.checked_sub(1).map_or(0, |last| {
        (start(&edges[last]) + EDGE_LEN).saturating_sub(offset)
    });
    offset + inside - before * EDGE_LEN
}

/// Splits `edges` where there is text between two of them, with the index of each first edge.
fn groups<E>(edges: &[E], start: impl Fn(&E) -> usize) -> impl Iterator<Item = (usize, &[E])> {
    let mut index = 0;
    edges
        .chunk_by(move |a, b| start(a) + EDGE_LEN == start(b))
        .map(move |group| {
            index += group.len();
            (index - group.len(), group)
        })
}
