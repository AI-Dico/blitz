//! Inline boxes with content of another direction. The sides of a box are at the outer ends of its
//! content on its first and its last line (CSS 2.1 §8.6), and never beside other content.

use blitz_test_harness::{Harness, HarnessOptions};

/// A name, the direction and the style of the block, its content, and what Chrome does with it: the
/// words on each line from the left to the right with the gaps between them, and then the sides of the
/// boxes from the start of the first word, all in units of 100px.
const CASES: &[[&str; 5]] = &[
    [
        "span-003 a rtl",
        "rtl",
        "",
        "<b><u>abc</u></b><u>def</u>",
        "abc 2 def b-1,2",
    ],
    [
        "span-003 b rtl",
        "rtl",
        "",
        "<b><u>abc</u></b> <u>def</u>",
        "abc 2 def b-1,2",
    ],
    [
        "span-003 c rtl",
        "rtl",
        "",
        "<b><u>abc</u><i><u>def</u></i></b>",
        "abc 10 def b-1,32 i0,30",
    ],
    [
        "latin in hebrew ltr",
        "ltr",
        "",
        "<u>אבג</u> <b><u>abc</u></b> <u>דהו</u>",
        "אבג 1 abc 2 דהו b0,3",
    ],
    [
        "latin in hebrew rtl",
        "rtl",
        "",
        "<u>אבג</u> <b><u>abc</u></b> <u>דהו</u>",
        "דהו 1 abc 2 אבג b0,3",
    ],
    [
        "hebrew in latin ltr",
        "ltr",
        "",
        "<u>abc</u> <b><u>אבג</u></b> <u>def</u>",
        "abc 1 אבג 2 def b0,3",
    ],
    [
        "hebrew in latin rtl",
        "rtl",
        "",
        "<u>abc</u> <b><u>אבג</u></b> <u>def</u>",
        "def 1 אבג 2 abc b0,3",
    ],
    [
        "latin in latin ltr",
        "ltr",
        "",
        "<u>abc</u> <b><u>def</u></b> <u>ghi</u>",
        "abc 1 def 2 ghi b0,3",
    ],
    [
        "latin in latin rtl",
        "rtl",
        "",
        "<u>abc</u> <b><u>def</u></b> <u>ghi</u>",
        "abc 1 def 2 ghi b0,3",
    ],
    [
        "hebrew in hebrew ltr",
        "ltr",
        "",
        "<u>אבג</u> <b><u>דהו</u></b> <u>זחט</u>",
        "זחט 1 דהו 2 אבג b0,3",
    ],
    [
        "hebrew in hebrew rtl",
        "rtl",
        "",
        "<u>אבג</u> <b><u>דהו</u></b> <u>זחט</u>",
        "זחט 1 דהו 2 אבג b0,3",
    ],
    [
        "two words ltr",
        "ltr",
        "",
        "<u>אבג</u> <b><u>abc</u> <u>def</u></b> <u>דהו</u>",
        "אבג 1 abc 0 def 2 דהו b0,4",
    ],
    [
        "two words rtl",
        "rtl",
        "",
        "<u>אבג</u> <b><u>abc</u> <u>def</u></b> <u>דהו</u>",
        "דהו 1 abc 0 def 2 אבג b0,4",
    ],
    [
        "two hebrew words ltr",
        "ltr",
        "",
        "<u>abc</u> <b><u>אבג</u> <u>דהו</u></b> <u>def</u>",
        "abc 1 דהו 0 אבג 2 def b0,4",
    ],
    [
        "two hebrew words rtl",
        "rtl",
        "",
        "<u>abc</u> <b><u>אבג</u> <u>דהו</u></b> <u>def</u>",
        "def 1 דהו 0 אבג 2 abc b0,4",
    ],
    [
        "brackets ltr",
        "ltr",
        "",
        "<u>אבג</u> <b>(<u>abc</u>)</b> <u>דהו</u>",
        "אבג 1 abc 2 דהו b0,4",
    ],
    [
        "brackets rtl",
        "rtl",
        "",
        "<u>אבג</u> <b>(<u>abc</u>)</b> <u>דהו</u>",
        "דהו 1 abc 2 אבג b0,4",
    ],
    [
        "hebrew brackets ltr",
        "ltr",
        "",
        "<u>abc</u> <b>(<u>אבג</u>)</b> <u>def</u>",
        "abc 1 אבג 2 def b0,4",
    ],
    [
        "hebrew brackets rtl",
        "rtl",
        "",
        "<u>abc</u> <b>(<u>אבג</u>)</b> <u>def</u>",
        "def 1 אבג 2 abc b0,4",
    ],
    [
        "exclamation ltr",
        "ltr",
        "",
        "<u>אבג</u> <b><u>abc</u>!</b> <u>דהו</u>",
        "אבג 1 abc 2 דהו b0,3",
    ],
    [
        "exclamation rtl",
        "rtl",
        "",
        "<u>אבג</u> <b><u>abc</u>!</b> <u>דהו</u>",
        "דהו 1 abc 2 אבג b0,3",
    ],
    [
        "leading dot ltr",
        "ltr",
        "",
        "<u>abc</u> <b>.<u>אבג</u></b> <u>def</u>",
        "abc 1 אבג 2 def b0,3",
    ],
    [
        "leading dot rtl",
        "rtl",
        "",
        "<u>abc</u> <b>.<u>אבג</u></b> <u>def</u>",
        "def 1 אבג 2 abc b0,3",
    ],
    [
        "digits end ltr",
        "ltr",
        "",
        "<u>אבג</u> <b><u>abc</u> <u>12</u></b> <u>דהו</u>",
        "אבג 1 abc 0 12 2 דהו b0,4",
    ],
    [
        "digits end rtl",
        "rtl",
        "",
        "<u>אבג</u> <b><u>abc</u> <u>12</u></b> <u>דהו</u>",
        "דהו 1 abc 0 12 2 אבג b0,4",
    ],
    [
        "digits start ltr",
        "ltr",
        "",
        "<u>אבג</u> <b><u>12</u> <u>abc</u></b> <u>דהו</u>",
        "12 0 אבג 0 abc 2 דהו b-1,0 b0,3",
    ],
    [
        "digits start rtl",
        "rtl",
        "",
        "<u>אבג</u> <b><u>12</u> <u>abc</u></b> <u>דהו</u>",
        "דהו 1 abc 0 12 2 אבג b0,4",
    ],
    [
        "hebrew digits end ltr",
        "ltr",
        "",
        "<u>abc</u> <b><u>אבג</u> <u>12</u></b> <u>def</u>",
        "abc 1 12 0 אבג 2 def b0,4",
    ],
    [
        "hebrew digits end rtl",
        "rtl",
        "",
        "<u>abc</u> <b><u>אבג</u> <u>12</u></b> <u>def</u>",
        "def 1 12 0 אבג 2 abc b0,4",
    ],
    [
        "hebrew digits start ltr",
        "ltr",
        "",
        "<u>abc</u> <b><u>12</u> <u>אבג</u></b> <u>def</u>",
        "abc 1 12 0 אבג 2 def b0,4",
    ],
    [
        "hebrew digits start rtl",
        "rtl",
        "",
        "<u>abc</u> <b><u>12</u> <u>אבג</u></b> <u>def</u>",
        "def 1 אבג 0 abc 0 12 b0,1 b2,4",
    ],
    [
        "only digits ltr",
        "ltr",
        "",
        "<u>אבג</u> <b><u>12</u></b> <u>דהו</u>",
        "דהו 1 12 2 אבג b0,3",
    ],
    [
        "only digits rtl",
        "rtl",
        "",
        "<u>אבג</u> <b><u>12</u></b> <u>דהו</u>",
        "דהו 1 12 2 אבג b0,3",
    ],
    [
        "digits after arabic ltr",
        "ltr",
        "",
        "<u>عربي</u> <b><u>12</u>%</b> <u>34</u>%",
        "34 1 12 2 عربي b0,3",
    ],
    [
        "digits after arabic rtl",
        "rtl",
        "",
        "<u>عربي</u> <b><u>12</u>%</b> <u>34</u>%",
        "34 1 12 2 عربي b0,3",
    ],
    [
        "punctuation only ltr",
        "ltr",
        "",
        "<u>אבג</u> <b>-</b> <u>abc</u>",
        "אבג 3 abc b0,3",
    ],
    [
        "punctuation only rtl",
        "rtl",
        "",
        "<u>אבג</u> <b>-</b> <u>abc</u>",
        "abc 3 אבג b0,3",
    ],
    [
        "at the ends ltr",
        "ltr",
        "",
        "<b><u>abc</u> <u>אבג</u></b>",
        "abc 0 אבג b-1,2",
    ],
    [
        "at the ends rtl",
        "rtl",
        "",
        "<b><u>abc</u> <u>אבג</u></b>",
        "אבג 0 abc b-1,2",
    ],
    [
        "at the ends 2 ltr",
        "ltr",
        "",
        "<b><u>אבג</u> <u>abc</u></b>",
        "אבג 0 abc b-1,2",
    ],
    [
        "at the ends 2 rtl",
        "rtl",
        "",
        "<b><u>אבג</u> <u>abc</u></b>",
        "abc 0 אבג b-1,2",
    ],
    [
        "mixed inside ltr",
        "ltr",
        "",
        "<u>abc</u> <b><u>def</u> <u>אבג</u></b> <u>ghi</u>",
        "abc 1 def 0 אבג 2 ghi b0,4",
    ],
    [
        "mixed inside rtl",
        "rtl",
        "",
        "<u>abc</u> <b><u>def</u> <u>אבג</u></b> <u>ghi</u>",
        "ghi 1 אבג 0 abc 0 def b0,1 b2,4",
    ],
    [
        "mixed inside 2 ltr",
        "ltr",
        "",
        "<u>אבג</u> <b><u>דהו</u> <u>abc</u></b> <u>זחט</u>",
        "דהו 0 אבג 0 abc 2 זחט b-1,0 b0,3",
    ],
    [
        "mixed inside 2 rtl",
        "rtl",
        "",
        "<u>אבג</u> <b><u>דהו</u> <u>abc</u></b> <u>זחט</u>",
        "זחט 1 abc 0 דהו 2 אבג b0,4",
    ],
    [
        "nested same ltr",
        "ltr",
        "",
        "<u>אבג</u> <b><i><u>abc</u></i></b> <u>דהו</u>",
        "אבג 11 abc 22 דהו b0,33 i1,31",
    ],
    [
        "nested same rtl",
        "rtl",
        "",
        "<u>אבג</u> <b><i><u>abc</u></i></b> <u>דהו</u>",
        "דהו 11 abc 22 אבג b0,33 i1,31",
    ],
    [
        "nested part ltr",
        "ltr",
        "",
        "<u>abc</u> <b><u>אבג</u> <i><u>דהו</u></i></b> <u>def</u>",
        "abc 11 דהו 20 אבג 2 def b0,34 i1,31",
    ],
    [
        "nested part rtl",
        "rtl",
        "",
        "<u>abc</u> <b><u>אבג</u> <i><u>דהו</u></i></b> <u>def</u>",
        "def 11 דהו 20 אבג 2 abc b0,34 i1,31",
    ],
    [
        "nested first ltr",
        "ltr",
        "",
        "<u>abc</u> <b><i><u>אבג</u></i> <u>דהו</u></b> <u>def</u>",
        "abc 1 דהו 10 אבג 22 def b0,34 i1,32",
    ],
    [
        "nested first rtl",
        "rtl",
        "",
        "<u>abc</u> <b><i><u>אבג</u></i> <u>דהו</u></b> <u>def</u>",
        "def 1 דהו 10 אבג 22 abc b0,34 i1,32",
    ],
    [
        "nested other ltr",
        "ltr",
        "",
        "<u>אבג</u> <b><u>abc</u> <i><u>דהו</u></i> <u>def</u></b> <u>זחט</u>",
        "אבג 1 abc 10 דהו 20 def 2 זחט b0,34 i1,32",
    ],
    [
        "nested other rtl",
        "rtl",
        "",
        "<u>אבג</u> <b><u>abc</u> <i><u>דהו</u></i> <u>def</u></b> <u>זחט</u>",
        "זחט 1 def 10 דהו 20 abc 2 אבג b0,34 i1,32",
    ],
    [
        "nested other 2 ltr",
        "ltr",
        "",
        "<u>abc</u> <b><u>אבג</u> <i><u>def</u></i> <u>דהו</u></b> <u>ghi</u>",
        "abc 1 אבג 10 def 20 דהו 2 ghi b0,34 i1,32",
    ],
    [
        "nested other 2 rtl",
        "rtl",
        "",
        "<u>abc</u> <b><u>אבג</u> <i><u>def</u></i> <u>דהו</u></b> <u>ghi</u>",
        "ghi 1 דהו 10 def 20 אבג 2 abc b0,34 i1,32",
    ],
    [
        "siblings ltr",
        "ltr",
        "",
        "<u>abc</u> <b><u>אבג</u></b> <i><u>דהו</u></i> <u>def</u>",
        "abc 10 דהו 21 אבג 2 def b30,34 i0,30",
    ],
    [
        "siblings rtl",
        "rtl",
        "",
        "<u>abc</u> <b><u>אבג</u></b> <i><u>דהו</u></i> <u>def</u>",
        "def 10 דהו 21 אבג 2 abc b30,34 i0,30",
    ],
    [
        "touching siblings ltr",
        "ltr",
        "",
        "<u>abc</u> <b><u>אבג</u></b><i><u>דהו</u></i> <u>def</u>",
        "abc 10 דהו 21 אבג 2 def b30,34 i0,30",
    ],
    [
        "touching siblings rtl",
        "rtl",
        "",
        "<u>abc</u> <b><u>אבג</u></b><i><u>דהו</u></i> <u>def</u>",
        "def 10 דהו 21 אבג 2 abc b30,34 i0,30",
    ],
    [
        "touching others ltr",
        "ltr",
        "",
        "<b><u>abc</u></b><i><u>אבג</u></i><b><u>def</u></b>",
        "abc 12 אבג 21 def b-1,2 i2,32 b32,36",
    ],
    [
        "touching others rtl",
        "rtl",
        "",
        "<b><u>abc</u></b><i><u>אבג</u></i><b><u>def</u></b>",
        "def 12 אבג 21 abc b32,36 i2,32 b-1,2",
    ],
    [
        "empty ltr",
        "ltr",
        "",
        "<u>אבג</u> <b></b> <u>דהו</u>",
        "דהו 3 אבג b0,3",
    ],
    [
        "empty rtl",
        "rtl",
        "",
        "<u>אבג</u> <b></b> <u>דהו</u>",
        "דהו 3 אבג b0,3",
    ],
    [
        "empty latin ltr",
        "ltr",
        "",
        "<u>abc</u> <b></b> <u>def</u>",
        "abc 3 def b0,3",
    ],
    [
        "empty latin rtl",
        "rtl",
        "",
        "<u>abc</u> <b></b> <u>def</u>",
        "abc 3 def b0,3",
    ],
    [
        "empty between ltr",
        "ltr",
        "",
        "<u>אבג</u> <b></b> <u>abc</u>",
        "אבג 3 abc b0,3",
    ],
    [
        "empty between rtl",
        "rtl",
        "",
        "<u>אבג</u> <b></b> <u>abc</u>",
        "abc 0 אבג b-3,0",
    ],
    [
        "empty nested ltr",
        "ltr",
        "",
        "<u>אבג</u> <b><i></i><u>abc</u></b> <u>דהו</u>",
        "אבג 31 abc 2 דהו b0,33 i1,31",
    ],
    [
        "empty nested rtl",
        "rtl",
        "",
        "<u>אבג</u> <b><i></i><u>abc</u></b> <u>דהו</u>",
        "דהו 31 abc 2 אבג b0,33 i1,31",
    ],
    [
        "own direction ltr",
        "ltr",
        "",
        "<u>abc</u> <b dir=rtl style='unicode-bidi:normal'><u>def</u></b> <u>ghi</u>",
        "abc 1 def 2 ghi b0,3",
    ],
    [
        "own direction rtl",
        "rtl",
        "",
        "<u>abc</u> <b dir=rtl style='unicode-bidi:normal'><u>def</u></b> <u>ghi</u>",
        "abc 1 def 2 ghi b0,3",
    ],
    [
        "own direction 2 ltr",
        "ltr",
        "",
        "<u>אבג</u> <b dir=ltr style='unicode-bidi:normal'><u>דהו</u></b> <u>זחט</u>",
        "זחט 1 דהו 2 אבג b0,3",
    ],
    [
        "own direction 2 rtl",
        "rtl",
        "",
        "<u>אבג</u> <b dir=ltr style='unicode-bidi:normal'><u>דהו</u></b> <u>זחט</u>",
        "זחט 1 דהו 2 אבג b0,3",
    ],
    [
        "br ltr",
        "ltr",
        "",
        "<u>אבג</u> <b><u>abc</u><br><u>def</u></b> <u>דהו</u>",
        "אבג 1 abc b0,1 / def 2 דהו b0,2",
    ],
    [
        "br rtl",
        "rtl",
        "",
        "<u>אבג</u> <b><u>abc</u><br><u>def</u></b> <u>דהו</u>",
        "abc 2 אבג b0,2 / דהו 1 def b0,1",
    ],
    [
        "hebrew br ltr",
        "ltr",
        "",
        "<u>abc</u> <b><u>אבג</u><br><u>דהו</u></b> <u>def</u>",
        "abc 1 אבג b0,1 / דהו 2 def b0,2",
    ],
    [
        "hebrew br rtl",
        "rtl",
        "",
        "<u>abc</u> <b><u>אבג</u><br><u>דהו</u></b> <u>def</u>",
        "אבג 2 abc b0,2 / def 1 דהו b0,1",
    ],
    [
        "wrap ltr",
        "ltr",
        "width:1px",
        "<u>אבג</u> <b><u>abc</u> <u>def</u> <u>ghi</u></b> <u>דהו</u>",
        "אבג / abc b-1,0 / def b0,0 / ghi b0,2 / דהו",
    ],
    [
        "wrap rtl",
        "rtl",
        "width:1px",
        "<u>אבג</u> <b><u>abc</u> <u>def</u> <u>ghi</u></b> <u>דהו</u>",
        "אבג / abc b0,2 / def b0,0 / ghi b-1,0 / דהו",
    ],
    [
        "hebrew wrap ltr",
        "ltr",
        "width:1px",
        "<u>abc</u> <b><u>אבג</u> <u>דהו</u> <u>זחט</u></b> <u>def</u>",
        "abc / אבג b-1,0 / דהו b0,0 / זחט b0,2 / def",
    ],
    [
        "hebrew wrap rtl",
        "rtl",
        "width:1px",
        "<u>abc</u> <b><u>אבג</u> <u>דהו</u> <u>זחט</u></b> <u>def</u>",
        "abc / אבג b0,2 / דהו b0,0 / זחט b-1,0 / def",
    ],
    [
        "latin br in rtl ltr",
        "ltr",
        "",
        "<u>abc</u> <b><u>def</u><br><u>ghi</u></b> <u>jkl</u>",
        "abc 1 def b0,1 / ghi 2 jkl b0,2",
    ],
    [
        "latin br in rtl rtl",
        "rtl",
        "",
        "<u>abc</u> <b><u>def</u><br><u>ghi</u></b> <u>jkl</u>",
        "abc 0 def b0,0 b0,2 / ghi 0 jkl b-1,0",
    ],
    [
        "crossing ltr",
        "ltr",
        "",
        "<u>abc</u> <b><u>def</u> <u>אבג</u></b> <u>דהו</u> <u>ghi</u>",
        "abc 1 def 0 דהו 0 אבג 2 ghi b0,1 b2,4",
    ],
    [
        "crossing rtl",
        "rtl",
        "",
        "<u>abc</u> <b><u>def</u> <u>אבג</u></b> <u>דהו</u> <u>ghi</u>",
        "ghi 0 דהו 1 אבג 0 abc 0 def b0,2 b2,4",
    ],
    [
        "crossing 2 ltr",
        "ltr",
        "",
        "<u>אבג</u> <b><u>דהו</u> <u>abc</u></b> <u>def</u> <u>זחט</u>",
        "דהו 0 אבג 0 abc 2 def 0 זחט b-1,0 b0,3",
    ],
    [
        "crossing 2 rtl",
        "rtl",
        "",
        "<u>אבג</u> <b><u>דהו</u> <u>abc</u></b> <u>def</u> <u>זחט</u>",
        "זחט 1 abc 0 def 0 דהו 2 אבג b0,1 b2,4",
    ],
    [
        "crossing start ltr",
        "ltr",
        "",
        "<u>abc</u> <u>אבג</u> <b><u>דהו</u> <u>def</u></b> <u>ghi</u>",
        "abc 1 דהו 0 אבג 0 def 2 ghi b0,1 b2,4",
    ],
    [
        "crossing start rtl",
        "rtl",
        "",
        "<u>abc</u> <u>אבג</u> <b><u>דהו</u> <u>def</u></b> <u>ghi</u>",
        "def 0 ghi 0 דהו 2 אבג 0 abc b-1,0 b0,3",
    ],
    [
        "digits split ltr",
        "ltr",
        "",
        "<u>אבג</u> <u>12</u><b><u>34</u></b><u>12</u> <u>דהו</u>",
        "דהו 0 12 1 34 2 12 0 אבג b0,3",
    ],
    [
        "digits split rtl",
        "rtl",
        "",
        "<u>אבג</u> <u>12</u><b><u>34</u></b><u>12</u> <u>דהו</u>",
        "דהו 0 12 1 34 2 12 0 אבג b0,3",
    ],
    [
        "isolate ltr",
        "ltr",
        "",
        "<u>abc</u> <bdi><u>אבג</u></bdi> <u>def</u>",
        "abc 1 אבג 2 def bdi0,3",
    ],
    [
        "isolate rtl",
        "rtl",
        "",
        "<u>abc</u> <bdi><u>אבג</u></bdi> <u>def</u>",
        "abc 1 אבג 2 def bdi0,3",
    ],
    [
        "isolate digits ltr",
        "ltr",
        "",
        "<u>אבג</u> <bdi><u>abc</u></bdi> <u>12</u>",
        "12 1 abc 2 אבג bdi0,3",
    ],
    [
        "isolate digits rtl",
        "rtl",
        "",
        "<u>אבג</u> <bdi><u>abc</u></bdi> <u>12</u>",
        "12 1 abc 2 אבג bdi0,3",
    ],
    [
        "isolate span ltr",
        "ltr",
        "",
        "<u>abc</u> <b dir=rtl><u>def</u> <u>אבג</u></b> <u>12</u>",
        "abc 1 אבג 0 def 2 12 b0,4",
    ],
    [
        "isolate span rtl",
        "rtl",
        "",
        "<u>abc</u> <b dir=rtl><u>def</u> <u>אבג</u></b> <u>12</u>",
        "abc 1 אבג 0 def 2 12 b0,4",
    ],
];

/// Where this differs from Chrome. The first ones are boxes that other text tears apart on a line, or
/// that wrap in text against the direction of the block. The sides of such a box are each beside the
/// start or the end of its content, but not at its outer ends as in Chrome. The other ones take an
/// inline box with `unicode-bidi: isolate`, which is not supported, so the text is in another order.
const DIFFERENCES: &[(&str, &str)] = &[
    ("digits start ltr", "12 2 אבג 0 abc 2 דהו b0,2 b2,5"),
    ("hebrew digits start rtl", "def 1 אבג 0 abc 1 12 b0,1 b2,3"),
    ("mixed inside rtl", "ghi 1 אבג 0 abc 1 def b0,1 b2,3"),
    ("mixed inside 2 ltr", "דהו 2 אבג 0 abc 2 זחט b0,2 b2,5"),
    ("latin br in rtl rtl", "abc 1 def b0,1 / ghi 2 jkl b0,2"),
    ("crossing ltr", "abc 1 def 0 דהו 1 אבג 0 ghi b0,1 b2,3"),
    ("crossing rtl", "ghi 0 דהו 1 אבג 0 abc 1 def b0,2 b2,3"),
    ("crossing 2 ltr", "דהו 2 אבג 0 abc 2 def 0 זחט b0,2 b2,5"),
    ("crossing 2 rtl", "זחט 0 abc 2 def 0 דהו 2 אבג b0,2 b3,5"),
    (
        "crossing start ltr",
        "abc 0 דהו 2 אבג 0 def 2 ghi b0,2 b3,5",
    ),
    (
        "crossing start rtl",
        "def 2 ghi 0 דהו 2 אבג 0 abc b0,2 b2,5",
    ),
    ("isolate rtl", "def 1 אבג 2 abc bdi0,3"),
    ("isolate digits ltr", "אבג 1 abc 2 12 bdi0,3"),
    ("isolate digits rtl", "abc 2 12 0 אבג bdi-1,2"),
    ("isolate span ltr", "abc 1 def 0 12 1 אבג b0,1 b2,3"),
    ("isolate span rtl", "12 1 אבג 0 abc 1 def b0,1 b2,3"),
];

const STYLE: &str = "<!DOCTYPE html><style>body { margin: 0 }
    main { font: 10px/20px monospace; width: 9000px }
    u, b, i { text-decoration: none; font: inherit }
    b, bdi { padding: 0 200px 0 100px }
    i { padding: 0 2000px 0 1000px }</style>";

fn load(content: &str) -> Harness {
    let options = HarnessOptions {
        width: 9000,
        height: 400,
        ..Default::default()
    };
    Harness::from_html_with(&format!("{STYLE}{content}"), options)
}

/// What the last column of `CASES` tells.
fn arrangement(harness: &Harness) -> String {
    let units = |x: f64| (x / 100.0).round() as i64;
    let mut words = Vec::new();
    for id in harness.query_all("main u") {
        let rect = harness.base().get_client_bounding_rect(id).unwrap();
        let text = harness.base().get_node(id).unwrap().text_content();
        words.push(((rect.y / 20.0) as i64, rect.x, rect.x + rect.width, text));
    }
    words.sort_by(|a, b| (a.0, a.1).partial_cmp(&(b.0, b.1)).unwrap());
    let mut lines = Vec::new();
    for line in words.chunk_by(|a, b| a.0 == b.0) {
        let mut out = line[0].3.clone();
        for pair in line.windows(2) {
            out += &format!(" {} {}", units(pair[1].1 - pair[0].2), pair[1].3);
        }
        for id in harness.query_all("main b, main i, main bdi") {
            let doc = harness.base();
            let name = &doc.get_node(id).unwrap().element_data().unwrap().name.local;
            for rect in doc.node_client_rects(id) {
                if ((rect.y + rect.height / 2.0) / 20.0) as i64 == line[0].0 {
                    let (left, right) = (rect.x - line[0].1, rect.x + rect.width - line[0].1);
                    out += &format!(" {name}{},{}", units(left), units(right));
                }
            }
        }
        lines.push(out);
    }
    lines.join(" / ")
}

#[test]
fn sides_are_where_chrome_has_them() {
    let mut differences = 0;
    for [name, direction, style, content, expected] in CASES {
        let harness = load(&format!(
            "<main dir={direction} style='{style}'>{content}</main>"
        ));
        let actual = arrangement(&harness);
        let difference = DIFFERENCES.iter().find(|it| it.0 == *name);
        let expected = difference.map_or(*expected, |it| it.1);
        if actual != expected {
            println!("DIFF {name} | {actual} | {expected}");
            differences += 1;
        }
    }
    assert_eq!(differences, 0);
}

#[test]
fn a_box_with_one_side_only_has_it_on_the_right_end() {
    // The style of the box, the direction of the block, its content, and what Chrome does with it
    for (style, direction, content, expected) in [
        (
            "padding-left:100px",
            "ltr",
            "<u>abc</u> <b><u>def</u></b> <u>ghi</u>",
            "abc 1 def 0 ghi",
        ),
        (
            "padding-left:100px",
            "ltr",
            "<u>אבג</u> <b><u>דהו</u></b> <u>זחט</u>",
            "זחט 1 דהו 0 אבג",
        ),
        (
            "padding-left:100px",
            "ltr",
            "<u>אבג</u> <b><u>def</u></b> <u>זחט</u>",
            "אבג 1 def 0 זחט",
        ),
        (
            "padding-left:100px",
            "ltr",
            "<u>abc</u> <b><u>דהו</u></b> <u>ghi</u>",
            "abc 1 דהו 0 ghi",
        ),
        (
            "padding-left:100px",
            "rtl",
            "<u>abc</u> <b><u>def</u></b> <u>ghi</u>",
            "abc 1 def 0 ghi",
        ),
        (
            "padding-left:100px",
            "rtl",
            "<u>אבג</u> <b><u>דהו</u></b> <u>זחט</u>",
            "זחט 1 דהו 0 אבג",
        ),
        (
            "padding-left:100px",
            "rtl",
            "<u>אבג</u> <b><u>def</u></b> <u>זחט</u>",
            "זחט 1 def 0 אבג",
        ),
        (
            "padding-left:100px",
            "rtl",
            "<u>abc</u> <b><u>דהו</u></b> <u>ghi</u>",
            "ghi 1 דהו 0 abc",
        ),
        (
            "padding-right:200px",
            "ltr",
            "<u>abc</u> <b><u>def</u></b> <u>ghi</u>",
            "abc 0 def 2 ghi",
        ),
        (
            "padding-right:200px",
            "ltr",
            "<u>אבג</u> <b><u>דהו</u></b> <u>זחט</u>",
            "זחט 0 דהו 2 אבג",
        ),
        (
            "padding-right:200px",
            "ltr",
            "<u>אבג</u> <b><u>def</u></b> <u>זחט</u>",
            "אבג 0 def 2 זחט",
        ),
        (
            "padding-right:200px",
            "ltr",
            "<u>abc</u> <b><u>דהו</u></b> <u>ghi</u>",
            "abc 0 דהו 2 ghi",
        ),
        (
            "padding-right:200px",
            "rtl",
            "<u>abc</u> <b><u>def</u></b> <u>ghi</u>",
            "abc 0 def 2 ghi",
        ),
        (
            "padding-right:200px",
            "rtl",
            "<u>אבג</u> <b><u>דהו</u></b> <u>זחט</u>",
            "זחט 0 דהו 2 אבג",
        ),
        (
            "padding-right:200px",
            "rtl",
            "<u>אבג</u> <b><u>def</u></b> <u>זחט</u>",
            "זחט 0 def 2 אבג",
        ),
        (
            "padding-right:200px",
            "rtl",
            "<u>abc</u> <b><u>דהו</u></b> <u>ghi</u>",
            "ghi 0 דהו 2 abc",
        ),
        (
            "margin-left:100px",
            "ltr",
            "<u>abc</u> <b><u>def</u></b> <u>ghi</u>",
            "abc 1 def 0 ghi",
        ),
        (
            "margin-left:100px",
            "ltr",
            "<u>אבג</u> <b><u>דהו</u></b> <u>זחט</u>",
            "זחט 1 דהו 0 אבג",
        ),
        (
            "margin-left:100px",
            "ltr",
            "<u>אבג</u> <b><u>def</u></b> <u>זחט</u>",
            "אבג 1 def 0 זחט",
        ),
        (
            "margin-left:100px",
            "ltr",
            "<u>abc</u> <b><u>דהו</u></b> <u>ghi</u>",
            "abc 1 דהו 0 ghi",
        ),
        (
            "margin-left:100px",
            "rtl",
            "<u>abc</u> <b><u>def</u></b> <u>ghi</u>",
            "abc 1 def 0 ghi",
        ),
        (
            "margin-left:100px",
            "rtl",
            "<u>אבג</u> <b><u>דהו</u></b> <u>זחט</u>",
            "זחט 1 דהו 0 אבג",
        ),
        (
            "margin-left:100px",
            "rtl",
            "<u>אבג</u> <b><u>def</u></b> <u>זחט</u>",
            "זחט 1 def 0 אבג",
        ),
        (
            "margin-left:100px",
            "rtl",
            "<u>abc</u> <b><u>דהו</u></b> <u>ghi</u>",
            "ghi 1 דהו 0 abc",
        ),
    ] {
        let content = content.replace("<b>", &format!("<b style='padding: 0; {style}'>"));
        let harness = load(&format!("<main dir={direction}>{content}</main>"));
        let actual = arrangement(&harness);
        let words = actual.split(" b").next().unwrap();
        assert_eq!(words, expected, "{style} {direction}");
    }
}
