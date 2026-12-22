//! Export to Word: what is written is read back the same by the importer, and what Word has no form for stays as text.
use base64::Engine;
use std::io::Read;
use xcore::{ast::Node, docx, docxout, html::Att, imp, parse::parse, write::write};

/// 40 × 20 pixels, as far as the header goes.
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x28\0\0\0\x14\x08\x02\0\0\0";

fn atts() -> Vec<Att> {
    [("dot.png", "image/png", PNG), ("talk.mp4", "video/mp4", b"x")]
        .map(|(n, m, b)| Att { name: n.into(), mime: m.into(), b64: base64::engine::general_purpose::STANDARD.encode(b) })
        .into()
}
fn export(src: &str) -> Vec<u8> {
    docxout::export(parse(src), &atts()).unwrap()
}
/// Djot → Word → Djot, without the settings.
fn back(src: &str) -> String {
    let out = write(&docx::import(&export(src)).unwrap().doc);
    out.split_once("\n```\n\n").map_or(out.clone(), |x| x.1.to_string())
}
fn part(bytes: &[u8], name: &str) -> String {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut s = String::new();
    z.by_name(name).unwrap().read_to_string(&mut s).unwrap();
    s
}

#[test]
fn comes_back_the_same() {
    let same = [
        "Plain *bold*, _italic_, {+under+}, {-gone-}, {=mark=}, H~2~O, x^2^, `code`.\n",
        "A [red]{color=\"#c0392b\"} [big]{size=20pt}\\\n[word]{font=Arial} [here]{bg=\"#ffeeaa\"}\\\nnext\tline\n",
        "# One\n\n## Two\n\n###### Six\n",
        "{.title}\nBig\n\n{.subtitle}\nSmall\n",
        "{align=center}\na\n\n{align=justify}\nb\n\n{after=0pt before=12pt}\nc\n\n{bg=\"#eeeeff\" first=5mm indent=10mm spacing=\"1.5\"}\nd\n",
        "{dir=rtl}\nשלום (עולם).\n\n{align=left dir=rtl}\nא\n\n{align=center dir=rtl}\nב\n",
        "- a\n- b\n\nx\n\n3. c\n4. d\n\n{% %}\n1. e\n",
        "- a\n\n  1. b\n\n  2. c\n\n     - d\n\n- e\n",
        "- [x] done\n- [ ] open\n\n- plain\n",
        "A. a\nB. b\n\ni. c\nii. d\n",
        "> quote\n>\n> more\n",
        "```\nlet x = 1;\n\n  y\n```\n",
        "| a   | b   |\n|-----|----:|\n| 1   | 2   |\n",
        "{head=1 widths=\"30%,70%\"}\n::: table\n- - A\n  - B\n- - []{colspan=2} *c*\n- - []{rowspan=2} d\n  - []{align=right bg=\"#eeeeff\"} e\n- - f\n\n    g\n:::\n",
        "[link](https://a.b/c?d=e&f) and [there](#there)\n\n{#there}\n# There\n",
        "![A dot](#att:image1.png){width=20mm}\n![](#att:image1.png){float=left width=10mm}\n",
        "x[^1] y[^2]\n\n[^1]: one\n\n[^2]: two [l](https://n.e)\n\n  - list\n",
        "a [b]{at=2026-10-20 by=Ana comment=Check} c\n",
        "{+new+}{at=2026-10-20 by=Ana} {-old-}{by=Bo} [{-link-}{by=Bo}](u) z\n",
        "a\n\n{.page-break}\n* * *\n\nb\n\n* * *\n\nc\n",
        "{depth=2}\n::: toc\n:::\n\n# T\n",
        "a\n\n\u{a0}\n\nb\n",
    ];
    for src in same {
        assert_eq!(back(&src.replace("image1.png", "dot.png")), src);
    }
}

#[test]
fn page_setup_and_headers() {
    for meta in [
        "title: A & B\nauthor: Ana\npage: Letter\norientation: landscape\nmargin: 10mm 20mm 30mm 40mm\nheader: {title} | mid | {page} / {pages}\nfooter: Page {page}\n",
        "title: T\npage: A4\nmargin: 20mm 20mm 20mm 20mm\nheader: left | {page}\nfooter: | x |\n",
        "title: T\npage: A5\nmargin: 20mm 20mm 20mm 20mm\nheader: left |\n",
    ] {
        let src = format!("``` =meta\n{meta}```\n\nx\n");
        assert_eq!(write(&docx::import(&export(&src)).unwrap().doc), src);
    }
}

#[test]
fn sheets_and_charts_are_tables_of_values() {
    let sheet = "{#S cells=\"B:bg=#fff3a3;A2:b fg=#c00000\" fmt=\"B:0.00\"}\n``` =sheet\n| a | b |\n|---|---|\n| x | =1+1 |\n```\n\nNow [0]{calc=\"S!B2\"}.\n";
    let out = back(sheet);
    assert!(out.contains("[*x*]{color=\"#c00000\"}") && out.contains("[]{align=right bg=\"#fff3a3\"} 2.00") && out.contains("Now 2.00."), "{out}");
    let out = back(&format!("{sheet}\n{{data=\"S!A1:B2\" title=\"My chart\" type=pie}}\n::: chart\n:::\n"));
    assert!(out.contains("My chart") && out.matches("2.00").count() == 3, "{out}");
}

#[test]
fn slides_have_pages_of_their_own() {
    let out = back("::: slide\n# A\n:::\n\n::: notes\nsay\n:::\n\n::: slide\n# B\n:::\n\nafter\n");
    let pages: Vec<&str> = out.split("{.page-break}\n* * *\n\n").collect();
    assert!(pages.len() == 3 && pages[0].contains("say") && pages[1] == "# B\n\n" && pages[2] == "after\n", "{out}");
}

#[test]
fn formulas_can_be_read() {
    let out = back("$`\\frac{a+b}{2} \\leq \\sqrt[3]{x^{2}} \\cdot \\alpha_1` and $$`\\sum_{i=1}^{n} \\text{if } \\left( x \\right)`\n");
    for want in ["(a+b)/2 ≤ \\^3√(x\\^2) · α\\_1", "∑\\_(i=1)\\^n if"] {
        assert!(out.contains(want), "{want} in {out}");
    }
}

const ALL: &str = r##"{.lead #top}
W01 [W02]{.x} :rocket: `W03`{=html} `W04`{=typst} ![W05](#att:talk.mp4) ![W06](https://a.b/c.png) ![W07](#att:none.png) [W08](javascript:x) [W38](#nowhere) [W39](#att:talk.mp4)

: W09

  W10

: W11

``` =html
<h2>W12</h2><table><tr><td>W13</td></tr></table><p>W14<img alt=W15 src="data:image/png;base64,AAAA"></p>
```

``` =typst
W16
```

{kind=rect x=1mm}
::: shape
W17
:::

::: textbox
W18
:::

::: figure
![W19](#att:dot.png)

W20
:::

::: warning
W21

::: inner
- W22

  ```
  W23
  ```

  | W24 |
:::
:::

| W25 |

^ W26

::: table
- - W27

    W28
:::

{data="No!A1:B2" title="W29"}
::: chart
:::

W30[^a] W31[^a] W32[^none]

::: notes
W33
:::

[^a]: W34 [W35]{comment=W36}[^b]

[^b]: W37
"##;

#[test]
fn nothing_is_left_out() {
    let bytes = export(ALL);
    let text = part(&bytes, "word/document.xml") + &part(&bytes, "word/footnotes.xml") + &part(&bytes, "word/comments.xml");
    for i in 1..=39 {
        assert!(text.contains(&format!("W{i:02}")), "W{i:02}");
    }
    assert!(text.contains('🚀') && text.contains("[talk.mp4]"));
    let wide = format!("|{}\n", (1..=80).map(|i| format!(" c{i} |")).collect::<String>());
    assert!(back(&wide).contains("c79\tc80"), "more columns than Word takes");
}

/// Every part is XML, and every name in it leads somewhere.
#[test]
fn the_package_is_sound() {
    let odd = "{#a-b}\n# \u{1}Tom & <Jerry> \"x\"\n\n[k](#a-b) [l](u\"v&w) [c]{by=\"<A&B>\" comment=\"\u{2}<c>\" at=soon}[^1]\n\n::: toc\n:::\n\n[^1]: n\n";
    for src in [ALL, odd, "", "::: table\n:::\n", include_str!("../../examples/showcase.dj")] {
        let bytes = export(src);
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes.as_slice())).unwrap();
        let names: Vec<String> = z.file_names().map(String::from).collect();
        for n in names.iter().filter(|n| n.ends_with(".xml") || n.ends_with(".rels")) {
            let mut s = String::new();
            z.by_name(n).unwrap().read_to_string(&mut s).unwrap();
            assert!(imp::xml(&s).is_ok() && !s.contains('\u{1}') && !s.contains('\u{2}'), "{n}");
        }
        let doc = part(&bytes, "word/document.xml") + &part(&bytes, "word/footnotes.xml");
        let rels = part(&bytes, "word/_rels/document.xml.rels");
        for (from, to) in [("r:id=\"", "Id=\""), ("r:embed=\"", "Id=\"")] {
            for id in doc.split(from).skip(1).filter_map(|x| x.split('"').next()) {
                assert!(rels.contains(&format!("{to}{id}\"")), "{id}");
            }
        }
        for t in rels.split("Target=\"").skip(1).filter(|x| !x.contains("External") || x.find("/>") < x.find("External")).filter_map(|x| x.split('"').next()) {
            assert!(names.contains(&format!("word/{t}")), "{t}");
        }
        for a in doc.split("w:anchor=\"").skip(1).filter_map(|x| x.split('"').next()) {
            assert!(doc.contains(&format!("w:name=\"{a}\"")), "{a} {src}");
        }
    }
}

#[test]
fn pictures_have_their_size() {
    let doc = |src: &str| part(&export(src), "word/document.xml");
    assert!(doc("![](#att:dot.png)").contains("<wp:extent cx=\"381000\" cy=\"190500\"/>"), "40 × 20 px");
    assert!(doc("![](#att:dot.png){width=20mm}").contains("<wp:extent cx=\"720000\" cy=\"360000\"/>"));
    assert!(doc("![](#att:dot.png){width=\"200%\"}").contains("<wp:extent cx=\"6120000\" cy=\"3060000\"/>"), "no wider than the text");
}

#[test]
fn deep_and_long_documents() {
    export(&format!("{}x", "> ".repeat(300)));
    export(&format!("$`{}x`", "\\frac{".repeat(3000)));
    let t = std::time::Instant::now();
    export(&"para *b* [l](u)\n\n# H\n\n".repeat(3000));
    assert!(t.elapsed().as_secs() < 10, "{:?}", t.elapsed());
    let spans = "::: table\n- - []{colspan=999999 rowspan=999999} a\n- - b\n:::\n";
    assert!(matches!(docx::import(&export(spans)).unwrap().doc, Node::Doc { .. }));
}
