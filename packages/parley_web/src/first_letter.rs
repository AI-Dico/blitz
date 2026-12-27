use icu_properties::CodePointMapData;
use icu_properties::props::{GeneralCategory as Category, GeneralCategoryGroup as Group};
use icu_segmenter::GraphemeClusterSegmenter;
use std::ops::Range;

/// What a text node holds for `::first-letter`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FirstLetter {
    /// Nothing but white space or punctuation: the letter can be in later text.
    NotYet,
    /// Content that is no letter comes first (e.g. a zero width space), so there is none.
    OtherContent,
    /// The source byte range of the unit.
    Unit(Range<usize>),
}

/// Finds the first typographic unit and its punctuation (CSS Pseudo 4 §2.2):
/// `(P (Zs|P)*)? (L|N|S) ((Zs|P)* P)?`, with the exclusions named below.
pub fn first_letter(text: &str) -> FirstLetter {
    // Only collapsible white space is skipped. Other spaces are content.
    let Some(start) = text.find(|c: char| !matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{c}')) else {
        return FirstLetter::NotYet;
    };
    let categories = CodePointMapData::<Category>::new();
    let mut end = start;
    let mut pos = start;
    let mut found = false;
    for boundary in GraphemeClusterSegmenter::new()
        .segment_str(&text[start..])
        .skip(1)
    {
        let Some(c) = text[pos..].chars().next() else {
            break;
        };
        pos = start + boundary;
        let category = categories.get(c);
        // A space belongs to the unit only after punctuation or the letter. An
        // ideographic space never does, and a word separator only before the letter.
        // A line break or tab before the letter collapses to a space.
        let space = (category == Category::SpaceSeparator
            && c != '\u{3000}'
            && !(found && matches!(c, ' ' | '\u{a0}')))
            || (!found && matches!(c, '\n' | '\r' | '\t'));
        if space && end > start {
            // Counts only when punctuation or the letter follows.
            continue;
        }
        if Group::Punctuation.contains(category) {
            if found
                && matches!(
                    category,
                    Category::OpenPunctuation | Category::DashPunctuation
                )
            {
                break;
            }
        } else if found {
            break;
        } else if Group::Letter.contains(category)
            || Group::Number.contains(category)
            || Group::Symbol.contains(category)
        {
            found = true;
        } else {
            return FirstLetter::OtherContent;
        }
        end = pos;
    }
    if found {
        FirstLetter::Unit(start..end)
    } else {
        FirstLetter::NotYet
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_letter_units() {
        for (text, expected) in [
            ("  Hello", "H"),
            ("“Quoted”", "“Q"),
            ("I. One", "I."),
            ("e\u{301}te", "e\u{301}"),
            ("7 days", "7"),
            ("A(B", "A"),
            ("A-B", "A"),
            ("[A!]B", "[A!]"),
            ("$A", "$"),
            ("+A", "+"),
            ("a\u{fe0f}\u{20dd}b", "a\u{fe0f}\u{20dd}"),
            ("👩‍🚀A", "👩‍🚀"),
            ("« B", "« B"),
            ("“  ‘A", "“  ‘A"),
            ("“\n\tA", "“\n\tA"),
            ("A\u{2009}!B", "A\u{2009}!"),
            ("A !B", "A"),
            ("A\u{a0}!B", "A"),
            ("A\u{2009}B", "A"),
        ] {
            let FirstLetter::Unit(range) = first_letter(text) else {
                panic!("no letter in {text:?}");
            };
            assert_eq!(&text[range], expected);
        }
        assert_eq!(first_letter("   "), FirstLetter::NotYet);
        assert_eq!(first_letter("\u{2014}"), FirstLetter::NotYet);
        for text in [
            "“\u{3000}A",
            "\u{200b}A",
            "“\u{200b}A",
            "\u{a0}A",
            " \u{2002}A",
            "\u{a0}",
        ] {
            assert_eq!(first_letter(text), FirstLetter::OtherContent);
        }
    }
}
