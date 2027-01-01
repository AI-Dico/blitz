//! `unicode-bidi` and `direction` on inline boxes, and overrides on blocks. Chrome 159 gave what the cases
//! expect, except where that is said.

use blitz_dom::node::TextLayout;
use blitz_dom::{QualName, local_name, ns};
use blitz_test_harness::{Harness, HarnessOptions};

/// A name, the direction and the style of the block, its content, and the characters on each line from
/// the left to the right, with `_` for a space and `#` for an image.
const ORDERS: &[[&str; 5]] = &[
    [
        "normal ltr in ltr",
        "ltr",
        "",
        "abc אבג <span style='unicode-bidi:normal;direction:ltr'>def 12 דהו!</span> 34 ghi",
        "abc_גבא_def_12_34_!והד_ghi",
    ],
    [
        "normal rtl in ltr",
        "ltr",
        "",
        "abc אבג <span style='unicode-bidi:normal;direction:rtl'>def 12 דהו!</span> 34 ghi",
        "abc_גבא_def_12_34_!והד_ghi",
    ],
    [
        "normal ltr in rtl",
        "rtl",
        "",
        "abc אבג <span style='unicode-bidi:normal;direction:ltr'>def 12 דהו!</span> 34 ghi",
        "ghi_34_!והד_def_12_גבא_abc",
    ],
    [
        "normal rtl in rtl",
        "rtl",
        "",
        "abc אבג <span style='unicode-bidi:normal;direction:rtl'>def 12 דהו!</span> 34 ghi",
        "ghi_34_!והד_def_12_גבא_abc",
    ],
    [
        "isolate ltr in ltr",
        "ltr",
        "",
        "abc אבג <span style='unicode-bidi:isolate;direction:ltr'>def 12 דהו!</span> 34 ghi",
        "abc_34_def_12_והד!_גבא_ghi",
    ],
    [
        "isolate rtl in ltr",
        "ltr",
        "",
        "abc אבג <span style='unicode-bidi:isolate;direction:rtl'>def 12 דהו!</span> 34 ghi",
        "abc_34_!והד_def_12_גבא_ghi",
    ],
    [
        "isolate ltr in rtl",
        "rtl",
        "",
        "abc אבג <span style='unicode-bidi:isolate;direction:ltr'>def 12 דהו!</span> 34 ghi",
        "ghi_34_def_12_והד!_גבא_abc",
    ],
    [
        "isolate rtl in rtl",
        "rtl",
        "",
        "abc אבג <span style='unicode-bidi:isolate;direction:rtl'>def 12 דהו!</span> 34 ghi",
        "ghi_34_!והד_def_12_גבא_abc",
    ],
    [
        "embed ltr in ltr",
        "ltr",
        "",
        "abc אבג <span style='unicode-bidi:embed;direction:ltr'>def 12 דהו!</span> 34 ghi",
        "abc_גבא_def_12_והד!_34_ghi",
    ],
    [
        "embed rtl in ltr",
        "ltr",
        "",
        "abc אבג <span style='unicode-bidi:embed;direction:rtl'>def 12 דהו!</span> 34 ghi",
        "abc_34_!והד_def_12_גבא_ghi",
    ],
    [
        "embed ltr in rtl",
        "rtl",
        "",
        "abc אבג <span style='unicode-bidi:embed;direction:ltr'>def 12 דהו!</span> 34 ghi",
        "def_12_והד!_34_ghi_גבא_abc",
    ],
    [
        "embed rtl in rtl",
        "rtl",
        "",
        "abc אבג <span style='unicode-bidi:embed;direction:rtl'>def 12 דהו!</span> 34 ghi",
        "ghi_34_!והד_def_12_גבא_abc",
    ],
    [
        "bidi-override ltr in ltr",
        "ltr",
        "",
        "abc אבג <span style='unicode-bidi:bidi-override;direction:ltr'>def 12 דהו!</span> 34 ghi",
        "abc_גבא_def_12_דהו!_34_ghi",
    ],
    [
        "bidi-override rtl in ltr",
        "ltr",
        "",
        "abc אבג <span style='unicode-bidi:bidi-override;direction:rtl'>def 12 דהו!</span> 34 ghi",
        "abc_34_!והד_21_fed_גבא_ghi",
    ],
    [
        "bidi-override ltr in rtl",
        "rtl",
        "",
        "abc אבג <span style='unicode-bidi:bidi-override;direction:ltr'>def 12 דהו!</span> 34 ghi",
        "def_12_דהו!_34_ghi_גבא_abc",
    ],
    [
        "bidi-override rtl in rtl",
        "rtl",
        "",
        "abc אבג <span style='unicode-bidi:bidi-override;direction:rtl'>def 12 דהו!</span> 34 ghi",
        "ghi_34_!והד_21_fed_גבא_abc",
    ],
    [
        "isolate-override ltr in ltr",
        "ltr",
        "",
        "abc אבג <span style='unicode-bidi:isolate-override;direction:ltr'>def 12 דהו!</span> 34 ghi",
        "abc_34_def_12_דהו!_גבא_ghi",
    ],
    [
        "isolate-override rtl in ltr",
        "ltr",
        "",
        "abc אבג <span style='unicode-bidi:isolate-override;direction:rtl'>def 12 דהו!</span> 34 ghi",
        "abc_34_!והד_21_fed_גבא_ghi",
    ],
    [
        "isolate-override ltr in rtl",
        "rtl",
        "",
        "abc אבג <span style='unicode-bidi:isolate-override;direction:ltr'>def 12 דהו!</span> 34 ghi",
        "ghi_34_def_12_דהו!_גבא_abc",
    ],
    [
        "isolate-override rtl in rtl",
        "rtl",
        "",
        "abc אבג <span style='unicode-bidi:isolate-override;direction:rtl'>def 12 דהו!</span> 34 ghi",
        "ghi_34_!והד_21_fed_גבא_abc",
    ],
    [
        "plaintext ltr in ltr",
        "ltr",
        "",
        "abc אבג <span style='unicode-bidi:plaintext;direction:ltr'>def 12 דהו!</span> 34 ghi",
        "abc_34_def_12_והד!_גבא_ghi",
    ],
    [
        "plaintext rtl in ltr",
        "ltr",
        "",
        "abc אבג <span style='unicode-bidi:plaintext;direction:rtl'>def 12 דהו!</span> 34 ghi",
        "abc_34_def_12_והד!_גבא_ghi",
    ],
    [
        "plaintext ltr in rtl",
        "rtl",
        "",
        "abc אבג <span style='unicode-bidi:plaintext;direction:ltr'>def 12 דהו!</span> 34 ghi",
        "ghi_34_def_12_והד!_גבא_abc",
    ],
    [
        "plaintext rtl in rtl",
        "rtl",
        "",
        "abc אבג <span style='unicode-bidi:plaintext;direction:rtl'>def 12 דהו!</span> 34 ghi",
        "ghi_34_def_12_והד!_גבא_abc",
    ],
    [
        "bdi",
        "ltr",
        "",
        "אבג <bdi dir=ltr>abc</bdi> 12",
        "12_abc_גבא",
    ],
    [
        "bdo",
        "ltr",
        "",
        "abc <bdo dir=rtl>def 12 אבג</bdo> ghi",
        "abc_גבא_21_fed_ghi",
    ],
    [
        "span dir",
        "ltr",
        "",
        "abc <span dir=rtl>אבג def!</span> ghi",
        "abc_!def_גבא_ghi",
    ],
    [
        "adjacent isolates",
        "ltr",
        "",
        "<bdi dir=rtl>אבג</bdi><bdi dir=rtl>דהו</bdi>",
        "גבאוהד",
    ],
    [
        "adjacent embeds",
        "ltr",
        "",
        "<span style='unicode-bidi:embed;direction:rtl'>אבג</span><span style='unicode-bidi:embed;direction:rtl'>דהו</span>",
        "והדגבא",
    ],
    [
        "isolate in digits",
        "rtl",
        "",
        "12<bdi dir=ltr>a</bdi>34",
        "34a12",
    ],
    [
        "empty isolate in digits",
        "rtl",
        "",
        "12<bdi dir=ltr></bdi>34",
        "3412",
    ],
    [
        "empty embed in digits",
        "rtl",
        "",
        "12<span style='unicode-bidi:embed;direction:ltr'></span>34",
        "1234",
    ],
    [
        "override in isolate",
        "ltr",
        "",
        "abc <bdi dir=rtl>de <bdo dir=ltr>אבג f</bdo> gh</bdi> ij",
        "abc_de_אבג_f_gh_ij",
    ],
    [
        "isolate in override",
        "ltr",
        "",
        "abc <bdo dir=rtl>de <bdi dir=ltr>fg אבג</bdi> hi</bdo> jk",
        "abc_ih_fg_גבא_ed_jk",
    ],
    [
        "normal in override",
        "ltr",
        "",
        "abc <bdo dir=rtl>de <i>fg</i> hi</bdo> jk",
        "abc_ih_gf_ed_jk",
    ],
    [
        "atomic in override",
        "ltr",
        "",
        "<bdo dir=rtl>ab<img width=10 height=10>cd</bdo>",
        "dc#ba",
    ],
    [
        "atomic between",
        "ltr",
        "",
        "אבג<img width=10 height=10>דהו <bdi dir=rtl>ab<img width=10 height=10>cd</bdi>",
        "והד#גבא_ab#cd",
    ],
    [
        "space at the start",
        "ltr",
        "",
        "abc<bdi dir=rtl> אבג </bdi>def",
        "abc_גבא_def",
    ],
    [
        "space on both sides",
        "ltr",
        "",
        "abc <bdi dir=rtl> אבג </bdi> def",
        "abc__גבאdef",
    ],
    [
        "space only",
        "ltr",
        "",
        "abc<bdi dir=rtl> </bdi>def",
        "abc_def",
    ],
    [
        "pre wrap",
        "ltr",
        "white-space:pre-wrap",
        "abc <bdi dir=rtl> אבג </bdi> def",
        "abc__גבא__def",
    ],
    [
        "br",
        "ltr",
        "",
        "a <bdo dir=rtl>bc<br>de <i>fg</i></bdo> hi",
        "a_cb / gf_ed_hi",
    ],
    [
        "br at the end",
        "ltr",
        "",
        "a <bdo dir=rtl>bc<br></bdo>de fg",
        "a_cb / de_fg",
    ],
    [
        "br in isolate",
        "rtl",
        "",
        "אבג <bdi dir=ltr>דהו bc<br>זחט de</bdi> fg",
        "והד_bc_גבא / fg_טחז_de",
    ],
    [
        "newlines",
        "ltr",
        "white-space:pre",
        "a <bdo dir=rtl>bc\nde\n\nfg</bdo> hi",
        "a_cb / ed / gf_hi",
    ],
    [
        "newline at the end",
        "ltr",
        "white-space:pre",
        "a <bdo dir=rtl>bc\n</bdo>de",
        "a_cb / de",
    ],
    [
        "pre line",
        "ltr",
        "white-space:pre-line",
        "a <bdo dir=rtl>bc \n de</bdo> fg",
        "a_cb / ed_fg",
    ],
    [
        "block override rtl",
        "rtl",
        "unicode-bidi:bidi-override",
        "abc אבג 12",
        "21_גבא_cba",
    ],
    [
        "block override ltr",
        "ltr",
        "unicode-bidi:bidi-override",
        "abc אבג 12",
        "abc_אבג_12",
    ],
    [
        "block isolate override",
        "rtl",
        "unicode-bidi:isolate-override",
        "abc אבג 12<br>de <i>fg</i>",
        "21_גבא_cba / gf_ed",
    ],
    [
        "block isolate",
        "rtl",
        "unicode-bidi:isolate",
        "abc אבג 12",
        "12_גבא_abc",
    ],
    [
        "block embed",
        "rtl",
        "unicode-bidi:embed",
        "abc אבג 12",
        "12_גבא_abc",
    ],
    [
        "block override with isolate",
        "rtl",
        "unicode-bidi:bidi-override",
        "abc <bdi dir=ltr>de אבג</bdi> fg",
        "gf_de_גבא_cba",
    ],
    [
        "block override with blocks",
        "rtl",
        "unicode-bidi:bidi-override",
        "abc def<div>ghi jkl</div>mno",
        "fed_cba / ghi_jkl / onm",
    ],
    [
        "block plaintext",
        "ltr",
        "unicode-bidi:plaintext",
        "אבג abc!<br>def דהו!<br>זחט ghi!",
        "!abc_גבא / def_והד! / !ghi_טחז",
    ],
    [
        "block plaintext pre",
        "rtl",
        "unicode-bidi:plaintext;white-space:pre",
        "abc אבג!\nדהו def!\n12!\nghi זחט!",
        "abc_גבא! / !def_והד / 12! / ghi_טחז!",
    ],
    [
        "block plaintext neutral first",
        "rtl",
        "unicode-bidi:plaintext;white-space:pre",
        "12!\nדהו def!",
        "12! / !def_והד",
    ],
    [
        "plaintext paragraphs",
        "ltr",
        "white-space:pre",
        "ab <span style='unicode-bidi:plaintext'>אבג c!\nde דהו!\nזחט f!</span> gh",
        "ab_!c_גבא / de_והד! / !f_טחז_gh",
    ],
    [
        "plaintext neutral",
        "rtl",
        "",
        "אבג <span style='unicode-bidi:plaintext'>12 (3)!</span> דהו",
        "והד_12_(3)!_גבא",
    ],
    [
        "split by a block",
        "ltr",
        "",
        "a <bdo dir=rtl>bc de<p style='margin:0'>fg אבג</p>hi jk</bdo> lm",
        "a_ed_cb / גבא_fg / kj_ih_lm",
    ],
    [
        "contents",
        "ltr",
        "",
        "abc <bdo dir=rtl style='display:contents'>def אבג</bdo> ghi",
        "abc_גבא_fed_ghi",
    ],
    [
        "in contents",
        "ltr",
        "",
        "abc <i style='display:contents'><bdo dir=rtl>def אבג</bdo></i> ghi",
        "abc_גבא_fed_ghi",
    ],
    [
        "brackets",
        "ltr",
        "",
        "אבג (<bdi dir=ltr>abc</bdi>) דהו",
        "והד_)abc(_גבא",
    ],
    [
        "arabic digits",
        "ltr",
        "",
        "ابت <bdi dir=ltr>12</bdi>-34",
        "34-12_تبا",
    ],
    [
        "nested",
        "ltr",
        "",
        "a<bdi dir=rtl>b<bdi dir=ltr>cאבג<bdi dir=rtl>d דהו</bdi></bdi>e</bdi>f",
        "abcגבאוהד_def",
    ],
    [
        "wrap in isolate",
        "ltr",
        "width:8.5ch",
        "ab, <bdi dir=rtl>cd! ef! gh! ij!</bdi> kl",
        "ab,_cd! / ef!_gh! / !ij_kl",
    ],
    [
        "wrap in override",
        "ltr",
        "width:8.5ch",
        "ab <bdo dir=rtl>cd ef gh ij kl</bdo> mn op qr",
        "ab_fe_dc / lk_ji_hg / mn_op_qr",
    ],
    [
        "wrap after space",
        "ltr",
        "width:5.5ch;text-align:right",
        "<bdi dir=ltr>abc </bdi>def <bdi dir=ltr>ghi</bdi> jkl",
        "abc / def / ghi / jkl",
    ],
    [
        "wrap before mark",
        "ltr",
        "width:5.5ch",
        "ab <bdi dir=ltr>cd</bdi>, ef",
        "ab / cd, / ef",
    ],
    [
        "wrap anywhere",
        "ltr",
        "width:4.5ch;overflow-wrap:anywhere",
        "ab<bdi dir=ltr>cdef</bdi>ghij",
        "abcd / efgh / ij",
    ],
    [
        "break all",
        "ltr",
        "width:4.5ch;word-break:break-all",
        "ab<bdi dir=ltr>cdef</bdi>ghij",
        "abcd / efgh / ij",
    ],
    [
        "cjk",
        "ltr",
        "width:5.5ch",
        "a <bdi dir=ltr>中中</bdi>中中",
        "a_中中 / 中中",
    ],
    [
        "letter spacing",
        "ltr",
        "letter-spacing:5px",
        "ab<bdi dir=ltr>cd</bdi>ef",
        "abcdef",
    ],
    [
        "nowrap",
        "ltr",
        "width:5.5ch",
        "ab <bdi dir=rtl style='white-space:nowrap'>cd! ef!</bdi> gh",
        "ab / !cd!_ef / gh",
    ],
    [
        "wrap with two marks",
        "ltr",
        "width:5.5ch",
        "abc <bdo dir=ltr><bdi dir=ltr>de</bdi></bdo> <bdi dir=ltr>fg</bdi>",
        "abc / de_fg",
    ],
    [
        "empty at the start of a line",
        "rtl",
        "",
        "<bdi dir=ltr></bdi>abc!<br><bdi dir=ltr> </bdi><br>de!",
        "!abc / !de",
    ],
    [
        "first letter",
        "ltr",
        "",
        "<bdo dir=rtl>abc</bdo> de",
        "cba_de",
    ],
    [
        "out of flow",
        "ltr",
        "",
        "a <bdo dir=rtl>bc<em style='position:absolute;left:300px'></em>de</bdo> f",
        "a_edcb_f",
    ],
    [
        "plaintext tab",
        "ltr",
        "unicode-bidi:plaintext;white-space:pre",
        "אב\nabc\tdef",
        "בא / abc\tdef",
    ],
    [
        "marker",
        "ltr",
        "",
        "<ul style='list-style:inside \"אב \";margin:0;padding:0'><li>1 cd</ul>",
        "בא_1_cd",
    ],
    [
        "marker in rtl",
        "rtl",
        "",
        "<ul style='list-style:inside \"אב \";margin:0;padding:0'><li>1 cd</ul>",
        "cd_1_בא",
    ],
    [
        "marker with a digit",
        "ltr",
        "",
        "<ul style='list-style:inside \"אב 1 \";margin:0;padding:0'><li>2 cd</ul>",
        "1_בא_2_cd",
    ],
    [
        "marker with a digit in rtl",
        "rtl",
        "",
        "<ul style='list-style:inside \"אב 1 \";margin:0;padding:0'><li>2 cd</ul>",
        "cd_2_1_בא",
    ],
    [
        "separator in isolate",
        "ltr",
        "",
        "A <bdi dir=rtl style='white-space:pre'>x!\u{1c}B!</bdi>C",
        "A_!x\u{1c}B!C",
    ],
];

/// The same for boxes with room on their sides, with what `inline_box_bidi.rs` has: the words on each
/// line with the gaps between them, and then the sides of the boxes, in units of 100px.
const SIDES: &[[&str; 5]] = &[
    [
        "isolate ltr in ltr",
        "ltr",
        "",
        "<u>abc</u> <b style='unicode-bidi:isolate;direction:ltr'><u>def</u> <u>אבג</u></b> <u>דהו</u>",
        "abc 1 def 0 אבג 2 דהו b0,4",
    ],
    [
        "embed ltr in ltr",
        "ltr",
        "",
        "<u>abc</u> <b style='unicode-bidi:embed;direction:ltr'><u>def</u> <u>אבג</u></b> <u>דהו</u>",
        "abc 1 def 0 אבג 2 דהו b0,4",
    ],
    [
        "override ltr in ltr",
        "ltr",
        "",
        "<u>abc</u> <b style='unicode-bidi:bidi-override;direction:ltr'><u>def</u> <u>אבג</u></b> <u>דהו</u>",
        "abc 1 def 0 אבג 2 דהו b0,4",
    ],
    [
        "plaintext ltr in ltr",
        "ltr",
        "",
        "<u>דהו</u> <b style='unicode-bidi:plaintext;direction:ltr'><u>אבג</u> <u>def</u></b> <u>abc</u>",
        "דהו 1 def 0 אבג 2 abc b0,4",
    ],
    [
        "isolate rtl in ltr",
        "ltr",
        "",
        "<u>abc</u> <b style='unicode-bidi:isolate;direction:rtl'><u>def</u> <u>אבג</u></b> <u>דהו</u>",
        "abc 1 אבג 0 def 2 דהו b0,4",
    ],
    [
        "embed rtl in ltr",
        "ltr",
        "",
        "<u>abc</u> <b style='unicode-bidi:embed;direction:rtl'><u>def</u> <u>אבג</u></b> <u>דהו</u>",
        "abc 0 דהו 1 אבג 0 def b0,4",
    ],
    [
        "override rtl in ltr",
        "ltr",
        "",
        "<u>abc</u> <b style='unicode-bidi:bidi-override;direction:rtl'><u>def</u> <u>אבג</u></b> <u>דהו</u>",
        "abc 0 דהו 1 אבג 0 def b0,4",
    ],
    [
        "plaintext rtl in ltr",
        "ltr",
        "",
        "<u>דהו</u> <b style='unicode-bidi:plaintext;direction:rtl'><u>אבג</u> <u>def</u></b> <u>abc</u>",
        "דהו 1 def 0 אבג 2 abc b0,4",
    ],
    [
        "box around an isolate ltr",
        "ltr",
        "",
        "<u>abc</u> <b><bdi dir=rtl style='padding:0'><u>def</u> <u>אבג</u></bdi></b> <u>דהו</u>",
        "abc 1 אבג 0 def 2 דהו b0,4",
    ],
    [
        "box in an isolate ltr",
        "ltr",
        "",
        "<u>abc</u> <bdi dir=rtl style='padding:0'><b><u>def</u></b> <u>אבג</u></bdi> <u>דהו</u>",
        "abc 0 אבג 1 def 2 דהו b0,4",
    ],
    [
        "boxes in both ltr",
        "ltr",
        "",
        "<u>abc</u> <bdi dir=rtl><i dir=ltr><u>def</u> <u>אבג</u></i></bdi> <u>דהו</u>",
        "abc 11 def 0 אבג 22 דהו bdi0,34 i1,32",
    ],
    [
        "adjacent ltr",
        "ltr",
        "",
        "<bdi dir=rtl><u>אבג</u></bdi><bdi dir=rtl><u>דהו</u></bdi>",
        "אבג 3 דהו bdi-1,2 bdi2,5",
    ],
    [
        "empty ltr",
        "ltr",
        "",
        "<u>אבג</u><bdi dir=rtl></bdi><u>דהו</u>",
        "דהו 3 אבג bdi0,3",
    ],
    [
        "break ltr",
        "ltr",
        "",
        "<u>abc</u> <b style='unicode-bidi:isolate-override;direction:rtl'><u>def</u><br><u>אבג</u></b> <u>דהו</u>",
        "abc 0 def b0,2 / אבג 0 דהו b-1,0",
    ],
    [
        "block override ltr",
        "ltr",
        "unicode-bidi:bidi-override",
        "<u>abc</u> <b><u>אבג</u></b> <u>def</u>",
        "abc 1 אבג 2 def b0,3",
    ],
    [
        "space at the end ltr",
        "ltr",
        "",
        "<u>אבג</u> <bdi dir=rtl><u>abc</u> </bdi><u>דהו</u>",
        "דהו 1 abc 2 אבג bdi0,3",
    ],
    [
        "one side ltr",
        "ltr",
        "",
        "<u>אבג</u> <b style='padding-right:0'><bdo dir=rtl style='padding:0'><u>abc</u></bdo></b> <u>דהו</u>",
        "דהו 1 abc 0 אבג b0,1",
    ],
    [
        "isolate ltr in rtl",
        "rtl",
        "",
        "<u>abc</u> <b style='unicode-bidi:isolate;direction:ltr'><u>def</u> <u>אבג</u></b> <u>דהו</u>",
        "דהו 1 def 0 אבג 2 abc b0,4",
    ],
    [
        "embed ltr in rtl",
        "rtl",
        "",
        "<u>abc</u> <b style='unicode-bidi:embed;direction:ltr'><u>def</u> <u>אבג</u></b> <u>דהו</u>",
        "דהו 0 abc 1 def 0 אבג b0,4",
    ],
    [
        "override ltr in rtl",
        "rtl",
        "",
        "<u>abc</u> <b style='unicode-bidi:bidi-override;direction:ltr'><u>def</u> <u>אבג</u></b> <u>דהו</u>",
        "דהו 0 abc 1 def 0 אבג b0,4",
    ],
    [
        "plaintext ltr in rtl",
        "rtl",
        "",
        "<u>דהו</u> <b style='unicode-bidi:plaintext;direction:ltr'><u>אבג</u> <u>def</u></b> <u>abc</u>",
        "abc 1 def 0 אבג 2 דהו b0,4",
    ],
    [
        "isolate rtl in rtl",
        "rtl",
        "",
        "<u>abc</u> <b style='unicode-bidi:isolate;direction:rtl'><u>def</u> <u>אבג</u></b> <u>דהו</u>",
        "דהו 1 אבג 0 def 2 abc b0,4",
    ],
    [
        "embed rtl in rtl",
        "rtl",
        "",
        "<u>abc</u> <b style='unicode-bidi:embed;direction:rtl'><u>def</u> <u>אבג</u></b> <u>דהו</u>",
        "דהו 1 אבג 0 def 2 abc b0,4",
    ],
    [
        "override rtl in rtl",
        "rtl",
        "",
        "<u>abc</u> <b style='unicode-bidi:bidi-override;direction:rtl'><u>def</u> <u>אבג</u></b> <u>דהו</u>",
        "דהו 1 אבג 0 def 2 abc b0,4",
    ],
    [
        "plaintext rtl in rtl",
        "rtl",
        "",
        "<u>דהו</u> <b style='unicode-bidi:plaintext;direction:rtl'><u>אבג</u> <u>def</u></b> <u>abc</u>",
        "abc 1 def 0 אבג 2 דהו b0,4",
    ],
    [
        "box around an isolate rtl",
        "rtl",
        "",
        "<u>abc</u> <b><bdi dir=rtl style='padding:0'><u>def</u> <u>אבג</u></bdi></b> <u>דהו</u>",
        "דהו 1 אבג 0 def 2 abc b0,4",
    ],
    [
        "box in an isolate rtl",
        "rtl",
        "",
        "<u>abc</u> <bdi dir=rtl style='padding:0'><b><u>def</u></b> <u>אבג</u></bdi> <u>דהו</u>",
        "דהו 0 אבג 1 def 2 abc b0,4",
    ],
    [
        "boxes in both rtl",
        "rtl",
        "",
        "<u>abc</u> <bdi dir=rtl><i dir=ltr><u>def</u> <u>אבג</u></i></bdi> <u>דהו</u>",
        "דהו 11 def 0 אבג 22 abc bdi0,34 i1,32",
    ],
    [
        "adjacent rtl",
        "rtl",
        "",
        "<bdi dir=rtl><u>אבג</u></bdi><bdi dir=rtl><u>דהו</u></bdi>",
        "דהו 3 אבג bdi2,5 bdi-1,2",
    ],
    [
        "empty rtl",
        "rtl",
        "",
        "<u>אבג</u><bdi dir=rtl></bdi><u>דהו</u>",
        "דהו 3 אבג bdi0,3",
    ],
    [
        "break rtl",
        "rtl",
        "",
        "<u>abc</u> <b style='unicode-bidi:isolate-override;direction:rtl'><u>def</u><br><u>אבג</u></b> <u>דהו</u>",
        "def 2 abc b0,2 / דהו 1 אבג b0,1",
    ],
    [
        "block override rtl",
        "rtl",
        "unicode-bidi:bidi-override",
        "<u>abc</u> <b><u>אבג</u></b> <u>def</u>",
        "def 1 אבג 2 abc b0,3",
    ],
    [
        "space at the end rtl",
        "rtl",
        "",
        "<u>אבג</u> <bdi dir=rtl><u>abc</u> </bdi><u>דהו</u>",
        "דהו 1 abc 2 אבג bdi0,3",
    ],
    [
        "one side rtl",
        "rtl",
        "",
        "<u>אבג</u> <b style='padding-right:0'><bdo dir=rtl style='padding:0'><u>abc</u></bdo></b> <u>דהו</u>",
        "דהו 1 abc 0 אבג b0,1",
    ],
    [
        "empty after a space ltr",
        "ltr",
        "",
        "<u>abc</u> <b style='padding-right:0'></b><bdo dir=rtl style='unicode-bidi:bidi-override'><u>def</u></bdo>",
        "abc 0 def b0,1",
    ],
    [
        "empty after a space rtl",
        "rtl",
        "",
        "<u>abc</u> <b style='padding-right:0'></b><bdo dir=rtl style='unicode-bidi:bidi-override'><u>def</u></bdo>",
        "def 1 abc b0,1",
    ],
];

/// Where the order is not that of Chrome. An inline box with a block in it is on lines of its own. And an
/// element with `display: contents` has no box that `unicode-bidi` could be for, but Chrome has one
/// around text directly in it. A tab always has the direction of the first paragraph in Parley.
const DIFFERENCES: &[(&str, &str)] = &[
    ("split by a block", "a / ed_cb / גבא_fg / kj_ih / lm"),
    ("contents", "abc_def_גבא_ghi"),
    ("plaintext tab", "בא / def\tabc"),
];

const STYLE: &str = "<!DOCTYPE html><style>body { margin: 0 }
    main::first-letter { color: red }
    main { font: 20px/40px monospace; width: 600px }
    i, em { font: inherit } img { vertical-align: top }</style>";

const SIDES_STYLE: &str = "<!DOCTYPE html><style>body { margin: 0 }
    main { font: 10px/20px monospace; width: 9000px }
    u, b, i { text-decoration: none; font: inherit }
    b, bdi { padding: 0 200px 0 100px }
    i { padding: 0 2000px 0 1000px }</style>";

fn load(html: &str) -> Harness {
    let options = HarnessOptions {
        width: 9000,
        height: 400,
        ..Default::default()
    };
    Harness::from_html_with(html, options)
}

fn with_layouts(harness: &Harness, mut f: impl FnMut(&TextLayout)) {
    let doc = harness.base();
    let mut stack = vec![harness.node("main")];
    while let Some(id) = stack.pop() {
        let node = doc.get_node(id).unwrap();
        let data = node.element_data();
        if let Some(text) = data.and_then(|data| data.inline_layout_data.as_ref()) {
            f(text);
        }
        stack.extend(node.layout_children.borrow().iter().flatten().rev());
    }
}

/// What the last column of `ORDERS` tells
fn order(harness: &Harness) -> String {
    let mut lines = Vec::new();
    with_layouts(harness, |text| {
        for line in text.layout.lines() {
            let clusters = line.runs().flat_map(|run| run.visual_clusters());
            let clusters = clusters.filter(|cluster| cluster.advance() > 0.0);
            let chars: String = clusters.map(|it| &text.text[it.text_range()]).collect();
            let chars = chars.trim().replace(' ', "_").replace('\u{fffc}', "#");
            if !chars.is_empty() {
                lines.push(chars);
            }
        }
    });
    lines.join(" / ")
}

/// What the last column of `SIDES` tells
fn sides(harness: &Harness) -> String {
    let units = |x: f64| (x / 100.0).round() as i64;
    let doc = harness.base();
    let mut words = Vec::new();
    for id in harness.query_all("main u") {
        let rect = doc.get_client_bounding_rect(id).unwrap();
        let text = doc.get_node(id).unwrap().text_content();
        words.push(((rect.y / 20.0) as i64, rect.x, rect.x + rect.width, text));
    }
    words.sort_by(|a, b| (a.0, a.1).partial_cmp(&(b.0, b.1)).unwrap());
    let mut lines = Vec::new();
    for line in words.chunk_by(|a, b| a.0 == b.0) {
        let mut out = line[0].3.clone();
        for pair in line.windows(2) {
            out += &format!(" {} {}", units(pair[1].1 - pair[0].2), pair[1].3);
        }
        for id in harness.query_all("main :is(b, i, bdi):not([style*='padding:0'])") {
            let name = &doc.get_node(id).unwrap().element_data().unwrap().name.local;
            let rects = doc.node_client_rects(id).into_iter();
            let on_line = rects.filter(|it| ((it.y + it.height / 2.0) / 20.0) as i64 == line[0].0);
            if let Some(rect) = on_line.reduce(|a, b| a.union(b)) {
                let (left, right) = (rect.x - line[0].1, rect.x + rect.width - line[0].1);
                out += &format!(" {name}{},{}", units(left), units(right));
            }
        }
        lines.push(out);
    }
    lines.join(" / ")
}

fn check(cases: &[[&str; 5]], head: &str, tell: fn(&Harness) -> String) {
    let mut wrong = 0;
    for [name, direction, style, content, expected] in cases {
        let harness = load(&format!(
            "{head}<main dir={direction} style=\"{style}\">{content}</main>"
        ));
        let actual = tell(&harness);
        let difference = DIFFERENCES.iter().find(|it| it.0 == *name);
        let expected = difference.map_or(*expected, |it| it.1);
        if actual != expected {
            println!("DIFF {name} | {actual} | {expected}");
            wrong += 1;
        }
    }
    assert_eq!(wrong, 0);
}

#[test]
fn text_is_in_the_order_of_chrome() {
    check(ORDERS, STYLE, order);
}

/// Only the first ones of these are isolates for Parley
#[test]
fn many_isolates_in_an_override_are_in_order() {
    let content = "<bdi dir=ltr>ab</bdi>c".repeat(1100);
    let style = "white-space:nowrap";
    let html = format!("{STYLE}<main style='{style}'><bdo dir=rtl>{content}</bdo></main>");
    assert!(order(&load(&html)) == "cab".repeat(1100));
}

#[test]
fn sides_are_at_the_ends_of_an_embedding() {
    check(SIDES, SIDES_STYLE, sides);
}

/// White space that is kept before the end of a box does not take the room there away
#[test]
fn a_box_has_its_end_after_white_space_and_before_a_break() {
    for bidi in ["normal", "isolate", "bidi-override"] {
        let harness = load(&format!(
            "{STYLE}<main><i style='unicode-bidi:{bidi}; white-space:pre; padding-right:50px'>ab  \n</i></main>"
        ));
        let id = harness.node("i");
        let rect = harness.base().get_client_bounding_rect(id).unwrap();
        assert!(rect.width > 90.0, "{bidi}: {}", rect.width);
    }
}

#[test]
fn changes_reorder_the_text() {
    let content = |style: &str, text: &str| {
        format!("{STYLE}<main>abc <span id=s style='{style}'>{text}</span> ghi</main>")
    };
    let mut harness = load(&content("", "def!"));
    assert_eq!(order(&harness), "abc_def!_ghi");
    for (style, text, expected) in [
        ("direction:rtl", "def!", "abc_def!_ghi"),
        ("direction:rtl;unicode-bidi:isolate", "def!", "abc_!def_ghi"),
        (
            "direction:rtl;unicode-bidi:bidi-override",
            "def!",
            "abc_!fed_ghi",
        ),
        (
            "direction:rtl;unicode-bidi:bidi-override",
            "xyz",
            "abc_zyx_ghi",
        ),
        (
            "direction:ltr;unicode-bidi:bidi-override",
            "xyz",
            "abc_xyz_ghi",
        ),
        ("", "def!", "abc_def!_ghi"),
    ] {
        let span = harness.node("#s");
        let child = harness.base().get_node(span).unwrap().children[0];
        {
            let mut doc = harness.base_mut();
            let mut mutator = doc.mutate();
            mutator.set_attribute(
                span,
                QualName::new(None, ns!(), local_name!("style")),
                style,
            );
            mutator.set_node_text(child, text);
        }
        harness.pump();
        assert_eq!(order(&harness), expected, "{style}");
        assert_eq!(order(&load(&content(style, text))), expected, "{style}");
    }
}

/// The characters for the algorithm change nothing but the order
#[test]
fn controls_are_no_content() {
    let height = |content: &str| {
        let harness = load(&format!("{STYLE}<main>{content}</main>"));
        harness.layout_rect("main").height
    };
    for content in [
        "<bdi></bdi>",
        " <bdi dir=rtl> </bdi> ",
        "<bdi><bdo></bdo></bdi>",
    ] {
        assert_eq!(height(content), 0.0, "{content}");
    }
    let big = "style='font-size:100px;line-height:200px'";
    for content in ["a<bdi></bdi>b", "a<bdi><br></bdi>b", "<bdi>a<br></bdi>b"] {
        let content = content.replace("<bdi>", &format!("<bdi {big}>"));
        let plain = content.replace("bdi", "span");
        assert_eq!(height(&content), height(&plain), "{content}");
    }

    // Lines wrap between the spaces on both sides of the controls
    for content in [
        "a <bdi>  b</bdi>",
        "a <bdi style='padding-left:1px'>  b</bdi>",
    ] {
        let wrapped = |content: &str| {
            let style = "width:2ch;white-space:break-spaces";
            height(&format!("<div style='{style}'>{content}</div>"))
        };
        assert_eq!(wrapped(content), 120.0, "{content}");
    }

    let capitalize =
        "<main style='text-transform:capitalize'>ab<bdi>cd</bdi>ef <bdi>gh</bdi></main>";
    assert_eq!(order(&load(&format!("{STYLE}{capitalize}"))), "Abcdef_Gh");

    // Only embeddings add characters
    let none = "<p>a <span dir=ltr style='unicode-bidi:normal'>b</span></p><ul><li>c</ul>";
    with_layouts(&load(&format!("{STYLE}<main>{none}</main>")), |text| {
        assert!(!text.text.contains('\u{fffc}'));
    });
}

/// Chrome selects this between the points, in letters from the left or the right end of the text
#[test]
fn dragging_selects_up_to_the_side_of_a_letter() {
    let cases = [
        ("ltr", "<bdo dir=rtl>abc</bdo>", ["c", "bc", "a", "ab"]),
        ("ltr", "x<bdo dir=rtl>abc</bdo>y", ["x", "xab", "y", "bcy"]),
        ("rtl", "<bdo dir=ltr>abc</bdo>", ["a", "ab", "c", "bc"]),
        ("ltr", "<bdi dir=ltr>abc</bdi>", ["a", "ab", "c", "bc"]),
    ];
    for (direction, content, expected) in cases {
        let html = format!("{STYLE}<main dir={direction}>{content}</main>");
        let mut harness = load(&html);
        let id = harness.node("bdo, bdi");
        let rect = harness.base().get_client_bounding_rect(id).unwrap();
        let letter = rect.width / 3.0;
        let side = if content.starts_with('x') {
            letter
        } else {
            0.0
        };
        let (left, right) = (rect.x - side, rect.x + rect.width + side);
        let drags = [
            (left + 0.01, left + letter * 0.8),
            (left + 0.01, left + letter * 1.8),
            (right - 0.01, right - letter * 0.8),
            (right - 0.01, right - letter * 1.8),
        ];
        let selected = drags.map(|(from, to)| {
            harness.drag((from as f32, 20.0), (to as f32, 20.0), 2);
            harness.base().get_selected_text().unwrap_or_default()
        });
        assert_eq!(selected, expected, "{content}");
    }
}

#[test]
fn controls_are_not_selected_or_hit() {
    let mut harness = load(&format!(
        "{STYLE}<main style='font-size:20px'><bdo id=o dir=rtl>abc</bdo> <bdi id=i>def</bdi> ghi</main>"
    ));
    let (o, i) = (harness.node("#o"), harness.node("#i"));
    for id in [o, i] {
        let rect = harness.base().get_client_bounding_rect(id).unwrap();
        for x in [rect.x, rect.x + rect.width / 2.0, rect.x + rect.width - 0.5] {
            let hit = harness.base().hit(x as f32, 20.0).unwrap();
            assert!(hit.is_text, "{x}");
        }
    }
    assert_eq!(harness.base().hit(0.0, 20.0).unwrap().node_id, o);

    let root = harness.node("main");
    let len = text_len(&harness);
    harness.base_mut().set_text_selection(root, 0, root, len);
    let selected = harness.base().get_selected_text();
    assert_eq!(selected.as_deref(), Some("abc def ghi"));
}

fn text_len(harness: &Harness) -> usize {
    let mut len = 0;
    with_layouts(harness, |text| len = text.text.len());
    len
}
