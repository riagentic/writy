//! Malformed, hostile and unusual input: nothing panics, nothing is lost, nothing runs.
use std::collections::HashMap;
use std::io::Write;
use xcore::ast::Node;
use xcore::imp::{MAX_DEPTH, cap_depth, safe_link, safe_media};
use xcore::sheet::{Sheet, collect, evaluate, format_grid, parse_grid};
use xcore::{docx, htmlin, md, odt, parse::parse, pdf, write::write};

fn zip(files: &[(&str, &str)]) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
    for (n, c) in files {
        z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(c.as_bytes()).unwrap();
    }
    z.finish().unwrap().into_inner()
}
fn docx_zip(body: &str, extra: &[(&str, &str)]) -> Vec<u8> {
    let d = format!("<w:document><w:body>{body}</w:body></w:document>");
    zip(&[&[("word/document.xml", d.as_str())], extra].concat())
}
fn docx_dj(body: &str, extra: &[(&str, &str)]) -> String {
    write(&docx::import(&docx_zip(body, extra)).unwrap().doc)
}
fn odt_dj(body: &str) -> String {
    let d = format!("<office:document-content><office:body><office:text>{body}</office:text></office:body></office:document-content>");
    write(&odt::import(&zip(&[("content.xml", &d)])).unwrap().doc)
}
fn html(h: &str) -> String {
    write(&htmlin::import(h).doc)
}
fn wp(t: &str) -> String {
    format!("<w:p><w:r><w:t>{t}</w:t></w:r></w:p>")
}
fn li(lvl: u64, t: &str) -> String {
    format!("<w:p><w:pPr><w:numPr><w:ilvl w:val=\"{lvl}\"/><w:numId w:val=\"1\"/></w:numPr></w:pPr><w:r><w:t>{t}</w:t></w:r></w:p>")
}
const NUMBERING: (&str, &str) = (
    "word/numbering.xml",
    "<w:numbering><w:abstractNum w:abstractNumId=\"0\"><w:lvl><w:numFmt w:val=\"decimal\"/></w:lvl><w:lvl><w:numFmt w:val=\"decimal\"/></w:lvl></w:abstractNum><w:num w:numId=\"1\"><w:abstractNumId w:val=\"0\"/></w:num></w:numbering>",
);
fn sheet(id: &str, rows: &[&[&str]]) -> Sheet {
    Sheet { id: id.into(), rows: rows.iter().map(|r| r.iter().map(|c| c.to_string()).collect()).collect(), ..Default::default() }
}
fn depth(n: &Node) -> usize {
    1 + n.kids().iter().map(depth).max().unwrap_or(0)
}
/// The tree survives the trip to the editor and back.
fn json_ok(n: &Node) {
    serde_json::from_str::<Node>(&serde_json::to_string(n).unwrap()).unwrap();
}

// ── HTML ──

#[test]
fn html_ampersand_before_wide_characters() {
    assert_eq!(html("<p>Tom & Jerry is — nice</p>"), "Tom & Jerry is — nice\n");
    assert_eq!(html("<p>研究&開発部門です &eacute &amp; &#x41;</p>"), "研究&開発部門です &eacute & A\n");
}

#[test]
fn html_omitted_end_tags() {
    assert_eq!(html("<p>One<p>Two<p><b>Three<p>Four"), "One\n\nTwo\n\n*Three*\n\n*Four*\n");
    assert_eq!(html("<ul><li>a<li>b<ul><li>c</ul><li>d</ul>e"), "- a\n\n- b\n\n  - c\n\n- d\n\ne\n");
    assert_eq!(html("<table><tr><td>a<td>b<tr><td>c<td>d</table>"), html("<table><tr><td>a</td><td>b</td></tr><tr><td>c</td><td>d</td></tr></table>"));
    assert_eq!(html("<table><tr><td>a</td><tr><td>c</td></table>x"), "| a   |\n| c   |\n\nx\n");
    assert_eq!(html("<body><p>a</body></html><p>b"), "a\n\nb\n");
    assert_eq!(html("<div><P>x</div></b></p>y"), "x\n\ny\n");
}

#[test]
fn html_keeps_everything() {
    assert_eq!(html("<ul><li>a</li><ul><li>b</li></ul></ul>"), "- a\n\n  - b\n");
    assert_eq!(html("<dl><div><dt>T</dt><dd>D</dd></div></dl>"), html("<dl><dt>T</dt><dd>D</dd></dl>"));
    assert_eq!(html("<pre>a<br>b &lt; c</pre>"), "```\na\nb < c\n```\n");
    assert_eq!(html("<p>a < b and 1 <2"), "a < b and 1 \\<2\n");
    assert_eq!(html("<p title=it's>x</p><p title='a>b'>y</p>"), "x\n\ny\n");
    assert_eq!(html("a<!-->b<!-- c -->d<script>if (a<b) '<p>no'</script>e<style>p{}</STYLE>f"), "abdef\n");
    let gdocs = html("<b style=\"font-weight:normal\"><p>One <b>two</b></p><table><tr><td>A</td></tr></table><p><img src='x.png'></p></b>");
    assert_eq!(gdocs, "One *two*\n\n| A   |\n\n![](x.png)\n");
    assert_eq!(html("<a href='u'><div><img src='p.png'>hi<script>evil()</script></div></a>"), "[![](p.png)hi](u)\n");
    assert_eq!(html("<center><p>a</p><table><tr><td>A</td></tr></table></center>"), "{align=center}\na\n\n| A   |\n");
}

#[test]
fn html_urls_and_data() {
    for bad in ["javascript:alert(1)", " JaVa\tscript:x", "vbscript:x", "data:text/html,x"] {
        assert_eq!(html(&format!("<a href=\"{bad}\">x</a>")), "x\n", "{bad}");
        assert!(!safe_link(bad) && !safe_media(bad), "{bad}");
    }
    for ok in ["https://a.b/c:d", "mailto:a@b.c", "tel:1", "file:///x", "#a:b", "a/b:c", "?x=a:b", "C:\\x.png", "", "Screenshot 2026-01-01 12:30:45.png"] {
        assert!(safe_link(ok), "{ok}");
    }
    assert!(safe_media("Screenshot 2026-01-01 12:30:45.png"));
    assert!(safe_media("data:image/png;base64,AAAA") && safe_media("pic.png") && !safe_media("data:text/html;base64,AAAA"));
    let r = htmlin::import("<img alt=A src='data:text/html;base64,PHN2Zz4='><img src='data:image/png\"x;base64,AA=='><img src='data:image/png;base64,AA=='>");
    assert_eq!(r.atts.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["image1.png"]);
    assert!(write(&r.doc).starts_with('A'));
}

#[test]
fn html_deep_and_large() {
    assert_eq!(html(&("<div>".repeat(50_000) + "x" + &"</div>".repeat(50_000) + "y")), "x\n\ny\n");
    let r = htmlin::import(&("<blockquote>".repeat(5000) + "x"));
    assert!(depth(&r.doc) <= MAX_DEPTH + 5 && r.doc.text() == "x");
    json_ok(&r.doc);
    assert_eq!(htmlin::import(&"<p>abc".repeat(20_000)).doc.kids().len(), 20_000);
    assert_eq!(htmlin::import(&"<p><b>a".repeat(5000)).doc.kids().len(), 5000);
    html(&"<a".repeat(200_000));
    html(&"<a x=\"".repeat(20_000));
}

// ── depth ──

#[test]
fn markdown_depth() {
    for src in
        [">".repeat(50_000) + " x", "- ".repeat(2000) + "x", "![".repeat(2000) + "x" + &"](a)".repeat(2000), "*a _b ".repeat(500) + "x" + &"_ *".repeat(500)]
    {
        let d = md::import(&src);
        assert!(depth(&d) <= MAX_DEPTH + 6, "{}", depth(&d));
        assert!(d.text().contains('x'));
        json_ok(&d);
        write(&d);
    }
    let table = "> ".repeat(80) + "| a |\n" + &"> ".repeat(80) + "|---|\n" + &"> ".repeat(80) + "| ![p](q.png) |\n";
    let d = md::import(&table);
    json_ok(&d);
    assert!(write(&d).contains("![p](q.png)"));
}

#[test]
fn markdown_urls() {
    assert_eq!(write(&md::import("[x](javascript:a) ![alt](data:text/html,x) [y](https://e.x)")), "x alt [y](https://e.x)\n");
}

#[test]
fn cap_depth_keeps_content() {
    let mut n = Node::para(vec![Node::str("x")]);
    for _ in 0..60 {
        n = Node::List { a: Default::default(), marker: "-".into(), start: 1, task: false, tight: true, c: vec![Node::Item { checked: None, c: vec![n] }] };
    }
    let d = cap_depth(Node::Doc { a: Default::default(), c: vec![n] });
    assert!(depth(&d) <= MAX_DEPTH + 3 && d.text() == "x");
    json_ok(&d);
}

#[test]
fn xml_depth_is_an_error() {
    let deep = "<w:sdt><w:sdtContent>".repeat(20_000) + &wp("x") + &"</w:sdtContent></w:sdt>".repeat(20_000);
    assert!(docx::import(&docx_zip(&deep, &[])).unwrap_err().contains("nested too deeply"));
    assert!(pdf::import(&"<b>".repeat(50_000), &HashMap::new()).is_err());
    assert_eq!(docx_dj(&(li(0, "a") + &li(1_000_000, "b")), &[NUMBERING]), "1. a\n\n   - b\n");
}

#[test]
fn zip_bomb() {
    let b = zip(&[("a", &"x".repeat(3000)), ("b", &"y".repeat(3000))]);
    assert!(docx::zip_files(&b, 5999).unwrap_err().contains("unpacks to more"));
    assert_eq!(docx::zip_files(&b, 6000).unwrap().len(), 2);
}

// ── DOCX, ODT ──

#[test]
fn docx_text_boxes_and_content_controls() {
    let tx = "<w:txbxContent><w:p><w:r><w:t>BOX</w:t></w:r></w:p></w:txbxContent>";
    let choice = format!("<mc:Choice><w:drawing><wp:anchor>{tx}</wp:anchor></w:drawing></mc:Choice>");
    let fallback = format!("<mc:Fallback><w:pict><v:textbox>{tx}</v:textbox></w:pict></mc:Fallback>");
    for alt in [format!("{choice}{fallback}"), format!("<mc:Choice><w:drawing/></mc:Choice>{fallback}")] {
        let dj = docx_dj(&format!("<w:p><w:r><w:t>a</w:t></w:r><w:r><mc:AlternateContent>{alt}</mc:AlternateContent></w:r></w:p>"), &[]);
        assert_eq!(dj.matches("BOX").count(), 1, "{dj}");
        assert!(dj.contains("textbox"));
    }
    let c = |t: &str| format!("<w:tc>{}</w:tc>", wp(t));
    let t = format!(
        "<w:tbl><w:tr>{}<w:sdt><w:sdtContent>{}</w:sdtContent></w:sdt></w:tr><w:sdt><w:sdtContent><w:tr>{}{}</w:tr></w:sdtContent></w:sdt></w:tbl>",
        c("A"),
        c("B"),
        c("C"),
        c("D")
    );
    assert_eq!(docx_dj(&t, &[]), "| A   | B   |\n| C   | D   |\n");
}

#[test]
fn docx_numbering_goes_on() {
    let dj = docx_dj(&(li(0, "one") + &li(0, "two") + &li(1, "sub") + &wp("between") + &li(0, "three") + &li(1, "sub")), &[NUMBERING]);
    assert!(dj.contains("2. two\n\n   1. sub") && dj.contains("between\n\n3. three\n\n   1. sub"), "{dj}");
}

#[test]
fn odt_comments() {
    let note = |name: &str| format!("<office:annotation office:name=\"{name}\"><text:p>note</text:p></office:annotation>");
    assert_eq!(odt_dj(&format!("<text:p>a{}b</text:p><text:p>c</text:p>", note("1"))), "[a]{comment=note}b\n\nc\n");
    assert_eq!(odt_dj(&format!("<text:p>{}b<text:span>c</text:span></text:p>", note("1"))), "[b]{comment=note}c\n");
    let end = "<office:annotation-end office:name=\"1\"/>";
    assert_eq!(odt_dj(&format!("<text:p>a{}b</text:p><text:p>c{end}d</text:p>", note("1"))), "a[b]{comment=note}\n\n[c]{comment=note}d\n");
}

#[test]
fn odt_frames_indexes_spaces() {
    let dj = odt_dj(
        "<draw:frame><draw:text-box><text:p>FRAME</text:p></draw:text-box></draw:frame><text:p>x</text:p><text:bibliography><text:index-body><text:index-title><text:p>Refs</text:p></text:index-title><text:p>BIB</text:p></text:index-body></text:bibliography>",
    );
    for want in ["FRAME", "Refs", "BIB"] {
        assert!(dj.contains(want), "{want} in {dj}");
    }
    assert!(odt_dj("<text:p>a<text:s text:c=\"18446744073709551615\"/>b</text:p>").len() < 2000);
}

// ── sheets ──

#[test]
fn grid_roundtrip() {
    for rows in [
        vec![vec!["Name", "Qty"], vec!["-", "-"], vec!["x", "1"]],
        vec![vec!["---"], vec!["--"], vec![":-:"], vec!["-"]],
        vec![vec!["a", "b"], vec!["---", ":---:"], vec!["", "-"]],
        vec![vec!["a\nb", "c"], vec!["C:\\new", "d\\|e"]],
    ] {
        let rows: Vec<Vec<String>> = rows.iter().map(|r| r.iter().map(|c| c.to_string()).collect()).collect();
        for head in [0, 1] {
            let g = format_grid(&rows, head);
            assert_eq!(parse_grid(&g), (rows.clone(), head), "{g}");
        }
    }
    // separators as people write them; dash rows of older files
    for sep in ["|---|---|", "| --- | :---: |", "|-|-|", "|:--|--:|"] {
        assert_eq!(parse_grid(&format!("| a | b |\n{sep}\n| 1 | 2 |\n")).1, 1, "{sep}");
    }
    assert_eq!(parse_grid("| a | b |\n|---|---|\n| - | - |\n").0.len(), 2);
    let mut rows = vec![vec!["x".to_string()]; 5000];
    rows[0][0] = "y".repeat(20_000);
    let g = format_grid(&rows, 1);
    assert!(g.len() < 1 << 20);
    assert_eq!(parse_grid(&g), (rows, 1));
}

#[test]
fn sheet_ids() {
    for bad in ["a", "Q1/Q2", "", "this name is longer than thirty-one characters"] {
        let r = evaluate(&[sheet("A", &[&["1"]]), sheet(bad, &[&["2"]]), sheet("C", &[&["3"]]), sheet("D", &[&["=C!A1+A!A1"]])]);
        assert_eq!(r.values["D"][0][0], "4", "{bad:?}");
        assert_eq!(r.values[bad][0][0], "2", "{bad:?}");
    }
    let d = parse("{#Sheet2}\n``` =sheet\n| 1 |\n```\n\n``` =sheet\n| 2 |\n```\n\n{#C}\n``` =sheet\n| =Sheet2!A1 |\n```\n");
    let s = collect(&d);
    assert_eq!(s.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["Sheet2", "Sheet3", "C"]);
    assert_eq!(evaluate(&s).values["C"][0][0], "1");
}

#[test]
fn formula_limits() {
    let nest = |n: usize| format!("={}1{}", "(".repeat(n), ")".repeat(n));
    let sum = format!("=1{}", "+1".repeat(1000));
    let signs = format!("={}1", "- ".repeat(700));
    let text = format!("=LEN(\"{}\")", "(".repeat(100));
    let r = evaluate(&[sheet("S", &[&[&nest(60), &nest(10_000), &sum, &signs, &text, "=1--1"]])]);
    assert_eq!(r.values["S"][0], ["1", "#ERROR!", "#ERROR!", "#ERROR!", "100", "2"]);
}

#[test]
fn hand_written_separators_and_long_sums() {
    for sep in ["| - | - |", "| -- | -- |", "|---| |"] {
        assert_eq!(parse_grid(&format!("| a | b |\n{sep}\n| 1 | 2 |\n")).1, 1, "{sep}");
    }
    let rows = vec![vec!["a".to_string(), "b".into()], vec!["-".into(), "-".into()]];
    for head in [0, 1] {
        assert_eq!(parse_grid(&format_grid(&rows, head)), (rows.clone(), head));
    }
    let sum = format!("={}", vec!["A1"; 500].join("+"));
    let run = move || evaluate(&[sheet("S", &[&["5", &sum]])]).values["S"][0][1].clone();
    let v = std::thread::Builder::new().stack_size(64 << 20).spawn(run).unwrap().join(); // unoptimized frames are big
    assert_eq!(v.unwrap(), "2500");
}

#[test]
fn an_xml_part_has_a_size_limit() {
    let big = "<a/>".repeat(xcore::imp::MAX_XML / 4 + 1);
    assert!(docx::import(&docx_zip(&big, &[])).unwrap_err().contains("larger than 64 MB"));
}

#[test]
fn html_character_names_and_breaks_in_cells() {
    assert_eq!(html("<p>caf&eacute; &rarr; stra&szlig;e &#150; &#x92; &check; &CounterClockwiseContourIntegral; &nope;</p>"), "café → straße – ’ ✓ ∳ &nope;\n");
    let t = html("<table><tr><td><b>a<br>b</b></td></tr></table>");
    assert!(t.contains("*a\\\n"), "{t}");
}

fn odt_auto(auto: &str, body: &str) -> String {
    let d = format!(
        "<office:document-content><office:automatic-styles>{auto}</office:automatic-styles><office:body><office:text>{body}</office:text></office:body></office:document-content>"
    );
    write(&odt::import(&zip(&[("content.xml", &d)])).unwrap().doc)
}

#[test]
fn odt_numbering_goes_on() {
    let style = "<text:list-style style:name=\"L\"><text:list-level-style-number text:level=\"1\" style:num-format=\"1\"/></text:list-style>";
    let list = |a: &str, items: &str| format!("<text:list text:style-name=\"L\" {a}>{items}</text:list>");
    let item = |a: &str, t: &str| format!("<text:list-item {a}><text:p>{t}</text:p></text:list-item>");
    let text = "<text:p>x</text:p>";
    let body = [
        list("xml:id=\"a\"", &(item("", "one") + &item("", "two"))),
        text.into(),
        list("text:continue-numbering=\"true\"", &item("", "three")),
        text.into(),
        list("", &item("", "one")),
        text.into(),
        list("text:continue-list=\"a\"", &(item("", "three") + &item("text:start-value=\"9\"", "nine"))),
    ];
    assert_eq!(odt_auto(style, &body.concat()), "1. one\n2. two\n\nx\n\n3. three\n\nx\n\n1. one\n\nx\n\n3. three\n\n{% %}\n9. nine\n");
}

#[test]
fn odt_changes_and_numbered_paragraphs() {
    let info = "<office:change-info><dc:creator>Ana</dc:creator><dc:date>2026-01-02T03:04:05</dc:date></office:change-info>";
    let body = format!(
        "<text:tracked-changes><text:changed-region text:id=\"c1\"><text:deletion>{info}<text:p>GONE</text:p><text:p>too</text:p></text:deletion></text:changed-region><text:changed-region text:id=\"c2\"><text:insertion>{info}</text:insertion></text:changed-region></text:tracked-changes>\
         <text:p>a<text:change text:change-id=\"c1\"/>b<text:change-start text:change-id=\"c2\"/>NEW</text:p><text:p>more<text:change-end text:change-id=\"c2\"/> old</text:p>\
         <text:numbered-paragraph><text:p>numbered</text:p></text:numbered-paragraph>"
    );
    assert_eq!(odt_dj(&body), "a{-GONE too-}{at=2026-01-02 by=Ana}b{+NEW+}{at=2026-01-02 by=Ana}\n\n{+more+}{at=2026-01-02 by=Ana} old\n\nnumbered\n");
}
