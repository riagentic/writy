//! XAST → DOCX (WordprocessingML), the counterpart of `docx`. What Word has no form for is written as text: nothing is left out.
use crate::ast::{Attrs, Node};
use crate::html::{self, Att, slug};
use crate::sheet::{self, CellStyles, Sheet};
use crate::{file, htmlin, imp, theme, write::normalize};
use base64::Engine;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io::Write;

const TWIP_PER_MM: f64 = 1440.0 / 25.4;
const EMU_PER_TWIP: f64 = 635.0;
/// Word refuses tables with more columns.
const MAX_COLS: usize = 63;

/// Character formatting on the way down to a run.
#[derive(Clone, Default)]
struct Fmt {
    bold: bool,
    italic: bool,
    line: bool,
    strike: bool,
    mark: bool,
    sup: bool,
    sub: bool,
    code: bool,
    color: Option<String>,
    bg: Option<String>,
    font: Option<String>,
    size: Option<f64>,  // pt
    ins: Option<Attrs>, // tracked: by / at
    del: Option<Attrs>,
    link: bool, // Word has no links in links
}

/// Where a block stands.
#[derive(Clone, Default)]
struct Env {
    style: Option<&'static str>, // of paragraphs without one of their own
    indent: f64,                 // twips
    num: Option<(usize, usize)>, // list number and level, for the next paragraph
    depth: usize,                // list level of lists in here
    a: Attrs,                    // paragraph attributes of the containers around
    fmt: Fmt,
    foreign: bool, // from raw HTML: its headings and sheets are not in the lists of the document
}

struct Cell {
    colspan: usize,
    rowspan: usize,
    align: String,
    valign: String,
    bg: Option<String>,
    border: bool,
    fmt: Fmt,
    kids: Vec<Node>,
}

struct Out<'a> {
    atts: HashMap<String, &'a Att>,
    sheets: Vec<Sheet>,
    calc: sheet::Result,
    sheet_i: usize,
    heads: Vec<(u8, String, String)>, // level, id, text
    next_head: VecDeque<String>,
    ids: HashSet<String>,
    marks: HashMap<String, String>, // id → bookmark name
    rels: Vec<(&'static str, String)>,
    media: Vec<(String, Vec<u8>)>,    // file name, bytes
    pics: HashMap<String, usize>,     // attachment → its relationship
    lists: Vec<(String, u64, usize)>, // marker, start, level
    comments: Vec<String>,
    defs: BTreeMap<String, Node>,
    notes: Vec<String>, // labels, in reference order
    in_note: bool,
    page_break: bool, // the next paragraph starts a page
    started: bool,    // something is on the pages already
    n: usize,         // last id given to a change, a bookmark or a picture
    base: f64,        // text size, pt
    width: f64,       // of the text, twips
    height: f64,
}

pub fn export(doc: Node, atts: &[Att]) -> Result<Vec<u8>, String> {
    let doc = normalize(file::finalize(doc));
    let mut meta = html::meta(&doc);
    let heads = headings(&doc);
    let title = meta.get("title").cloned().or_else(|| heads.first().map(|h| h.2.clone())).unwrap_or_default();
    meta.insert("title".into(), title);
    let (w, h, m) = theme::geometry(&meta);
    let sheets = sheet::collect(&doc);
    let mut o = Out {
        atts: atts.iter().map(|a| (a.name.clone(), a)).collect(),
        calc: sheet::evaluate(&sheets),
        sheets,
        sheet_i: 0,
        next_head: heads.iter().map(|h| h.1.clone()).collect(),
        ids: ids(&doc).into_iter().chain(heads.iter().map(|h| h.1.clone())).collect(),
        heads,
        marks: HashMap::new(),
        rels: vec![],
        media: vec![],
        pics: HashMap::new(),
        lists: vec![],
        comments: vec![],
        defs: doc.kids().iter().filter_map(|n| if let Node::Footnote { label, .. } = n { Some((label.clone(), n.clone())) } else { None }).collect(),
        notes: vec![],
        in_note: false,
        page_break: false,
        started: false,
        n: 0,
        base: meta.get("size").and_then(|s| points(s, 11.0)).filter(|s| *s > 0.0).unwrap_or(11.0),
        width: ((w - m[1] - m[3]) * TWIP_PER_MM).max(1000.0),
        height: ((h - m[0] - m[2]) * TWIP_PER_MM).max(1000.0),
    };
    let body: Vec<Node> = doc.kids().iter().filter(|n| !matches!(n, Node::Footnote { .. })).cloned().collect();
    let mut body = o.blocks(&body, &Env::default());
    if body.ends_with("</w:tbl>") {
        body.push_str("<w:p/>");
    }
    let notes = o.footnotes();
    let tw = |mm: f64| (mm * TWIP_PER_MM).round();
    let hf = ["header", "footer"].map(|k| meta.get(k).filter(|t| !t.trim_matches(['|', ' ']).is_empty()).map(|t| o.running(t, &meta["title"])));
    let refs: String =
        hf.iter().zip(["header", "footer"]).filter(|(x, _)| x.is_some()).map(|(_, k)| format!("<w:{k}Reference w:type=\"default\" r:id=\"{k}\"/>")).collect();
    let land = if w > h { " w:orient=\"landscape\"" } else { "" };
    let sect = format!(
        "<w:sectPr>{refs}<w:pgSz w:w=\"{}\" w:h=\"{}\"{land}/><w:pgMar w:top=\"{}\" w:right=\"{}\" w:bottom=\"{}\" w:left=\"{}\" w:header=\"{}\" w:footer=\"{}\" w:gutter=\"0\"/></w:sectPr>",
        tw(w),
        tw(h),
        tw(m[0]),
        tw(m[1]),
        tw(m[2]),
        tw(m[3]),
        tw(m[0] / 2.0),
        tw(m[2] / 2.0)
    );
    let page = meta.get("page-color").and_then(|c| hex(c)).map(|c| format!("<w:background w:color=\"{c}\"/>")).unwrap_or_default();
    let mut parts = vec![
        ("word/document.xml".to_string(), root("document", &format!("{page}<w:body>{body}{sect}</w:body>"))),
        ("word/styles.xml".into(), styles(&meta, o.base)),
        ("word/numbering.xml".into(), numbering(&o.lists)),
        ("word/footnotes.xml".into(), notes),
        ("word/comments.xml".into(), root("comments", &o.comments.concat())),
        (
            "word/settings.xml".into(),
            root(
                "settings",
                "<w:displayBackgroundShape/><w:footnotePr><w:footnote w:id=\"-1\"/><w:footnote w:id=\"0\"/></w:footnotePr><w:compat><w:compatSetting w:name=\"compatibilityMode\" w:uri=\"http://schemas.microsoft.com/office/word\" w:val=\"15\"/></w:compat>",
            ),
        ),
        ("docProps/core.xml".into(), core_props(&meta)),
    ];
    for (x, (k, tag)) in hf.into_iter().zip([("header", "hdr"), ("footer", "ftr")]) {
        parts.extend(x.map(|x| (format!("word/{k}.xml"), root(tag, &x))));
    }
    let main: Vec<&str> = parts.iter().filter_map(|(n, _)| n.strip_prefix("word/")?.strip_suffix(".xml")).filter(|n| *n != "document").collect();
    let kind = |k: &str, id: &str, to: &str, mode: &str| format!("<Relationship Id=\"{id}\" Type=\"{REL}/{k}\" Target=\"{}\"{mode}/>", esc(to));
    // pictures and links, for the text and the notes alike
    let own: String = o
        .rels
        .iter()
        .enumerate()
        .map(|(i, (k, to))| kind(k, &format!("rId{i}"), to, if *k == "hyperlink" { " TargetMode=\"External\"" } else { "" }))
        .collect();
    let doc_rels = main.iter().map(|n| kind(n, n, &format!("{n}.xml"), "")).collect::<String>() + &own;
    let types: String = parts
        .iter()
        .map(|(n, _)| {
            let t = match n.trim_start_matches("word/").trim_end_matches(".xml") {
                "document" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml".to_string(),
                "docProps/core" => "application/vnd.openxmlformats-package.core-properties+xml".into(),
                k => format!("application/vnd.openxmlformats-officedocument.wordprocessingml.{k}+xml"),
            };
            format!("<Override PartName=\"/{n}\" ContentType=\"{t}\"/>")
        })
        .collect();
    let exts: BTreeMap<&str, &str> = o.media.iter().map(|(n, _)| (n.rsplit('.').next().unwrap_or(""), imp::mime_of(n))).collect();
    let exts: String = exts.iter().map(|(e, t)| format!("<Default Extension=\"{e}\" ContentType=\"{t}\"/>")).collect();
    let package = kind("officeDocument", "rId1", "word/document.xml", "")
        + "<Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/>";
    let rels = |x: &str| format!("{XML}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">{x}</Relationships>");
    parts.insert(
        0,
        (
            "[Content_Types].xml".into(),
            format!(
                "{XML}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/>{exts}{types}</Types>"
            ),
        ),
    );
    parts.push(("_rels/.rels".into(), rels(&package)));
    parts.push(("word/_rels/document.xml.rels".into(), rels(&doc_rels)));
    parts.push(("word/_rels/footnotes.xml.rels".into(), rels(&own)));
    let files = parts.into_iter().map(|(n, x)| (n, x.into_bytes())).chain(o.media.into_iter().map(|(n, b)| (format!("word/media/{n}"), b)));
    package_of(files).map_err(|e| e.to_string())
}

fn package_of(files: impl Iterator<Item = (String, Vec<u8>)>) -> zip::result::ZipResult<Vec<u8>> {
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
    for (name, bytes) in files {
        z.start_file(name, zip::write::SimpleFileOptions::default())?;
        z.write_all(&bytes)?;
    }
    Ok(z.finish()?.into_inner())
}

// ── text and values ──

const XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

fn root(tag: &str, inner: &str) -> String {
    format!(
        "{XML}<w:{tag} xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" xmlns:r=\"{REL}\" xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\" xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\">{inner}</w:{tag}>"
    )
}

/// XML text: escaped, without the control characters XML has no place for.
fn esc(s: &str) -> String {
    html::esc(&s.chars().filter(|c| !c.is_control() && !matches!(c, '\u{fffe}' | '\u{ffff}')).collect::<String>())
}

/// A CSS length in points; `em` and `%` are of `of`, bare numbers are millimetres.
fn points(v: &str, of: f64) -> Option<f64> {
    let v = v.trim();
    let n = v.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%');
    let x: f64 = n.trim().parse().ok()?;
    let pt = match &v[n.len()..] {
        "pt" => x,
        "px" => x * 0.75,
        "in" => x * 72.0,
        "cm" => x * 72.0 / 2.54,
        "mm" | "" => x * 72.0 / 25.4,
        "em" | "rem" => x * of,
        "%" => x * of / 100.0,
        _ => return None,
    };
    pt.is_finite().then_some(pt.clamp(-3000.0, 3000.0))
}

/// A CSS colour as `RRGGBB`.
fn hex(v: &str) -> Option<String> {
    const NAMES: &[(&str, &str)] = &[
        ("black", "000000"),
        ("white", "FFFFFF"),
        ("red", "FF0000"),
        ("green", "008000"),
        ("blue", "0000FF"),
        ("yellow", "FFFF00"),
        ("orange", "FFA500"),
        ("purple", "800080"),
        ("brown", "A52A2A"),
        ("pink", "FFC0CB"),
        ("gray", "808080"),
        ("grey", "808080"),
        ("silver", "C0C0C0"),
        ("navy", "000080"),
        ("teal", "008080"),
        ("maroon", "800000"),
        ("olive", "808000"),
        ("lime", "00FF00"),
        ("aqua", "00FFFF"),
        ("cyan", "00FFFF"),
        ("magenta", "FF00FF"),
        ("fuchsia", "FF00FF"),
        ("gold", "FFD700"),
        ("crimson", "DC143C"),
        ("tomato", "FF6347"),
        ("indigo", "4B0082"),
        ("violet", "EE82EE"),
        ("darkred", "8B0000"),
        ("darkgreen", "006400"),
        ("darkblue", "00008B"),
        ("lightgray", "D3D3D3"),
        ("lightgrey", "D3D3D3"),
        ("lightblue", "ADD8E6"),
        ("lightgreen", "90EE90"),
        ("lightyellow", "FFFFE0"),
    ];
    let v = v.trim().to_lowercase();
    if let Some(h) = v.strip_prefix('#').filter(|h| h.chars().all(|c| c.is_ascii_hexdigit())) {
        return match h.len() {
            3 | 4 => Some(h.chars().take(3).flat_map(|c| [c, c]).collect::<String>().to_uppercase()),
            6 | 8 => Some(h[..6].to_uppercase()),
            _ => None,
        };
    }
    if let Some(args) = v.strip_prefix("rgb").and_then(|r| r.trim_start_matches('a').strip_prefix('(')) {
        let n: Vec<f64> = args.split([',', ' ', '/', ')']).filter(|x| !x.is_empty()).map_while(|x| x.parse().ok()).collect();
        return (n.len() >= 3).then(|| n[..3].iter().map(|x| format!("{:02X}", x.clamp(0.0, 255.0) as u8)).collect());
    }
    NAMES.iter().find(|n| n.0 == v).map(|n| n.1.to_string())
}

/// `Georgia, serif` → `Georgia`.
fn family(v: &str) -> Option<String> {
    let f = v.split(',').next()?.trim().trim_matches(['"', '\'']);
    (!f.is_empty() && !f.starts_with("system-ui") && !f.starts_with('-')).then(|| f.to_string())
}

fn is_rtl(c: char) -> bool {
    matches!(c, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}')
}

/// The direction a text has by its first letter.
fn reads_rtl(s: &str) -> bool {
    s.chars().find(|c| c.is_alphabetic()).is_some_and(is_rtl)
}

fn attr<'a>(a: &'a Attrs, k: &str) -> &'a str {
    a.get(k).map_or("", String::as_str)
}

fn has_class(a: &Attrs, c: &str) -> bool {
    attr(a, "class").split(' ').any(|x| x == c)
}

/// ` w:author="…" w:date="…"` of a change or a comment.
fn author(a: &Attrs) -> String {
    let day = attr(a, "at").get(..10).filter(|d| d.bytes().enumerate().all(|(i, b)| if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() }));
    let by = if attr(a, "by").is_empty() { "author" } else { attr(a, "by") };
    format!(" w:author=\"{}\"{}", esc(by), day.map(|d| format!(" w:date=\"{d}T00:00:00Z\"")).unwrap_or_default())
}

/// Headings with the ids the page gives them.
fn headings(doc: &Node) -> Vec<(u8, String, String)> {
    fn walk(n: &Node, taken: &mut HashSet<String>, out: &mut Vec<(u8, String, String)>) {
        if let Node::Heading { a, level, .. } = n {
            let (text, mut i) = (n.text(), 1);
            let first = a.get("id").cloned().unwrap_or_else(|| slug(&text));
            let mut id = first.clone();
            while a.get("id").is_none() && taken.contains(&id) {
                i += 1;
                id = format!("{first}-{i}");
            }
            taken.insert(id.clone());
            out.push((*level, id, text));
        }
        n.kids().iter().filter(|k| !matches!(k, Node::Footnote { .. })).for_each(|k| walk(k, taken, out));
    }
    let mut out = vec![];
    walk(doc, &mut HashSet::new(), &mut out);
    out
}

fn ids(n: &Node) -> Vec<String> {
    let own = n.attrs().and_then(|a| a.get("id")).cloned();
    own.into_iter().chain(n.kids().iter().flat_map(ids)).collect()
}

fn field(instr: &str, result: &str) -> String {
    let c = |t: &str| format!("<w:r><w:fldChar w:fldCharType=\"{t}\"/></w:r>");
    format!("{}<w:r><w:instrText xml:space=\"preserve\"> {instr} </w:instrText></w:r>{}{result}{}", c("begin"), c("separate"), c("end"))
}

fn plain_run(s: &str) -> String {
    format!("<w:r><w:t xml:space=\"preserve\">{}</w:t></w:r>", esc(s))
}

impl Fmt {
    /// Colour, font … a span or a paragraph says.
    fn with(&self, a: &Attrs, base: f64) -> Fmt {
        let mut f = self.clone();
        f.color = a.get("color").and_then(|v| hex(v)).or(f.color);
        f.bg = a.get("bg").and_then(|v| hex(v)).or(f.bg);
        f.font = a.get("font").and_then(|v| family(v)).or(f.font);
        f.size = a.get("size").and_then(|v| points(v, f.size.unwrap_or(base))).filter(|s| *s > 0.0).or(f.size);
        f
    }

    /// Run properties, in the order the schema wants.
    fn xml(&self, rtl: bool) -> String {
        let mut o = String::new();
        let mut put = |on: bool, x: &str| {
            if on {
                o.push_str(x)
            }
        };
        put(self.link, "<w:rStyle w:val=\"Hyperlink\"/>");
        let font = if self.code { Some("Courier New") } else { self.font.as_deref() };
        put(font.is_some(), &font.map(|f| format!("<w:rFonts w:ascii=\"{0}\" w:hAnsi=\"{0}\" w:cs=\"{0}\"/>", esc(f))).unwrap_or_default());
        put(self.bold, "<w:b/><w:bCs/>");
        put(self.italic, "<w:i/><w:iCs/>");
        put(self.strike, "<w:strike/>");
        put(self.color.is_some(), &format!("<w:color w:val=\"{}\"/>", self.color.as_deref().unwrap_or("")));
        let half = (self.size.unwrap_or(0.0) * 2.0).round().clamp(2.0, 3276.0);
        put(self.size.is_some(), &format!("<w:sz w:val=\"{half}\"/><w:szCs w:val=\"{half}\"/>"));
        put(self.mark, "<w:highlight w:val=\"yellow\"/>");
        put(self.line, "<w:u w:val=\"single\"/>");
        put(self.bg.is_some(), &format!("<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{}\"/>", self.bg.as_deref().unwrap_or("")));
        put(self.sup, "<w:vertAlign w:val=\"superscript\"/>");
        put(self.sub && !self.sup, "<w:vertAlign w:val=\"subscript\"/>");
        put(rtl, "<w:rtl/>");
        if o.is_empty() { o } else { format!("<w:rPr>{o}</w:rPr>") }
    }
}

// ── inlines ──

impl Out<'_> {
    fn id(&mut self) -> usize {
        self.n += 1;
        self.n
    }

    /// A run with this content, inside its tracked changes.
    fn run(&mut self, inner: &str, f: &Fmt, rtl: bool) -> String {
        let mut x = format!("<w:r>{}{inner}</w:r>", f.xml(rtl));
        for (tag, by) in [("del", &f.del), ("ins", &f.ins)] {
            if let Some(a) = by {
                x = format!("<w:{tag} w:id=\"{}\"{}>{x}</w:{tag}>", self.id(), author(a));
            }
        }
        x
    }

    fn text(&mut self, s: &str, f: &Fmt) -> String {
        let tag = if f.del.is_some() { "delText" } else { "t" };
        let mut inner = String::new();
        for (i, line) in s.split('\n').enumerate() {
            inner.push_str(if i > 0 { "<w:br/>" } else { "" });
            for (i, t) in line.split('\t').enumerate() {
                inner.push_str(if i > 0 { "<w:tab/>" } else { "" });
                if !t.is_empty() {
                    inner.push_str(&format!("<w:{tag} xml:space=\"preserve\">{}</w:{tag}>", esc(t)));
                }
            }
        }
        if inner.is_empty() { inner } else { self.run(&inner, f, s.contains(is_rtl)) }
    }

    fn inlines(&mut self, c: &[Node], f: &Fmt) -> String {
        c.iter().map(|n| self.inline(n, f)).collect()
    }

    fn inline(&mut self, n: &Node, f: &Fmt) -> String {
        let mut set = |a: &Attrs, c: &[Node], change: &dyn Fn(&mut Fmt)| {
            let mut g = f.with(a, self.base);
            change(&mut g);
            self.bookmark(a) + &self.inlines(c, &g)
        };
        match n {
            Node::Str { s } => self.text(s, f),
            Node::Soft => self.text(" ", f),
            Node::Hard => self.text("\n", f),
            Node::Sym { s } => self.text(html::emoji(s).unwrap_or(&format!(":{s}:")), f),
            Node::Emph { a, c } => set(a, c, &|g| g.italic = true),
            Node::Strong { a, c } => set(a, c, &|g| g.bold = true),
            Node::Mark { a, c } => set(a, c, &|g| g.mark = true),
            Node::Sup { a, c } => set(a, c, &|g| g.sup = true),
            Node::Sub { a, c } => set(a, c, &|g| g.sub = true),
            Node::Ins { a, c } => set(a, c, &|g| if a.contains_key("by") { g.ins = Some(a.clone()) } else { g.line = true }),
            Node::Del { a, c } => set(a, c, &|g| if a.contains_key("by") { g.del = Some(a.clone()) } else { g.strike = true }),
            Node::Span { a, c } if a.contains_key("comment") => {
                let inner = set(a, c, &|_| {});
                self.comment(a, inner, f)
            }
            Node::Span { a, c } => set(a, c, &|_| {}),
            Node::Verb { a, s } => set(a, &[Node::str(s)], &|g| g.code = true),
            Node::Math { s, .. } => {
                let g = Fmt { font: Some("Cambria Math".into()), ..f.clone() };
                self.text(&readable(s, 0), &g)
            }
            Node::Link { a, href, c } => self.link(a, href, c, f),
            Node::Image { a, src, c } => {
                let alt = c.iter().map(Node::text).collect::<String>();
                self.bookmark(a) + &self.image(a, src, &alt, f)
            }
            Node::FnRef { label } => self.note(label, f),
            Node::RawI { format, s } if format == "html" => {
                let shown = if s.to_lowercase().starts_with("<br") { "\n".into() } else { htmlin::import(s).doc.text() };
                self.text(&shown, f)
            }
            Node::RawI { s, .. } => self.text(s, &Fmt { code: true, ..f.clone() }),
            n => self.inlines(n.kids(), f),
        }
    }

    /// The bookmark name of an id: letters, digits and `_`, 40 at most.
    fn mark_name(&mut self, id: &str) -> String {
        let n = self.marks.len();
        let good = id.len() <= 40 && id.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        self.marks.entry(id.to_string()).or_insert_with(|| if good { id.to_string() } else { format!("_Writy{n}") }).clone()
    }

    fn bookmark(&mut self, a: &Attrs) -> String {
        let Some(id) = a.get("id") else { return String::new() };
        let (name, n) = (self.mark_name(id), self.id());
        format!("<w:bookmarkStart w:id=\"{n}\" w:name=\"{name}\"/><w:bookmarkEnd w:id=\"{n}\"/>")
    }

    fn rel(&mut self, kind: &'static str, target: &str) -> usize {
        self.rels.push((kind, target.to_string()));
        self.rels.len() - 1
    }

    fn link(&mut self, a: &Attrs, href: &str, c: &[Node], f: &Fmt) -> String {
        let g = f.with(a, self.base);
        if f.link || !imp::safe_link(href) {
            return self.inlines(c, &g);
        }
        if let Some(name) = href.strip_prefix("#att:") {
            // a file inside the document has no place in Word: its name stays
            let text = c.iter().map(Node::text).collect::<String>();
            return self.inlines(c, &g) + &if text.contains(name) { String::new() } else { self.text(&format!(" [{name}]"), &g) };
        }
        let to = match href.strip_prefix('#') {
            // Djot's own heading ids: `#My-Heading`
            Some(id) => {
                let id = if self.ids.contains(id) { id.to_string() } else { slug(id) };
                if !self.ids.contains(&id) {
                    return self.inlines(c, &g);
                }
                format!("w:anchor=\"{}\"", self.mark_name(&id))
            }
            None => format!("r:id=\"rId{}\"", self.rel("hyperlink", href)),
        };
        let inner = self.inlines(c, &Fmt { link: true, ..g });
        format!("{}<w:hyperlink {to} w:history=\"1\">{inner}</w:hyperlink>", self.bookmark(a))
    }

    /// Word has no comments in footnotes: there the comment stands in the text.
    fn comment(&mut self, a: &Attrs, inner: String, f: &Fmt) -> String {
        if self.in_note {
            let by = a.get("by").map(|b| format!("{b}: ")).unwrap_or_default();
            return inner + &self.text(&format!(" [{by}{}]", attr(a, "comment")), f);
        }
        let i = self.comments.len();
        let initial: String = attr(a, "by").chars().take(1).collect();
        self.comments.push(format!(
            "<w:comment w:id=\"{i}\"{} w:initials=\"{}\"><w:p>{}</w:p></w:comment>",
            author(a),
            esc(&initial),
            plain_run(attr(a, "comment"))
        ));
        format!("<w:commentRangeStart w:id=\"{i}\"/>{inner}<w:commentRangeEnd w:id=\"{i}\"/><w:r><w:commentReference w:id=\"{i}\"/></w:r>")
    }

    fn note(&mut self, label: &str, f: &Fmt) -> String {
        let seen = self.notes.iter().position(|l| l == label);
        let raised = Fmt { sup: true, ..f.clone() };
        match (seen, self.defs.get(label).cloned()) {
            // a note in a note, which Word does not have
            (_, Some(def)) if self.in_note => self.text(&format!(" [{}]", def.kids().iter().map(Node::text).collect::<Vec<_>>().join(" ")), f),
            (Some(i), _) => self.text(&(i + 1).to_string(), &raised),
            (None, None) => self.text(label, &raised),
            (None, Some(_)) => {
                self.notes.push(label.to_string());
                format!("<w:r><w:rPr><w:rStyle w:val=\"FootnoteReference\"/></w:rPr><w:footnoteReference w:id=\"{}\"/></w:r>", self.notes.len())
            }
        }
    }

    fn footnotes(&mut self) -> String {
        let line = |id: i32, kind: &str, x: &str| format!("<w:footnote w:type=\"{kind}\" w:id=\"{id}\"><w:p><w:r><w:{x}/></w:r></w:p></w:footnote>");
        let mut o = line(-1, "separator", "separator") + &line(0, "continuationSeparator", "continuationSeparator");
        self.in_note = true;
        self.page_break = false;
        for (i, label) in self.notes.clone().iter().enumerate() {
            let c = self.defs.get(label).map(|d| d.kids().to_vec()).unwrap_or_default();
            let mark = "<w:r><w:rPr><w:rStyle w:val=\"FootnoteReference\"/></w:rPr><w:footnoteRef/></w:r><w:r><w:t xml:space=\"preserve\"> </w:t></w:r>";
            let mut x = self.blocks(&c, &Env { style: Some("FootnoteText"), foreign: true, ..Env::default() });
            // the number goes into the first paragraph
            match x.find("<w:p>").filter(|at| *at == 0).and_then(|_| x.find("</w:pPr>")) {
                Some(at) => x.insert_str(at + 8, mark),
                None => x.insert_str(0, &format!("<w:p><w:pPr><w:pStyle w:val=\"FootnoteText\"/></w:pPr>{mark}</w:p>")),
            }
            o.push_str(&format!("<w:footnote w:id=\"{}\">{x}{}</w:footnote>", i + 1, if x.ends_with("</w:tbl>") { "<w:p/>" } else { "" }));
        }
        root("footnotes", &o)
    }

    // ── pictures ──

    fn image(&mut self, a: &Attrs, src: &str, alt: &str, f: &Fmt) -> String {
        let name = src.strip_prefix("#att:").unwrap_or("");
        let Some(att) = self.atts.get(name).copied() else {
            // a picture elsewhere: its address, not a download each time the document opens
            let label = Node::str(format!("[{}]", if alt.is_empty() { src } else { alt }));
            return self.link(&Attrs::new(), src, &[label], f);
        };
        let ext = match att.mime.split(';').next().unwrap_or("") {
            "image/png" => "png",
            "image/jpeg" => "jpg",
            "image/gif" => "gif",
            "image/bmp" => "bmp",
            "image/tiff" => "tif",
            "image/svg+xml" => "svg",
            "image/emf" => "emf",
            "image/wmf" => "wmf",
            _ => return self.text(&format!("[{}]", if alt.is_empty() { name } else { alt }), f), // video, sound, formats Word cannot show
        };
        let bytes = base64::engine::general_purpose::STANDARD.decode(&att.b64).unwrap_or_default();
        let (w, h) = self.picture_size(a, pixels(&bytes, ext));
        let rel = match self.pics.get(name) {
            Some(r) => *r,
            None => {
                let file = format!("image{}.{ext}", self.media.len() + 1);
                let r = self.rel("image", &format!("media/{file}"));
                self.media.push((file, bytes));
                self.pics.insert(name.to_string(), r);
                r
            }
        };
        let n = self.id();
        let size = format!("cx=\"{:.0}\" cy=\"{:.0}\"", w * EMU_PER_TWIP, h * EMU_PER_TWIP);
        let vector = if ext == "svg" {
            format!(
                "<a:extLst><a:ext uri=\"{{96DAC541-7B7A-43D3-8B79-37D633B846F1}}\"><asvg:svgBlip xmlns:asvg=\"http://schemas.microsoft.com/office/drawing/2016/SVG/main\" r:embed=\"rId{rel}\"/></a:ext></a:extLst>"
            )
        } else {
            String::new()
        };
        let graphic = format!(
            "<wp:docPr id=\"{n}\" name=\"Picture {n}\" descr=\"{}\"/><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:pic><pic:nvPicPr><pic:cNvPr id=\"{n}\" name=\"{}\"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed=\"rId{rel}\">{vector}</a:blip><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext {size}/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic>",
            esc(alt),
            esc(name)
        );
        let drawing = match attr(a, "float") {
            side @ ("left" | "right") => format!(
                "<wp:anchor distT=\"0\" distB=\"90000\" distL=\"114300\" distR=\"114300\" simplePos=\"0\" relativeHeight=\"{n}\" behindDoc=\"0\" locked=\"0\" layoutInCell=\"1\" allowOverlap=\"0\"><wp:simplePos x=\"0\" y=\"0\"/><wp:positionH relativeFrom=\"margin\"><wp:align>{side}</wp:align></wp:positionH><wp:positionV relativeFrom=\"paragraph\"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:extent {size}/><wp:effectExtent l=\"0\" t=\"0\" r=\"0\" b=\"0\"/><wp:wrapSquare wrapText=\"bothSides\"/>{graphic}</wp:anchor>"
            ),
            _ => format!("<wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\"><wp:extent {size}/>{graphic}</wp:inline>"),
        };
        self.run(&format!("<w:drawing>{drawing}</w:drawing>"), f, false)
    }

    /// Width and height in twips: as asked for, else the picture's own; never larger than the page.
    fn picture_size(&self, a: &Attrs, own: Option<(f64, f64)>) -> (f64, f64) {
        let (pw, ph) = own.filter(|(w, h)| *w > 0.0 && *h > 0.0).unwrap_or((320.0, 240.0));
        let get =
            |k: &str, of: f64| a.get(k).and_then(|v| points(v, if v.ends_with('%') { of / 20.0 } else { self.base })).filter(|x| *x > 0.0).map(|x| x * 20.0);
        let (w, h) = match (get("width", self.width), get("height", self.height)) {
            (Some(w), Some(h)) => (w, h),
            (Some(w), None) => (w, w * ph / pw),
            (None, Some(h)) => (h * pw / ph, h),
            (None, None) => (pw * 15.0, ph * 15.0),
        };
        let fit = (self.width / w).min(self.height / h).min(1.0);
        ((w * fit).max(1.0), (h * fit).max(1.0))
    }
}

/// Size of a picture in pixels, from its header.
fn pixels(b: &[u8], ext: &str) -> Option<(f64, f64)> {
    let be = |i: usize, n: usize| b.get(i..i + n).map(|x| x.iter().fold(0u32, |a, b| a << 8 | *b as u32) as f64);
    let le = |i: usize, n: usize| b.get(i..i + n).map(|x| x.iter().rev().fold(0u32, |a, b| a << 8 | *b as u32) as f64);
    match ext {
        "png" => Some((be(16, 4)?, be(20, 4)?)),
        "gif" => Some((le(6, 2)?, le(8, 2)?)),
        "bmp" => Some((le(18, 4)?, le(22, 4)?)),
        "jpg" => {
            let mut i = 2;
            while *b.get(i)? == 0xFF {
                let kind = *b.get(i + 1)?;
                if matches!(kind, 0xC0..=0xCF) && !matches!(kind, 0xC4 | 0xC8 | 0xCC) {
                    return Some((be(i + 7, 2)?, be(i + 5, 2)?));
                }
                i += 2 + be(i + 2, 2)? as usize;
            }
            None
        }
        "svg" => {
            let s = String::from_utf8_lossy(b);
            let tag = s[s.find("<svg")?..].split('>').next()?.to_string();
            let get = |k: &str| tag.split_once(&format!(" {k}=\"")).and_then(|(_, r)| r.split('"').next()).map(String::from);
            let px = |k: &str| get(k).filter(|v| !v.ends_with('%')).and_then(|v| v.trim_end_matches("px").parse::<f64>().ok());
            let view: Vec<f64> = get("viewBox").unwrap_or_default().split([' ', ',']).filter_map(|x| x.parse().ok()).collect();
            Some((px("width").or(view.get(2).copied())?, px("height").or(view.get(3).copied())?))
        }
        _ => None,
    }
}

// ── blocks ──

/// Paragraph attributes that hold for everything in a container.
fn inherited(env: &Env, a: &Attrs) -> Attrs {
    let own = a.iter().filter(|(k, _)| matches!(k.as_str(), "align" | "color" | "font" | "size" | "dir" | "spacing"));
    env.a.clone().into_iter().chain(own.map(|(k, v)| (k.clone(), v.clone()))).collect()
}

impl Out<'_> {
    fn blocks(&mut self, c: &[Node], env: &Env) -> String {
        let mut o = String::new();
        for n in c {
            let x = self.block(n, env);
            if o.ends_with("</w:tbl>") && x.starts_with("<w:tbl>") {
                o.push_str("<w:p/>"); // Word joins tables that touch
            }
            o.push_str(&x);
        }
        o
    }

    fn block(&mut self, n: &Node, env: &Env) -> String {
        match n {
            Node::Para { a, c } => {
                let style = ["title", "subtitle"].iter().position(|k| has_class(a, k)).map(|i| ["Title", "Subtitle"][i]);
                self.para(c, a, style, "", env)
            }
            Node::Heading { a, level, c } => {
                let mut a = a.clone();
                if let Some(id) = self.next_head.pop_front().filter(|_| !env.foreign) {
                    a.insert("id".into(), id);
                }
                let style = ["Heading1", "Heading2", "Heading3", "Heading4", "Heading5", "Heading6"][(*level).clamp(1, 6) as usize - 1];
                let named = ["title", "subtitle"].iter().position(|k| has_class(&a, k)).map(|i| ["Title", "Subtitle"][i]);
                let level = named.map(|_| format!("<w:outlineLvl w:val=\"{}\"/>", level.clamp(&1, &6) - 1)).unwrap_or_default();
                self.para(c, &a, named.or(Some(style)), &level, env)
            }
            Node::Blockquote { a, c } => {
                let more = if env.style == Some("Quote") { 567.0 } else { 0.0 };
                self.blocks(c, &Env { style: Some("Quote"), indent: env.indent + more, a: inherited(env, a), ..env.clone() })
            }
            Node::List { a, marker, start, task, c, .. } => self.list(a, marker, *start, *task, c, env),
            Node::Dl { a, c } => {
                let e = Env { a: inherited(env, a), ..env.clone() };
                c.iter()
                    .map(|k| match k {
                        Node::Term { c } if c.is_empty() => String::new(), // another definition of the same term
                        Node::Term { c } => self.para(c, &Attrs::new(), None, "", &Env { fmt: Fmt { bold: true, ..e.fmt.clone() }, ..e.clone() }),
                        k => self.blocks(k.kids(), &Env { indent: e.indent + 567.0, ..e.clone() }),
                    })
                    .collect()
            }
            Node::Table { a, c } => {
                let mut rows = vec![];
                let mut caption = String::new();
                for k in c {
                    match k {
                        Node::Row { head, c } => rows.push((*head, c.iter().map(|k| pipe_cell(k)).collect())),
                        Node::Caption { c } => caption = self.para(c, &Attrs::new(), Some("Caption"), "", env),
                        _ => {}
                    }
                }
                self.table(rows, &[], a, env) + &caption
            }
            Node::Div { a, class, c } => self.div(a, class, c, env),
            Node::Code { a, s, .. } => self.code(a, s, env),
            Node::Raw { a, format, s } => match format.as_str() {
                "meta" | "css" => String::new(), // settings
                "sheet" => self.sheet(a, s, env),
                "html" => self.raw_html(s, env),
                _ => self.code(a, s, env),
            },
            Node::Hr { a } if has_class(a, "page-break") => {
                // on the next paragraph: a paragraph of its own would leave an empty line there
                if std::mem::replace(&mut self.page_break, true) { "<w:p><w:r><w:br w:type=\"page\"/></w:r></w:p>".into() } else { String::new() }
            }
            Node::Hr { .. } => {
                self.para(&[], &Attrs::new(), None, "<w:pBdr><w:bottom w:val=\"single\" w:sz=\"6\" w:space=\"1\" w:color=\"A6A6A6\"/></w:pBdr>", env)
            }
            n if n.is_inline() => self.para(std::slice::from_ref(n), &Attrs::new(), None, "", env),
            n => self.blocks(n.kids(), env),
        }
    }

    /// `more`: a border or an outline level.
    fn para(&mut self, c: &[Node], a: &Attrs, style: Option<&str>, more: &str, env: &Env) -> String {
        let all: Attrs = env.a.clone().into_iter().chain(a.clone()).collect();
        let text: String = c.iter().map(Node::text).collect();
        let rtl = if all.contains_key("dir") { attr(&all, "dir") == "rtl" } else { reads_rtl(&text) };
        let f = Fmt { bg: env.fmt.bg.clone(), ..env.fmt.with(&all, self.base) };
        self.started = true;
        let brk = std::mem::take(&mut self.page_break) || attr(a, "break") == "before";
        let mut p = String::new();
        let mut put = |on: bool, x: &str| {
            if on {
                p.push_str(x)
            }
        };
        let style = style.or(env.style).or(env.num.map(|_| "ListParagraph"));
        put(style.is_some(), &format!("<w:pStyle w:val=\"{}\"/>", style.unwrap_or("")));
        put(brk && !self.in_note, "<w:pageBreakBefore/>");
        let (num, lvl) = env.num.unwrap_or_default();
        put(env.num.is_some(), &format!("<w:numPr><w:ilvl w:val=\"{lvl}\"/><w:numId w:val=\"{num}\"/></w:numPr>"));
        put(more.starts_with("<w:pBdr"), more);
        if a.contains_key("border") && more.is_empty() {
            let side = |s: &str| format!("<w:{s} w:val=\"single\" w:sz=\"4\" w:space=\"4\" w:color=\"auto\"/>");
            put(true, &format!("<w:pBdr>{}</w:pBdr>", ["top", "left", "bottom", "right"].map(side).concat()));
        }
        let fill = a.get("bg").and_then(|v| hex(v));
        put(fill.is_some(), &format!("<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{}\"/>", fill.as_deref().unwrap_or("")));
        put(rtl, "<w:bidi/>");
        let len = |k: &str| all.get(k).and_then(|v| points(v, f.size.unwrap_or(self.base))).map(|x| x * 20.0);
        let mut space = String::new();
        for (k, name) in [("before", "before"), ("after", "after")] {
            space.push_str(&len(k).filter(|x| *x >= 0.0).map(|x| format!(" w:{name}=\"{x:.0}\"")).unwrap_or_default());
        }
        if let Some(l) = attr(&all, "spacing").parse::<f64>().ok().filter(|l| (0.1..=20.0).contains(l)) {
            space.push_str(&format!(" w:line=\"{:.0}\" w:lineRule=\"auto\"", l * 240.0));
        }
        put(!space.is_empty(), &format!("<w:spacing{space}/>"));
        let left = env.indent + len("indent").unwrap_or(0.0);
        if env.num.is_none() && (left != 0.0 || a.contains_key("first")) {
            let first = len("first").filter(|x| *x != 0.0);
            let first = first.map(|x| format!(" w:{}=\"{:.0}\"", if x < 0.0 { "hanging" } else { "firstLine" }, x.abs())).unwrap_or_default();
            put(true, &format!("<w:ind w:left=\"{left:.0}\"{first}/>"));
        }
        // in a right-to-left paragraph Word's `right` is the end of the line
        let jc = match (attr(&all, "align"), rtl) {
            ("center", _) => "center",
            ("justify", _) => "both",
            ("right", false) | ("left", true) => "right",
            ("left", false) => "left",
            _ => "",
        };
        put(!jc.is_empty(), &format!("<w:jc w:val=\"{jc}\"/>"));
        put(more.starts_with("<w:outlineLvl"), more);
        let mark = self.bookmark(a);
        // a blank paragraph is kept by a no-break space here, but not in Word
        let inner = if text == "\u{a0}" && c.len() == 1 && matches!(c[0], Node::Str { .. }) { String::new() } else { self.inlines(c, &f) };
        self.page_break |= attr(a, "break") == "after";
        format!("<w:p><w:pPr>{p}</w:pPr>{mark}{inner}</w:p>")
    }

    fn list(&mut self, a: &Attrs, marker: &str, start: u64, task: bool, items: &[Node], env: &Env) -> String {
        let lvl = env.depth.min(8); // Word has nine levels
        self.lists.push((marker.to_string(), start, lvl));
        let num = Some((self.lists.len(), lvl));
        let e = Env { depth: env.depth + 1, indent: (lvl + 1) as f64 * 360.0, a: inherited(env, a), ..env.clone() };
        let mut o = String::new();
        for it in items {
            let (checked, kids) = match it {
                Node::Item { checked, c } => (*checked, c.as_slice()),
                other => (None, std::slice::from_ref(other)),
            };
            let (first, rest) = match kids.split_first() {
                Some((n @ (Node::Para { .. } | Node::Heading { .. }), rest)) => (n.clone(), rest),
                _ => (Node::para(vec![]), kids),
            };
            let mut first = first;
            if task && let Some(c) = first.kids_mut() {
                c.insert(0, Node::str(if checked == Some(true) { "☒ " } else { "☐ " }));
            }
            o.push_str(&self.block(&first, &Env { num, ..e.clone() }));
            let more = self.blocks(rest, &Env { num: None, ..e.clone() });
            o.push_str(&more);
        }
        o
    }

    fn code(&mut self, a: &Attrs, s: &str, env: &Env) -> String {
        let s = s.strip_suffix('\n').unwrap_or(s);
        self.para(&[Node::str(s)], a, Some("SourceCode"), "", &Env { a: Attrs::new(), ..env.clone() })
    }

    /// What raw HTML shows, read like a page that is opened; its pictures come along.
    fn raw_html(&mut self, s: &str, env: &Env) -> String {
        let r = htmlin::import(s);
        let mut sub = Out {
            atts: r.atts.iter().map(|a| (a.name.clone(), a)).collect(),
            sheets: vec![],
            calc: Default::default(),
            heads: vec![],
            next_head: VecDeque::new(),
            pics: HashMap::new(),
            ids: self.ids.clone(),
            marks: std::mem::take(&mut self.marks),
            rels: std::mem::take(&mut self.rels),
            media: std::mem::take(&mut self.media),
            lists: std::mem::take(&mut self.lists),
            comments: std::mem::take(&mut self.comments),
            defs: BTreeMap::new(),
            notes: vec![],
            ..*self
        };
        let body: Vec<Node> = r.doc.kids().iter().filter(|n| !matches!(n, Node::Raw { .. })).cloned().collect();
        let x = sub.blocks(&body, &Env { foreign: true, ..env.clone() });
        (self.marks, self.rels, self.media, self.lists, self.comments) = (sub.marks, sub.rels, sub.media, sub.lists, sub.comments);
        (self.n, self.page_break, self.started) = (sub.n, sub.page_break, sub.started);
        x
    }

    fn div(&mut self, a: &Attrs, class: &str, c: &[Node], env: &Env) -> String {
        let e = Env { a: inherited(env, a), ..env.clone() };
        match class {
            "table" => self.rich_table(a, c, &e),
            "figure" => match c.split_last() {
                Some((Node::Para { a, c: cap }, rest)) if !rest.is_empty() && !cap.iter().any(|x| matches!(x, Node::Image { .. })) => {
                    self.blocks(rest, &e) + &self.para(cap, a, Some("Caption"), "", &e)
                }
                _ => self.blocks(c, &e),
            },
            "chart" => self.chart(a, &e),
            "toc" => self.contents(a),
            "slide" => {
                // each on a page of its own
                self.page_break |= self.started;
                let x = self.blocks(c, &e);
                self.page_break = true;
                x
            }
            "shape" | "textbox" => self.blocks(
                c,
                &Env {
                    style: Some("TextBox"),
                    a: a.iter().filter(|(k, _)| matches!(k.as_str(), "align" | "size" | "color")).map(|(k, v)| (k.clone(), v.clone())).collect(),
                    ..e
                },
            ),
            "notes" => {
                let at_start = std::mem::take(&mut self.page_break); // the notes of a slide stay with it
                let x = self.blocks(c, &Env { style: Some("SpeakerNotes"), ..e });
                self.page_break = at_start;
                x
            }
            _ => self.blocks(c, &e),
        }
    }

    /// A contents field; Word fills in the page numbers when it is updated.
    fn contents(&mut self, a: &Attrs) -> String {
        let depth = attr(a, "depth").parse::<u8>().unwrap_or(3).clamp(1, 6);
        let heads: Vec<_> = self.heads.iter().filter(|h| h.0 <= depth).cloned().collect();
        let mut lines: Vec<(u8, String)> = heads
            .into_iter()
            .map(|(lvl, id, text)| (lvl, format!("<w:hyperlink w:anchor=\"{}\" w:history=\"1\">{}</w:hyperlink>", self.mark_name(&id), plain_run(&text))))
            .collect();
        if lines.is_empty() {
            lines.push((1, String::new()));
        }
        let whole = field(&format!("TOC \\o \"1-{depth}\" \\h \\z \\u"), "\u{0}");
        let (open, close) = whole.split_once('\u{0}').unwrap_or_default();
        let last = lines.len() - 1;
        let brk = if std::mem::take(&mut self.page_break) { "<w:pageBreakBefore/>" } else { "" };
        let ps: String = lines
            .iter()
            .enumerate()
            .map(|(i, (lvl, x))| {
                let (open, brk, close) = (if i == 0 { open } else { "" }, if i == 0 { brk } else { "" }, if i == last { close } else { "" });
                format!("<w:p><w:pPr><w:pStyle w:val=\"TOC{lvl}\"/>{brk}</w:pPr>{open}{x}{close}</w:p>")
            })
            .collect();
        format!(
            "<w:sdt><w:sdtPr><w:docPartObj><w:docPartGallery w:val=\"Table of Contents\"/><w:docPartUnique/></w:docPartObj></w:sdtPr><w:sdtContent>{ps}</w:sdtContent></w:sdt>"
        )
    }

    // ── tables ──

    fn rich_table(&mut self, a: &Attrs, c: &[Node], env: &Env) -> String {
        let head: usize = attr(a, "head").parse().unwrap_or(0);
        let widths: Vec<Option<f64>> = attr(a, "widths")
            .split(',')
            .filter(|w| !w.trim().is_empty())
            .map(|w| points(w, self.width / 20.0).filter(|w| *w > 0.0).map(|w| w * 20.0))
            .collect();
        let mut rows = vec![];
        let mut after = String::new();
        for n in c {
            match n {
                Node::List { c: items, .. } => {
                    for row in items {
                        let cells = row.kids().iter().find_map(|k| if let Node::List { c, .. } = k { Some(c.as_slice()) } else { None }).unwrap_or_default();
                        rows.push((rows.len() < head, cells.iter().map(rich_cell).collect()));
                    }
                }
                n => {
                    let style = if let Node::Para { .. } = n { Some("Caption") } else { env.style };
                    after.push_str(&self.block(n, &Env { style, ..env.clone() }));
                }
            }
        }
        self.table(rows, &widths, a, env) + &after
    }

    fn sheet(&mut self, a: &Attrs, s: &str, env: &Env) -> String {
        let (raw, head) = sheet::parse_grid(s);
        let id = if env.foreign { None } else { self.sheets.get(self.sheet_i).map(|s| s.id.clone()) }.unwrap_or_default();
        self.sheet_i += 1;
        let vals = self.calc.values.get(&id).cloned().unwrap_or_default();
        let nums = self.calc.numeric.get(&id).cloned().unwrap_or_default();
        let spec = attr(a, "cells").to_string();
        let look = CellStyles::new(&spec);
        let rows = raw
            .iter()
            .enumerate()
            .map(|(r, row)| {
                let cell = |(c, typed): (usize, &String)| {
                    let v = vals.get(r).and_then(|x| x.get(c)).unwrap_or(typed);
                    let num = nums.get(r).and_then(|x| x.get(c)) == Some(&true) && r >= head;
                    sheet_cell(v, num, &look.css(r, c, head))
                };
                (r < head, row.iter().enumerate().map(cell).collect())
            })
            .collect();
        let widths: HashMap<&str, f64> =
            attr(a, "widths").split(';').filter_map(|x| x.split_once(':')).filter_map(|(c, w)| Some((c, w.parse::<f64>().ok()? * 15.0))).collect();
        let widths: Vec<Option<f64>> =
            if widths.is_empty() { vec![] } else { (0..raw.first().map_or(0, Vec::len)).map(|c| widths.get(sheet::col_name(c).as_str()).copied()).collect() };
        self.table(rows, &widths, &Attrs::new(), env)
    }

    /// The numbers behind the picture.
    fn chart(&mut self, a: &Attrs, env: &Env) -> String {
        let (id, range) = match attr(a, "data").split_once('!') {
            Some((s, r)) => (s.trim_matches('\'').to_string(), r.to_string()),
            None => (self.sheets.first().map(|s| s.id.clone()).unwrap_or_default(), attr(a, "data").to_string()),
        };
        let vals = self.calc.values.get(&id).cloned().unwrap_or_default();
        let (r0, c0, r1, c1) = html::parse_range(&range).unwrap_or((0, 0, usize::MAX, usize::MAX));
        let rows: Vec<(bool, Vec<Cell>)> = vals
            .iter()
            .enumerate()
            .filter(|(r, _)| (r0..=r1).contains(r))
            .map(|(r, row)| {
                (r == r0, row.iter().enumerate().filter(|(c, _)| (c0..=c1).contains(c)).map(|(c, v)| sheet_cell(v, r > r0 && c > c0, "")).collect())
            })
            .collect();
        let title = if attr(a, "title").is_empty() && rows.is_empty() { format!("[{}]", attr(a, "data")) } else { attr(a, "title").to_string() };
        let title = if title.is_empty() { String::new() } else { self.para(&[Node::str(title)], &Attrs::new(), Some("Caption"), "", env) };
        title + &self.table(rows, &[], &Attrs::new(), env)
    }

    fn table(&mut self, rows: Vec<(bool, Vec<Cell>)>, widths: &[Option<f64>], a: &Attrs, env: &Env) -> String {
        let mut o = if std::mem::take(&mut self.page_break) { "<w:p><w:r><w:br w:type=\"page\"/></w:r></w:p>".to_string() } else { String::new() };
        self.started = true;
        let cols = grid_width(&rows);
        if cols == 0 {
            return o;
        }
        if cols > MAX_COLS {
            // a line per row, cells apart by tabs
            for (_, row) in rows {
                let texts: Vec<String> = row.iter().map(|c| c.kids.iter().map(Node::text).collect::<Vec<_>>().join(" ").replace('\n', " ")).collect();
                o.push_str(&self.para(&[Node::str(texts.join("\t"))], &Attrs::new(), None, "", env));
            }
            return o;
        }
        let room = (self.width - env.indent).max(1000.0);
        let known: f64 = widths.iter().take(cols).flatten().sum();
        let open = cols - widths.iter().take(cols).flatten().count();
        let rest = if open == 0 { 0.0 } else { ((room - known) / open as f64).max(300.0) };
        let grid: Vec<f64> = (0..cols).map(|i| widths.get(i).copied().flatten().unwrap_or(rest)).collect();
        let class = |c: &str| has_class(a, c);
        let line = |on: bool, side: &str| format!("<w:{side} w:val=\"{}\" w:sz=\"4\" w:space=\"0\" w:color=\"BFBFBF\"/>", if on { "single" } else { "nil" });
        let (all, across) = (!class("plain") && !class("minimal"), !class("plain"));
        let borders =
            [("top", all), ("left", all), ("bottom", across), ("right", all), ("insideH", across), ("insideV", all)].map(|(s, on)| line(on, s)).concat();
        o.push_str(&format!(
            "<w:tbl><w:tblPr><w:tblStyle w:val=\"Grid\"/><w:tblW w:w=\"{:.0}\" w:type=\"dxa\"/>{}<w:tblBorders>{borders}</w:tblBorders><w:tblCellMar><w:left w:w=\"100\" w:type=\"dxa\"/><w:right w:w=\"100\" w:type=\"dxa\"/></w:tblCellMar><w:tblLook {} w:lastRow=\"0\" w:firstColumn=\"0\" w:lastColumn=\"0\" w:noHBand=\"1\" w:noVBand=\"1\"/></w:tblPr><w:tblGrid>{}</w:tblGrid>",
            grid.iter().sum::<f64>(),
            if env.indent > 0.0 { format!("<w:tblInd w:w=\"{:.0}\" w:type=\"dxa\"/>", env.indent) } else { String::new() },
            if rows.first().is_some_and(|r| r.0) { "w:val=\"0620\" w:firstRow=\"1\"" } else { "w:val=\"0600\" w:firstRow=\"0\"" },
            grid.iter().map(|w| format!("<w:gridCol w:w=\"{w:.0}\"/>")).collect::<String>()
        ));
        let mut above: BTreeMap<usize, (usize, usize)> = BTreeMap::new(); // column → rows a cell still reaches down, its columns
        let mut body = 0;
        for (r, (head, row)) in rows.into_iter().enumerate() {
            body = if head { 0 } else { body + 1 };
            let band = (class("banded") && body % 2 == 0 && !head).then(|| "F2F6FC".to_string());
            o.push_str(if head { "<w:tr><w:trPr><w:tblHeader/></w:trPr>" } else { "<w:tr>" });
            let mut cells = row.into_iter();
            let mut col = 0;
            while col < cols {
                let wide = |span: usize| grid[col..col + span].iter().sum::<f64>();
                if let Some((left, span)) = above.get(&col).copied().filter(|x| x.0 > 0) {
                    above.insert(col, (left - 1, span));
                    let tc = tc_props(wide(span), span, "<w:vMerge/>", None, "", false);
                    o.push_str(&format!("<w:tc>{tc}{EMPTY}</w:tc>"));
                    col += span;
                    continue;
                }
                let free = (col..cols).take_while(|c| above.get(c).is_none_or(|x| x.0 == 0)).count();
                let c = cells.next().unwrap_or_else(|| rich_cell(&Node::Item { checked: None, c: vec![] }));
                let span = c.colspan.clamp(1, free);
                above.insert(col, (c.rowspan - 1, span));
                let merge = if c.rowspan > 1 { "<w:vMerge w:val=\"restart\"/>" } else { "" };
                let bg = c.bg.or_else(|| if head && r > 0 { Some("F5F5F5".into()) } else { band.clone() });
                let tc = tc_props(wide(span), span, merge, bg.as_deref(), &c.valign, c.border);
                let mut fmt = c.fmt;
                fmt.bold |= head;
                let mut a = env.a.clone();
                if !c.align.is_empty() {
                    a.insert("align".into(), c.align);
                }
                let mut x = self.blocks(&c.kids, &Env { style: Some("TableText"), a, fmt, foreign: env.foreign, ..Env::default() });
                if !x.ends_with("</w:p>") {
                    x.push_str(EMPTY); // a cell ends with a paragraph
                }
                o.push_str(&format!("<w:tc>{tc}{x}</w:tc>"));
                col += span;
            }
            o.push_str("</w:tr>");
        }
        self.page_break = false; // no page starts inside a table
        o + "</w:tbl>"
    }

    /// Header or footer: `left | center | right`, one part is centered, two are left and right.
    fn running(&self, tpl: &str, title: &str) -> String {
        let parts: Vec<&str> = tpl.split('|').map(str::trim).collect();
        let stop = |kind: &str, at: f64| format!("<w:tab w:val=\"{kind}\" w:pos=\"{at:.0}\"/>");
        let right = stop("right", self.width);
        let props = match parts.len() {
            1 => "<w:jc w:val=\"center\"/>".to_string(),
            2 => format!("<w:tabs>{right}</w:tabs>"),
            _ => format!("<w:tabs>{}{right}</w:tabs>", stop("center", self.width / 2.0)),
        };
        let mut o = String::new();
        for (i, part) in parts.iter().enumerate() {
            o.push_str(if i > 0 { "<w:r><w:tab/></w:r>" } else { "" });
            let mut rest = *part;
            while !rest.is_empty() {
                let known = [("{pages}", "NUMPAGES", "1"), ("{page}", "PAGE", "1"), ("{title}", "TITLE", title)];
                let next = known.iter().filter_map(|k| rest.find(k.0).map(|at| (at, k))).min_by_key(|x| x.0);
                let (at, len, x) = next.map(|(at, k)| (at, k.0.len(), field(k.1, &plain_run(k.2)))).unwrap_or((rest.len(), 0, String::new()));
                if at > 0 {
                    o.push_str(&plain_run(&rest[..at]));
                }
                o.push_str(&x);
                rest = &rest[at + len..];
            }
        }
        format!("<w:p><w:pPr><w:pStyle w:val=\"HeaderFooter\"/>{props}</w:pPr>{o}</w:p>")
    }
}

/// The least a cell can hold.
const EMPTY: &str = "<w:p><w:pPr><w:pStyle w:val=\"TableText\"/></w:pPr></w:p>";

/// Columns the rows need, with cells that reach down from the rows above.
fn grid_width(rows: &[(bool, Vec<Cell>)]) -> usize {
    let mut above: Vec<usize> = vec![];
    let mut most = 0;
    for (_, row) in rows {
        let mut col = 0;
        for c in row {
            while above.get(col).is_some_and(|n| *n > 0) {
                col += 1;
            }
            let end = col + c.colspan;
            above.resize(above.len().max(end), 0);
            above[col..end].fill(c.rowspan); // one is taken off below
            col = end;
        }
        most = most.max(above.iter().rposition(|n| *n > 0).map_or(0, |i| i + 1));
        above.iter_mut().for_each(|n| *n = n.saturating_sub(1));
    }
    most
}

fn tc_props(width: f64, span: usize, merge: &str, bg: Option<&str>, valign: &str, border: bool) -> String {
    let mut o = format!("<w:tcPr><w:tcW w:w=\"{width:.0}\" w:type=\"dxa\"/>");
    if span > 1 {
        o.push_str(&format!("<w:gridSpan w:val=\"{span}\"/>"));
    }
    o.push_str(merge);
    if border {
        let side = |s: &str| format!("<w:{s} w:val=\"single\" w:sz=\"8\" w:space=\"0\" w:color=\"000000\"/>");
        o.push_str(&format!("<w:tcBorders>{}</w:tcBorders>", ["top", "left", "bottom", "right"].map(side).concat()));
    }
    if let Some(bg) = bg {
        o.push_str(&format!("<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{bg}\"/>"));
    }
    let v = match valign {
        "middle" => "center",
        "bottom" => "bottom",
        _ => "",
    };
    if !v.is_empty() {
        o.push_str(&format!("<w:vAlign w:val=\"{v}\"/>"));
    }
    o + "</w:tcPr>"
}

fn pipe_cell(n: &Node) -> Cell {
    let align = if let Node::Cell { align, .. } = n { align.clone() } else { String::new() };
    let kids = if n.kids().is_empty() { vec![] } else { vec![Node::para(n.kids().to_vec())] };
    Cell { align, kids, ..rich_cell(&Node::Item { checked: None, c: vec![] }) }
}

fn rich_cell(n: &Node) -> Cell {
    let mut kids = n.kids().to_vec();
    let a = html::cell_attrs(&mut kids);
    let span = |k: &str| attr(&a, k).parse::<usize>().unwrap_or(1).clamp(1, 1000);
    Cell {
        colspan: span("colspan"),
        rowspan: span("rowspan"),
        align: attr(&a, "align").into(),
        valign: attr(&a, "valign").into(),
        bg: a.get("bg").and_then(|v| hex(v)),
        border: false,
        fmt: Fmt::default().with(&a.iter().filter(|(k, _)| *k != "bg").map(|(k, v)| (k.clone(), v.clone())).collect(), 11.0),
        kids,
    }
}

/// `css`: what `CellStyles` says about the cell.
fn sheet_cell(v: &str, num: bool, css: &str) -> Cell {
    let look: HashMap<&str, &str> = css.split(';').filter_map(|p| p.split_once(':')).collect();
    let get = |k: &str| look.get(k).copied().unwrap_or("");
    let fmt = Fmt { bold: get("font-weight") == "700", italic: get("font-style") == "italic", color: hex(get("color")), ..Fmt::default() };
    let align = if get("text-align").is_empty() && num { "right" } else { get("text-align") };
    let kids = if v.is_empty() { vec![] } else { vec![Node::para(vec![Node::str(v)])] };
    Cell { colspan: 1, rowspan: 1, align: align.into(), valign: String::new(), bg: hex(get("background")), border: !get("border").is_empty(), fmt, kids }
}

// ── formulas ──

/// LaTeX as text people can read: `\frac{a}{b}` → `a/b`, `\alpha` → `α`, `x^{2}` → `x^2`.
fn readable(tex: &str, depth: usize) -> String {
    const SIGNS: &str = "alpha α beta β gamma γ delta δ epsilon ε varepsilon ε zeta ζ eta η theta θ iota ι kappa κ lambda λ mu μ nu ν xi ξ pi π rho ρ sigma σ tau τ upsilon υ phi φ varphi φ chi χ psi ψ omega ω Gamma Γ Delta Δ Theta Θ Lambda Λ Xi Ξ Pi Π Sigma Σ Phi Φ Psi Ψ Omega Ω \
        times × cdot · div ÷ pm ± mp ∓ leq ≤ le ≤ geq ≥ ge ≥ neq ≠ ne ≠ approx ≈ equiv ≡ sim ∼ propto ∝ infty ∞ partial ∂ nabla ∇ sum ∑ prod ∏ int ∫ iint ∬ oint ∮ in ∈ notin ∉ subset ⊂ subseteq ⊆ cup ∪ cap ∩ emptyset ∅ forall ∀ exists ∃ neg ¬ land ∧ lor ∨ to → rightarrow → leftarrow ← Rightarrow ⇒ Leftrightarrow ⇔ mapsto ↦ ldots … cdots ⋯ dots … circ ∘ degree ° angle ∠ perp ⊥ parallel ∥ backslash \\";
    if depth > 40 {
        return tex.to_string();
    }
    let mut o = String::new();
    let mut rest = tex;
    // the next group `{…}`, command or character
    fn group(s: &str) -> (&str, &str) {
        let s = s.trim_start();
        if !s.starts_with('{') {
            let n = if let Some(c) = s.strip_prefix('\\') {
                1 + c.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(c.len()).max(c.chars().next().map_or(0, char::len_utf8))
            } else {
                s.chars().next().map_or(0, char::len_utf8)
            };
            return s.split_at(n);
        }
        let mut open = 0;
        for (i, c) in s.char_indices() {
            open += (c == '{') as i32 - (c == '}') as i32;
            if open == 0 {
                return (&s[1..i], &s[i + 1..]);
            }
        }
        (&s[1..], "")
    }
    let short = |s: String| if s.chars().all(char::is_alphanumeric) { s } else { format!("({s})") };
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        match c {
            '{' | '}' => {}
            '&' | '~' => o.push(' '),
            '^' | '_' => {
                let (g, r) = group(rest);
                o.push(c);
                o.push_str(&short(readable(g, depth + 1)));
                rest = r;
            }
            '\\' => {
                let n = rest.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(rest.len());
                let (name, r) = rest.split_at(n);
                rest = r;
                match name {
                    "" => {
                        let sign = rest.chars().next().unwrap_or('\\');
                        rest = &rest[rest.chars().next().map_or(0, char::len_utf8)..];
                        match sign {
                            '\\' => o.push_str("; "),
                            ',' | ';' | ':' | ' ' => o.push(' '),
                            '!' => {}
                            sign => o.push(sign),
                        }
                    }
                    "frac" | "dfrac" | "tfrac" => {
                        let (a, r) = group(rest);
                        let (b, r) = group(r);
                        o.push_str(&format!("{}/{}", short(readable(a, depth + 1)), short(readable(b, depth + 1))));
                        rest = r;
                    }
                    "sqrt" => {
                        let (n, r) = rest.strip_prefix('[').and_then(|r| r.split_once(']')).unwrap_or(("", rest));
                        let (g, r) = group(r);
                        let n = if n.is_empty() { n.to_string() } else { format!("^{}", short(readable(n, depth + 1))) };
                        o.push_str(&format!("{n}√{}", short(readable(g, depth + 1))));
                        rest = r;
                    }
                    "left" | "right" => rest = rest.strip_prefix('.').unwrap_or(rest),
                    "begin" | "end" => rest = group(rest).1,
                    "quad" | "qquad" => o.push(' '),
                    name => {
                        let sign = SIGNS.split_whitespace().collect::<Vec<_>>().chunks(2).find(|p| p[0] == name).map(|p| p[1]);
                        let font = matches!(
                            name,
                            "text" | "mathrm" | "mathbf" | "mathit" | "mathbb" | "mathcal" | "operatorname" | "limits" | "displaystyle" | "big" | "Big"
                        );
                        o.push_str(sign.unwrap_or(if font { "" } else { name }));
                        if font {
                            rest = rest.strip_prefix(' ').unwrap_or(rest);
                        }
                    }
                }
            }
            c => o.push(c),
        }
    }
    o
}

// ── the other parts ──

fn core_props(meta: &BTreeMap<String, String>) -> String {
    let get = |k: &str| esc(meta.get(k).map_or("", String::as_str));
    format!(
        "{XML}<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:title>{}</dc:title><dc:creator>{}</dc:creator><cp:keywords>{}</cp:keywords><dc:description>{}</dc:description></cp:coreProperties>",
        get("title"),
        get("author"),
        get("keywords"),
        get("description")
    )
}

/// One definition per kind of marker, one list per list of the document, which starts at its own number.
fn numbering(lists: &[(String, u64, usize)]) -> String {
    let mut kinds: Vec<&str> = lists.iter().map(|l| l.0.as_str()).collect();
    kinds.sort_unstable();
    kinds.dedup();
    let level = |marker: &str, i: usize| {
        let c = marker.chars().find(char::is_ascii_alphanumeric);
        let fmt = match c {
            None => "bullet",
            Some('a') => "lowerLetter",
            Some('A') => "upperLetter",
            Some('i') => "lowerRoman",
            Some('I') => "upperRoman",
            Some(_) => "decimal",
        };
        let text = c.map_or(["•", "◦", "▪"][i % 3].to_string(), |c| marker.replacen(c, &format!("%{}", i + 1), 1));
        format!(
            "<w:lvl w:ilvl=\"{i}\"><w:start w:val=\"1\"/><w:numFmt w:val=\"{fmt}\"/><w:lvlText w:val=\"{}\"/><w:lvlJc w:val=\"left\"/><w:pPr><w:ind w:left=\"{}\" w:hanging=\"360\"/></w:pPr></w:lvl>",
            esc(&text),
            (i + 1) * 360
        )
    };
    let mut o: String = kinds
        .iter()
        .enumerate()
        .map(|(k, m)| {
            format!(
                "<w:abstractNum w:abstractNumId=\"{k}\"><w:multiLevelType w:val=\"hybridMultilevel\"/>{}</w:abstractNum>",
                (0..9).map(|i| level(m, i)).collect::<String>()
            )
        })
        .collect();
    for (i, (marker, start, lvl)) in lists.iter().enumerate() {
        let kind = kinds.iter().position(|k| k == marker).unwrap_or(0);
        let start = (*start).min(i32::MAX as u64);
        o.push_str(&format!(
            "<w:num w:numId=\"{}\"><w:abstractNumId w:val=\"{kind}\"/><w:lvlOverride w:ilvl=\"{lvl}\"><w:startOverride w:val=\"{start}\"/></w:lvlOverride></w:num>",
            i + 1
        ));
    }
    root("numbering", &o)
}

/// The look of the document's theme, as far as Word styles go.
fn styles(meta: &BTreeMap<String, String>, base: f64) -> String {
    let get = |k: &str| meta.get(k).map_or("", String::as_str);
    let (text, heads, accent) = match get("theme") {
        "classic" => ("Georgia", "Georgia", None),
        "report" => ("Segoe UI", "Georgia", Some("1A5FB4")),
        "modern" | "slides" => ("Segoe UI", "Segoe UI", Some("1A5FB4")),
        _ => ("Calibri", "Calibri", None),
    };
    let text = family(get("font")).unwrap_or(text.into());
    let heads = family(get("headings-font")).unwrap_or(if get("font").is_empty() { heads.into() } else { text.clone() });
    let color = hex(get("text-color")).map(|c| format!("<w:color w:val=\"{c}\"/>")).unwrap_or_default();
    let lang = if get("lang").is_empty() { "en" } else { get("lang") };
    let fonts = |f: &str| format!("<w:rFonts w:ascii=\"{0}\" w:hAnsi=\"{0}\" w:cs=\"{0}\"/>", esc(f));
    let size = |f: f64| format!("<w:sz w:val=\"{0:.0}\"/><w:szCs w:val=\"{0:.0}\"/>", base * f * 2.0);
    let accent = accent.map(|c| format!("<w:color w:val=\"{c}\"/>")).unwrap_or_default();
    let style = |id: &str, name: &str, ppr: &str, rpr: &str| {
        format!(
            "<w:style w:type=\"paragraph\" w:styleId=\"{id}\"><w:name w:val=\"{name}\"/><w:basedOn w:val=\"Normal\"/><w:qFormat/><w:pPr>{ppr}</w:pPr><w:rPr>{rpr}</w:rPr></w:style>"
        )
    };
    let mut o = format!(
        "<w:docDefaults><w:rPrDefault><w:rPr>{}{}<w:lang w:val=\"{}\"/></w:rPr></w:rPrDefault><w:pPrDefault/></w:docDefaults>\
         <w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/><w:qFormat/><w:pPr><w:spacing w:after=\"{:.0}\" w:line=\"288\" w:lineRule=\"auto\"/></w:pPr><w:rPr>{color}</w:rPr></w:style>",
        fonts(&text),
        size(1.0),
        esc(lang),
        base * 16.0
    );
    for (i, f) in [2.0, 1.5, 1.2, 1.0, 1.0, 1.0].iter().enumerate() {
        let ppr = format!(
            "<w:keepNext/><w:keepLines/><w:spacing w:before=\"{:.0}\" w:after=\"{:.0}\" w:line=\"264\" w:lineRule=\"auto\"/><w:outlineLvl w:val=\"{i}\"/>",
            base * f * 20.0,
            base * f * 9.0
        );
        o.push_str(&style(
            &format!("Heading{}", i + 1),
            &format!("heading {}", i + 1),
            &ppr,
            &format!("{}<w:b/><w:bCs/>{}{}", fonts(&heads), if i < 2 { &accent } else { "" }, size(*f)),
        ));
        let ppr = format!("<w:spacing w:after=\"60\"/><w:ind w:left=\"{}\"/>", i * 220);
        o.push_str(&style(&format!("TOC{}", i + 1), &format!("toc {}", i + 1), &ppr, ""));
    }
    let tight = "<w:spacing w:after=\"0\" w:line=\"264\" w:lineRule=\"auto\"/>";
    let boxed =
        |sides: &[&str], c: &str| sides.iter().map(|s| format!("<w:{s} w:val=\"single\" w:sz=\"6\" w:space=\"6\" w:color=\"{c}\"/>")).collect::<String>();
    o.push_str(&style("Title", "Title", "<w:spacing w:after=\"80\" w:line=\"264\" w:lineRule=\"auto\"/>", &(fonts(&heads) + &size(2.4))));
    o.push_str(&style("Subtitle", "Subtitle", "<w:spacing w:after=\"280\"/>", &format!("<w:color w:val=\"595959\"/>{}", size(1.3))));
    o.push_str(&style("ListParagraph", "List Paragraph", "<w:spacing w:after=\"60\"/>", ""));
    o.push_str(&style("Quote", "Quote", &format!("<w:pBdr>{}</w:pBdr><w:ind w:left=\"280\"/>", boxed(&["left"], "1A5FB4")), "<w:color w:val=\"595959\"/>"));
    o.push_str(&style(
        "SourceCode",
        "Source Code",
        "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"F5F5F5\"/><w:spacing w:line=\"252\" w:lineRule=\"auto\"/>",
        &(fonts("Courier New") + &size(0.9)),
    ));
    o.push_str(&style("Caption", "caption", "<w:spacing w:before=\"80\"/>", &format!("<w:color w:val=\"595959\"/>{}", size(0.9))));
    o.push_str(&style("TableText", "Table Text", tight, ""));
    o.push_str(&style("TextBox", "Text Box", &format!("<w:pBdr>{}</w:pBdr>", boxed(&["top", "left", "bottom", "right"], "7F7F7F")), ""));
    o.push_str(&style("SpeakerNotes", "Speaker Notes", "", "<w:i/><w:iCs/><w:color w:val=\"595959\"/>"));
    o.push_str(&style("HeaderFooter", "header and footer", tight, &format!("<w:color w:val=\"595959\"/>{}", size(9.0 / base))));
    o.push_str(&style("FootnoteText", "footnote text", tight, &size(0.9)));
    o.push_str(
        "<w:style w:type=\"character\" w:styleId=\"FootnoteReference\"><w:name w:val=\"footnote reference\"/><w:rPr><w:vertAlign w:val=\"superscript\"/></w:rPr></w:style>\
         <w:style w:type=\"character\" w:styleId=\"Hyperlink\"><w:name w:val=\"Hyperlink\"/><w:rPr><w:color w:val=\"1A5FB4\"/><w:u w:val=\"single\"/></w:rPr></w:style>",
    );
    o.push_str(
        "<w:style w:type=\"table\" w:styleId=\"Grid\"><w:name w:val=\"Writy Table\"/><w:tblStylePr w:type=\"firstRow\"><w:tcPr><w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"F5F5F5\"/></w:tcPr></w:tblStylePr></w:style>",
    );
    root("styles", &o)
}
