use icu_properties::CodePointMapData;
use icu_properties::props::{GeneralCategory as Category, GeneralCategoryGroup as Group};
use icu_segmenter::GraphemeClusterSegmenter;
use std::ops::Range;

/// Source byte range of the first typographic unit and its punctuation (CSS Pseudo 4 §2.2):
/// `(P (Zs|P)*)? (L|N|S) ((Zs|P)* P)?`, with the exclusions named below.
pub fn first_letter(text: &str) -> Option<Range<usize>> {
    let start = text.find(|c: char| !c.is_whitespace())?;
    let categories = CodePointMapData::<Category>::new();
    let mut end = start;
    let mut pos = start;
    let mut found = false;
    for boundary in GraphemeClusterSegmenter::new()
        .segment_str(&text[start..])
        .skip(1)
    {
        let c = text[pos..].chars().next()?;
        pos = start + boundary;
        let category = categories.get(c);
        // An ideographic space never belongs to the unit, and a word separator
        // only before the letter.
        let space = category == Category::SpaceSeparator
            && c != '\u{3000}'
            && !(found && matches!(c, ' ' | '\u{a0}'));
        if space {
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
            return None;
        }
        end = pos;
    }
    found.then_some(start..end)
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
            ("A\u{2009}!B", "A\u{2009}!"),
            ("A !B", "A"),
            ("A\u{a0}!B", "A"),
            ("A\u{2009}B", "A"),
        ] {
            assert_eq!(&text[first_letter(text).unwrap()], expected);
        }
        assert_eq!(first_letter("   "), None);
        assert_eq!(first_letter("\u{2014}"), None);
        assert_eq!(first_letter("“\u{3000}A"), None);
    }
}
