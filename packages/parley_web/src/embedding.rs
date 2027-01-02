//! `unicode-bidi`: the explicit formatting characters that stand for the direction of a span in the
//! bidirectional algorithm.

use icu_properties::CodePointMapData;
use icu_properties::props::BidiClass;
use parley::BaseDirection;

use crate::collapse::NO_CONTROL;

const LRE: char = '\u{202a}';
const RLE: char = '\u{202b}';
const PDF: char = '\u{202c}';
const LRO: char = '\u{202d}';
const RLO: char = '\u{202e}';
const LRI: char = '\u{2066}';
const RLI: char = '\u{2067}';
const FSI: char = '\u{2068}';
const PDI: char = '\u{2069}';

/// What `unicode-bidi` and `direction` do to the content of a span, for
/// [`InlineBuilder::embed_span`](crate::InlineBuilder::embed_span).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BidiEmbedding {
    /// `direction`. It is automatic for `plaintext`, which has to be an isolate.
    pub direction: BaseDirection,
    /// Whether the span is like one neutral character for the text around it: `isolate`,
    /// `isolate-override` and `plaintext`.
    pub is_isolate: bool,
    /// Whether all characters have the direction: `bidi-override` and `isolate-override`.
    pub is_override: bool,
}

impl BidiEmbedding {
    /// `unicode-bidi: plaintext`
    pub const PLAINTEXT: Self = Self {
        direction: BaseDirection::Auto,
        is_isolate: true,
        is_override: false,
    };

    /// The characters before the content.
    /// <https://drafts.csswg.org/css-writing-modes-4/#unicode-bidi>
    pub(crate) fn start(self) -> [char; 2] {
        let Self {
            is_isolate,
            is_override,
            ..
        } = self;
        let [isolate, embed, override_] = match self.direction {
            BaseDirection::Auto => return [FSI, NO_CONTROL],
            BaseDirection::Ltr => [LRI, LRE, LRO],
            BaseDirection::Rtl => [RLI, RLE, RLO],
        };
        match (is_isolate, is_override) {
            (true, true) => [isolate, override_],
            (true, false) => [isolate, NO_CONTROL],
            (false, true) => [override_, NO_CONTROL],
            (false, false) => [embed, NO_CONTROL],
        }
    }

    /// The characters after the content.
    pub(crate) fn end(self) -> [char; 2] {
        match (self.is_isolate, self.is_override) {
            (true, true) => [PDF, PDI],
            (true, false) => [PDI, NO_CONTROL],
            (false, _) => [PDF, NO_CONTROL],
        }
    }
}

/// Whether the bidirectional algorithm starts again after `c` (UAX #9 P1).
pub(crate) fn ends_paragraph(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{1c}'..='\u{1e}' | '\u{85}' | '\u{2029}')
}

/// A tab, or another character of the class S.
pub(crate) fn is_segment_separator(c: char) -> bool {
    matches!(c, '\t' | '\u{b}' | '\u{1f}')
}

/// Whether `c` starts or ends an isolate.
pub(crate) fn is_isolate_control(c: char) -> bool {
    matches!(c, LRI..=PDI)
}

/// Whether a forced line break at `c` ends the paragraph, after which the open embeddings start again.
/// The other characters that [end one](ends_paragraph) have the algorithm end them for good.
pub(crate) fn is_paragraph_break(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2029}')
}

/// The length of `text` up to its first paragraph break, and with that.
pub(crate) fn paragraph_len(text: &str) -> usize {
    let Some(end) = text.find(is_paragraph_break) else {
        return text.len();
    };
    let rest = &text[end..];
    if rest.starts_with("\r\n") {
        end + 2
    } else {
        end + rest.chars().next().map_or(0, char::len_utf8)
    }
}

/// Whether the bidirectional algorithm has no level of its own for `c`, an explicit formatting character
/// that is not at the end of an isolate (UAX #9 X9).
pub(crate) fn has_no_level(c: char) -> bool {
    matches!(c, LRE..=RLO)
}

/// The level of the innermost embedding at each of the offsets `at` of `text`, which are in order.
pub(crate) fn embedding_levels(text: &str, base: u8, at: impl Iterator<Item = usize>) -> Vec<u8> {
    // The level of each open embedding, and whether it is an isolate
    let mut open: Vec<(u8, bool)> = Vec::new();
    let level_of = |open: &[(u8, bool)]| open.last().map_or(base, |&(level, _)| level);
    let mut chars = text.char_indices().peekable();
    at.map(|at| {
        while let Some((index, c)) = chars.next_if(|&(index, _)| index < at) {
            let is_rtl = match c {
                LRE | LRO | LRI => false,
                RLE | RLO | RLI => true,
                FSI => starts_rtl(&text[index + c.len_utf8()..]),
                _ => {
                    if ends_paragraph(c) {
                        open.clear();
                    } else if c == PDF {
                        open.pop_if(|(_, is_isolate)| !*is_isolate);
                    } else if c == PDI
                        && let Some(isolate) = open.iter().rposition(|&(_, is_isolate)| is_isolate)
                    {
                        open.truncate(isolate);
                    }
                    continue;
                }
            };
            let level = level_of(&open);
            let next = level + 1 + u8::from((level + 1) % 2 != u8::from(is_rtl));
            // Embeddings that are too deep have no effect (UAX #9 BD2)
            let next = if next <= 125 { next } else { level };
            open.push((next, matches!(c, LRI | RLI | FSI)));
        }
        level_of(&open)
    })
    .collect()
}

/// The direction of an isolate with `content` and what is after it (UAX #9 P2 and P3).
fn starts_rtl(content: &str) -> bool {
    let classes = CodePointMapData::<BidiClass>::new();
    let mut isolates = 0;
    for c in content.chars() {
        match classes.get(c) {
            BidiClass::LeftToRightIsolate
            | BidiClass::RightToLeftIsolate
            | BidiClass::FirstStrongIsolate => isolates += 1,
            BidiClass::PopDirectionalIsolate if isolates == 0 => return false,
            BidiClass::PopDirectionalIsolate => isolates -= 1,
            BidiClass::ParagraphSeparator => return false,
            BidiClass::LeftToRight if isolates == 0 => return false,
            BidiClass::RightToLeft | BidiClass::ArabicLetter if isolates == 0 => return true,
            _ => {}
        }
    }
    false
}

/// The first strongly directional character of `text`: whether it is right-to-left, or `None` if
/// there is none. Unlike in UAX #9 P2, those in isolates and after a paragraph's end count, as HTML
/// wants for `dir=auto`.
/// <https://html.spec.whatwg.org/multipage/dom.html#text-node-directionality>
pub fn first_strong_is_rtl(text: &str) -> Option<bool> {
    let classes = CodePointMapData::<BidiClass>::new();
    text.chars().find_map(|c| {
        if c.is_ascii() {
            return c.is_ascii_alphabetic().then_some(false);
        }
        match classes.get(c) {
            BidiClass::LeftToRight => Some(false),
            BidiClass::RightToLeft | BidiClass::ArabicLetter => Some(true),
            _ => None,
        }
    })
}
