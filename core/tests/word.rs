//! Word documents as people make them: numbering that starts over, styles, notes with links, breaks, headers, comments, symbols.
use std::io::Write;
use xcore::{docx, htmlin, odt, write::write};

fn zip(files: &[(&str, &str)]) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
    for (n, c) in files {
        z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(c.as_bytes()).unwrap();
    }
    z.finish().unwrap().into_inner()
}
fn dj(body: &str, extra: &[(&str, &str)]) -> String {
    let d = format!("<w:document><w:body>{body}</w:body></w:document>");
    write(&docx::import(&zip(&[&[("word/document.xml", d.as_str())], extra].concat())).unwrap().doc)
}
fn r(t: &str) -> String {
    format!("<w:r><w:t>{t}</w:t></w:r>")
}
fn p(ppr: &str, runs: &str) -> String {
    format!("<w:p><w:pPr>{ppr}</w:pPr>{runs}</w:p>")
}
fn styled(id: &str, runs: &str) -> String {
    p(&format!("<w:pStyle w:val=\"{id}\"/>"), runs)
}
fn field(instr: &str, result: &str) -> String {
    let c = |t: &str| format!("<w:r><w:fldChar w:fldCharType=\"{t}\"/></w:r>");
    format!("{}{instr}{}{}{}", c("begin"), c("separate"), r(result), c("end"))
}
fn instr(t: &str) -> String {
    format!("<w:r><w:instrText>{t}</w:instrText></w:r>")
}
fn rels(list: &[(&str, &str)]) -> String {
    let all: String = list.iter().map(|(id, to)| format!("<Relationship Id=\"{id}\" Type=\"x/y\" Target=\"{to}\"/>")).collect();
    format!("<Relationships>{all}</Relationships>")
}
const BREAK: &str = "<w:r><w:br w:type=\"page\"/></w:r>";
const PAGE_BREAK: &str = "{.page-break}\n* * *";

const STYLES: (&str, &str) = (
    "word/styles.xml",
    r#"<w:styles>
<w:docDefaults><w:rPrDefault><w:rPr><w:sz w:val="22"/></w:rPr></w:rPrDefault></w:docDefaults>
<w:style w:type="paragraph" w:default="1" w:styleId="N"><w:name w:val="Normal"/><w:pPr><w:spacing w:after="160" w:line="259"/></w:pPr><w:rPr><w:sz w:val="24"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Base"><w:name w:val="Notice base"/><w:basedOn w:val="N"/><w:pPr><w:jc w:val="center"/><w:ind w:left="720"/></w:pPr><w:rPr><w:b/><w:color w:val="FF0000"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Notice"><w:name w:val="Notice"/><w:basedOn w:val="Base"/><w:pPr><w:spacing w:before="240"/></w:pPr><w:rPr><w:i/></w:rPr></w:style>
<w:style w:type="character" w:styleId="Alert"><w:name w:val="Alert"/><w:rPr><w:color w:val="C00000"/><w:u w:val="single"/></w:rPr></w:style>
<w:style w:type="character" w:styleId="Hyperlink"><w:name w:val="Hyperlink"/><w:rPr><w:color w:val="0563C1"/><w:u w:val="single"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="H1"><w:name w:val="heading 1"/><w:basedOn w:val="N"/><w:pPr><w:pageBreakBefore/><w:outlineLvl w:val="0"/></w:pPr><w:rPr><w:color w:val="2F5496"/><w:sz w:val="32"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="H2"><w:name w:val="heading 2"/><w:basedOn w:val="N"/></w:style>
<w:style w:type="paragraph" w:styleId="TH"><w:name w:val="TOC Heading"/><w:basedOn w:val="H2"/><w:pPr><w:outlineLvl w:val="9"/></w:pPr></w:style>
<w:style w:type="paragraph" w:styleId="T"><w:name w:val="Title"/><w:rPr><w:sz w:val="56"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="S"><w:name w:val="Subtitle"/></w:style>
<w:style w:type="paragraph" w:styleId="Header"><w:name w:val="header"/><w:pPr><w:tabs><w:tab w:val="center" w:pos="4680"/><w:tab w:val="right" w:pos="9360"/></w:tabs></w:pPr></w:style>
</w:styles>"#,
);

#[test]
fn numbering_starts_over_and_goes_on() {
    let over = |n: usize| format!("<w:lvlOverride w:ilvl=\"0\"><w:startOverride w:val=\"{n}\"/></w:lvlOverride>");
    let num = |id: usize, o: &str| format!("<w:num w:numId=\"{id}\"><w:abstractNumId w:val=\"0\"/>{o}</w:num>");
    let xml = format!(
        "<w:numbering><w:abstractNum w:abstractNumId=\"0\"><w:lvl w:ilvl=\"0\"><w:start w:val=\"1\"/><w:numFmt w:val=\"decimal\"/></w:lvl></w:abstractNum>{}{}{}{}</w:numbering>",
        num(1, ""),
        num(2, &over(1)),
        num(3, &over(7)),
        num(4, "")
    );
    let list = |id: usize, t: &str| p(&format!("<w:numPr><w:ilvl w:val=\"0\"/><w:numId w:val=\"{id}\"/></w:numPr>"), &r(t));
    let extra = [("word/numbering.xml", xml.as_str())];
    let out = dj(&[list(1, "a"), list(1, "b"), list(2, "c"), list(2, "d"), p("", &r("x")), list(3, "g"), p("", &r("y")), list(4, "h")].concat(), &extra);
    assert_eq!(out, "1. a\n2. b\n\n{% %}\n1. c\n2. d\n\nx\n\n7. g\n\ny\n\n8. h\n");
}

#[test]
fn notes_have_their_own_links() {
    let body = p("", &(r("x") + "<w:r><w:footnoteReference w:id=\"2\"/></w:r><w:hyperlink r:id=\"rId1\">" + &r("y") + "</w:hyperlink>"));
    let note = format!("<w:footnotes><w:footnote w:id=\"2\"><w:p><w:hyperlink r:id=\"rId1\">{}</w:hyperlink></w:p></w:footnote></w:footnotes>", r("z"));
    let (own, main) = (rels(&[("rId1", "https://note.example")]), rels(&[("rId1", "https://doc.example")]));
    let out = dj(&body, &[("word/_rels/document.xml.rels", &main), ("word/_rels/footnotes.xml.rels", &own), ("word/footnotes.xml", &note)]);
    assert_eq!(out, "x[^2][y](https://doc.example)\n\n[^2]: [z](https://note.example)\n");
}

#[test]
fn page_breaks_stay_where_they_are() {
    let is = |body: String, want: &str| assert_eq!(dj(&body, &[STYLES]), want);
    is(p("", &r("one")) + &styled("H2", &(BREAK.to_string() + &r("Two"))), &format!("one\n\n{PAGE_BREAK}\n\n## Two\n"));
    is(p("", &(r("one") + BREAK + &r("two"))), &format!("one\n\n{PAGE_BREAK}\n\ntwo\n"));
    is(p("", &r("one")) + &p("", BREAK) + &p("", &r("two")), &format!("one\n\n{PAGE_BREAK}\n\ntwo\n"));
    // from a style; not twice at the start of a page
    is(p("", &(r("one") + BREAK)) + &styled("H1", &r("Two")), &format!("one\n\n{PAGE_BREAK}\n\n# Two\n"));
    is(p("", &r("one")) + &styled("H1", &r("Two")), &format!("one\n\n{PAGE_BREAK}\n\n# Two\n"));
    // the break before a section is of the kind the section says
    let sect = |kind: &str| format!("<w:sectPr><w:type w:val=\"{kind}\"/></w:sectPr>");
    let three = |a: &str, b: &str| p(&sect("nextPage"), &r("one")) + &p(&sect(a), "") + &p("", &r("three")) + &sect(b);
    is(three("continuous", "nextPage"), &format!("one\n\n{PAGE_BREAK}\n\nthree\n"));
    is(three("continuous", "continuous"), "one\n\nthree\n");
}

#[test]
fn headers_in_tables_and_controls() {
    let page = |ppr: &str, lead: &str| p(ppr, &(lead.to_string() + &r("Page ") + &field(&(instr(" PA") + &instr("GE ")), "1")));
    let hf = |header: &str, footer: &str| {
        let refs = "<w:sectPr><w:headerReference w:type=\"default\" r:id=\"rId5\"/><w:footerReference w:type=\"default\" r:id=\"rId6\"/></w:sectPr>";
        // the last section goes on with the headers of the first
        let out = dj(
            &(p(refs, &r("x")) + "<w:sectPr><w:type w:val=\"continuous\"/></w:sectPr>"),
            &[
                STYLES,
                ("word/_rels/document.xml.rels", &rels(&[("rId5", "/word/header1.xml"), ("rId6", "footer1.xml")])),
                ("word/header1.xml", &format!("<w:hdr>{header}</w:hdr>")),
                ("word/footer1.xml", &format!("<w:ftr>{footer}</w:ftr>")),
            ],
        );
        out.lines().filter(|l| l.starts_with("header") || l.starts_with("footer")).collect::<Vec<_>>().join("\n")
    };
    let sdt = |c: &str| format!("<w:sdt><w:sdtContent>{c}</w:sdtContent></w:sdt>");
    let (center, right, tab) = ("<w:jc w:val=\"center\"/>", "<w:jc w:val=\"right\"/>", "<w:r><w:tab/></w:r>");
    let table = format!("<w:tbl><w:tr><w:tc>{}</w:tc><w:tc>{}</w:tc></w:tr></w:tbl>", p("", &r("ACME")), p("", &r("Draft")));
    assert_eq!(hf(&table, &sdt(&page(center, ""))), "header: ACME | Draft\nfooter: Page {page}");
    assert_eq!(hf(&p("", &r("ACME")), &page(right, "")), "header: ACME |\nfooter: | Page {page}");
    assert_eq!(
        hf(&styled("Header", &(r("A") + tab + &field(&instr("DATE"), "May") + tab + &r("C"))), &page("", tab)),
        "header: A | May | C\nfooter: | Page {page}"
    );
    assert_eq!(hf("", &page("<w:pStyle w:val=\"Header\"/>", tab)), "footer: | Page {page} |");
}

#[test]
fn styles_give_their_formatting() {
    let run = |s: &str| format!("<w:r><w:rPr>{s}</w:rPr><w:t>t</w:t></w:r>");
    let is = |body: String, want: &str| assert_eq!(dj(&body, &[STYLES]), want);
    is(styled("Notice", &r("t")), "{align=center before=12pt indent=\"12.7mm\"}\n[*_t_*]{color=\"#ff0000\"}\n");
    is(styled("Notice", &run("<w:b w:val=\"0\"/><w:color w:val=\"auto\"/>")), "{align=center before=12pt indent=\"12.7mm\"}\n_t_\n");
    is(p("", &run("<w:rStyle w:val=\"Alert\"/>")), "{+[t]{color=\"#c00000\"}+}\n");
    is(p("", &format!("<w:hyperlink w:anchor=\"a\">{}</w:hyperlink>", run("<w:rStyle w:val=\"Hyperlink\"/>"))), "[t](#a)\n");
    // normal text, headings and titles look as the theme says
    is(p("<w:spacing w:after=\"160\"/>", &run("<w:sz w:val=\"24\"/>")), "t\n");
    is(p("<w:spacing w:after=\"0\" w:before=\"60\"/>", &r("t")), "{after=0pt before=3pt}\nt\n");
    is(styled("T", &r("t")) + &styled("S", &r("s")) + &styled("H2", &r("h")), "{.title}\nt\n\n{.subtitle}\ns\n\n## h\n");
    is(styled("TH", &r("Contents")), "Contents\n");
}

#[test]
fn every_comment_is_shown() {
    let note = |id: usize, by: &str, t: &str| format!("<w:comment w:id=\"{id}\" w:author=\"{by}\">{}</w:comment>", p("", &r(t)));
    let xml = format!("<w:comments>{}{}</w:comments>", note(0, "A", "first"), note(1, "B", "reply"));
    let (from, to, at) = (
        |id: usize| format!("<w:commentRangeStart w:id=\"{id}\"/>"),
        |id: usize| format!("<w:commentRangeEnd w:id=\"{id}\"/>"),
        |id: usize| format!("<w:r><w:commentReference w:id=\"{id}\"/></w:r>"),
    );
    let is = |body: String, want: &str| assert_eq!(dj(&body, &[("word/comments.xml", &xml)]), want);
    is(p("", &(r("x") + &at(0))), "[x]{by=A comment=first}\n");
    is(p("", &(at(0) + &r("x"))), "[\u{a0}]{by=A comment=first}x\n");
    is(p("", &(from(0) + &r("x"))) + &p("", &(r("y") + &to(0) + &at(0) + &r("z"))), "[x]{by=A comment=first}\n\n[y]{by=A comment=first}z\n");
    is(from(0) + &p("", &(r("x") + &to(0) + &at(0))), "[x]{by=A comment=first}\n");
    is(p("", &(from(0) + &from(1) + &r("x") + &to(0) + &at(0) + &to(1) + &at(1))), "[x]{by=A comment=\"first — B: reply\"}\n");
}

#[test]
fn links_inside_the_document() {
    let mark = |n: &str| format!("<w:bookmarkStart w:id=\"0\" w:name=\"{n}\"/>");
    let target = p("", &(mark("_GoBack") + &mark("_Ref1") + &r("target")));
    let is = |runs: String, want: &str| assert_eq!(dj(&(p("", &runs) + &target), &[]), want);
    is(format!("<w:hyperlink w:anchor=\"_Ref1\">{}</w:hyperlink>", r("see")), "[see](#_Ref1)\n\n{#_Ref1}\ntarget\n");
    is(field(&instr(" HYPERLINK \\l \"_Ref1\" "), "see"), "[see](#_Ref1)\n\n{#_Ref1}\ntarget\n");
    is(field(&instr(" REF _Ref1 \\h "), "see"), "[see](#_Ref1)\n\n{#_Ref1}\ntarget\n");
    is(field(&(instr(" HYPERLINK ") + &instr("\"https://e.x/\"")), "see"), "[see](https://e.x/)\n\ntarget\n");
    is(field(&instr(" HYPERLINK \"https://e.x/\" \\l \"a\""), "see"), "[see](https://e.x/#a)\n\ntarget\n");
    // a page number inside a link does not end it
    is(
        field(&instr("HYPERLINK \"u\""), "a").replace("</w:t>", &format!("</w:t></w:r>{}<w:r><w:t>b</w:t>", field(&instr("PAGE"), "1"))),
        "[a1b](u)\n\ntarget\n",
    );
}

#[test]
fn symbols_readings_and_hidden_text() {
    let sym = |f: &str, c: &str| format!("<w:r><w:sym w:font=\"{f}\" w:char=\"{c}\"/></w:r>");
    let all = [sym("Wingdings", "F0FC"), sym("Wingdings", "F0E0"), sym("Symbol", "F061"), sym("Symbol", "F0F2"), sym("Arial", "00E9")].concat();
    assert_eq!(dj(&p("", &all), &[]), "✓→α∫é\n");
    let ruby = format!("<w:r><w:ruby><w:rt>{}</w:rt><w:rubyBase>{}</w:rubyBase></w:ruby></w:r>", r("kan"), r("漢"));
    assert_eq!(dj(&p("", &(r("a") + &ruby + &r("b"))), &[]), "a漢(kan)b\n");
    assert_eq!(dj(&p("", &("<w:r><w:rPr><w:vanish/></w:rPr><w:t>secret</w:t></w:r>".to_string() + &r("x"))), &[]), "x\n");
}

#[test]
fn formulas_keep_their_signs() {
    let m = |t: &str| format!("<m:r><m:t>{t}</m:t></m:r>");
    let e = |n: &str, t: &str| format!("<m:{n}>{}</m:{n}>", m(t));
    let power = format!("<m:sSup><m:e><m:d>{}</m:d></m:e>{}</m:sSup>", e("e", "a+b"), e("sup", "2"));
    let sum = format!("<m:nary><m:naryPr><m:chr m:val=\"∑\"/></m:naryPr>{}{}{}</m:nary>", e("sub", "i=1"), e("sup", "n"), e("e", "i"));
    let root = format!("<m:rad>{}{}</m:rad>", e("deg", "3"), e("e", "50%"));
    let matrix = format!("<m:m><m:mr>{}{}</m:mr><m:mr>{}{}</m:mr></m:m>", e("e", "1"), e("e", "0"), e("e", "0"), e("e", "1"));
    let is = |x: &str, want: &str| assert_eq!(dj(&p("", &format!("<m:oMath>{x}</m:oMath>")), &[]), format!("$`{want}`\n"));
    is(&power, "{\\left(a+b\\right)}^{2}");
    is(&sum, "\\sum_{i=1}^{n}{i}");
    is(&root, "\\sqrt[3]{50\\%}");
    is(&matrix, "\\begin{matrix}1 & 0 \\\\ 0 & 1\\end{matrix}");
    for tex in ["{\\left(a+b\\right)}^{2}", "\\sum_{i=1}^{n}{i}", "\\sqrt[3]{50\\%}", "\\begin{matrix}1 & 0 \\\\ 0 & 1\\end{matrix}"] {
        assert!(xcore::html::math(tex, false).starts_with("<math"), "{tex}");
    }
}

#[test]
fn table_rows_that_start_later() {
    let tc = |t: &str| format!("<w:tc>{}</w:tc>", p("", &r(t)));
    let t = format!("<w:tbl><w:tr>{}{}</w:tr><w:tr><w:trPr><w:gridBefore w:val=\"1\"/></w:trPr>{}</w:tr></w:tbl>", tc("A"), tc("B"), tc("under B"));
    assert_eq!(dj(&t, &[]), "| A   | B       |\n|     | under B |\n");
}

#[test]
fn a_document_under_another_name() {
    let doc = format!("<w:document><w:body>{}</w:body></w:document>", p("", &r("x")));
    let root = "<Relationships><Relationship Id=\"a\" Type=\"http://x/officeDocument\" Target=\"/word/document2.xml\"/></Relationships>";
    assert_eq!(write(&docx::import(&zip(&[("_rels/.rels", root), ("word/document2.xml", &doc)])).unwrap().doc), "x\n");
}

#[test]
fn a_table_of_contents_stays_live() {
    let toc = format!(
        "<w:sdt><w:sdtPr><w:docPartObj><w:docPartGallery w:val=\"Table of Contents\"/></w:docPartObj></w:sdtPr><w:sdtContent>{}{}</w:sdtContent></w:sdt>",
        styled("TH", &r("Contents")),
        p("", &field(&instr("TOC \\o \"1-2\" \\h"), "One 1"))
    );
    assert_eq!(dj(&toc, &[STYLES]), "Contents\n\n{depth=2}\n::: toc\n:::\n");
}

#[test]
fn right_to_left_paragraphs() {
    let rtl = |jc: &str| dj(&p(&format!("<w:bidi/><w:jc w:val=\"{jc}\"/>"), &r("שלום.")), &[]);
    assert_eq!((rtl("left"), rtl("right")), ("{dir=rtl}\nשלום.\n".into(), "{align=left dir=rtl}\nשלום.\n".into()));
    let html = |h: &str| write(&htmlin::import(h).doc);
    assert_eq!(html("<p dir=rtl>שלום.</p><p dir=ltr>x</p>"), "{dir=rtl}\nשלום.\n\nx\n");
    assert_eq!(html("<body dir=rtl><h1>א</h1><ul><li><p>ב</ul><div dir=ltr>x</div>"), "{dir=rtl}\n# א\n\n- {dir=rtl}\n  ב\n\nx\n");
    let style = "<style:style style:name=\"P1\" style:family=\"paragraph\"><style:paragraph-properties style:writing-mode=\"rl-tb\" fo:text-align=\"end\"/></style:style>";
    let x = format!(
        "<office:document-content><office:automatic-styles>{style}</office:automatic-styles><office:body><office:text><text:p text:style-name=\"P1\">א</text:p></office:text></office:body></office:document-content>"
    );
    assert_eq!(write(&odt::import(&zip(&[("content.xml", &x)])).unwrap().doc), "{align=left dir=rtl}\nא\n");
}
