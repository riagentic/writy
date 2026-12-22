//! DOCX → XAST. Structure, styles, lists, tables (merged cells), images, links,
//! footnotes, comments, tracked changes, headers/footers and page setup.
use crate::ast::{Attrs, Node};
use crate::html::Att;
use crate::imp::{self, Cell, Imported, ListPara, Run, Style};
use crate::xml::{El, X};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Read;

/// A numbered list (`w:num`). Lists of one abstract definition count on together, unless a level says it starts over.
struct Num {
    abs: String,
    levels: HashMap<usize, Level>,
}

#[derive(Clone)]
struct Level {
    fmt: String,
    start: u64,
    restarts: bool,
}

#[derive(Default, Clone)]
struct StyleInfo {
    name: String,
    based_on: Option<String>,
    outline: Option<u8>,
    num: Option<(String, usize)>,
    ppr: Option<El>,
    rpr: Option<El>,
}

type Rels = HashMap<String, (String, String)>; // id → (type, target)

struct Ctx {
    rels: Rels, // of the part being read
    styles: HashMap<String, StyleInfo>,
    def_style: String, // the paragraph style of text without one
    nums: HashMap<String, Num>,
    next: HashMap<String, Vec<Option<u64>>>, // abstract list → next number, per level
    begun: HashSet<(String, usize)>,         // list levels that did start over
    files: HashMap<String, Vec<u8>>,
    atts: Vec<Att>,
    att_of: HashMap<String, String>,
    comments: HashMap<String, Attrs>,
    open: Vec<String>,                // comments whose range goes on here, also across paragraphs
    shown: HashSet<String>,           // comments some text carries
    sections: VecDeque<bool>,         // per section break: does the next section start on a new page?
    anchors: HashMap<String, String>, // bookmark → id of its paragraph
    linked: HashSet<String>,          // ids some link goes to
    notes: Vec<Node>,
    def_size: Option<String>,
    def_font: Option<String>,
}

/// Decompressed size a document may have (zip bombs).
pub const MAX_UNZIPPED: u64 = 512 << 20;

pub fn zip_files(bytes: &[u8], max: u64) -> Result<HashMap<String, Vec<u8>>, String> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| format!("not a DOCX/ODT package: {e}"))?;
    let mut out = HashMap::new();
    let mut left = max;
    for i in 0..z.len() {
        let f = z.by_index(i).map_err(|e| e.to_string())?;
        let mut b = vec![];
        let name = f.name().to_string();
        f.take(left + 1).read_to_end(&mut b).map_err(|e| e.to_string())?;
        left = left.checked_sub(b.len() as u64).ok_or_else(|| format!("the document unpacks to more than {} MB", max >> 20))?;
        out.insert(name, b);
    }
    Ok(out)
}

fn xml_of(files: &HashMap<String, Vec<u8>>, name: &str) -> Option<El> {
    files.get(name).and_then(|b| imp::xml(&String::from_utf8_lossy(b)).ok())
}

fn rels_of(files: &HashMap<String, Vec<u8>>, part: &str) -> Rels {
    let (dir, name) = part.rsplit_once('/').unwrap_or(("", part));
    let of = |e: &El, k: &str| e.attr(k).unwrap_or("").to_string();
    xml_of(files, format!("{dir}/_rels/{name}.rels").trim_start_matches('/'))
        .map(|r| r.children("Relationship").map(|e| (of(e, "Id"), (of(e, "Type"), of(e, "Target")))).collect())
        .unwrap_or_default()
}

/// Package path of a relationship target, seen from the `word` folder.
fn path_of(target: &str) -> String {
    match (target.strip_prefix('/'), target.strip_prefix("../")) {
        (Some(t), _) | (_, Some(t)) => t.to_string(),
        _ => format!("word/{target}"),
    }
}

/// The part a relationship of this kind (`styles`, `comments` …) names, else the usual one.
fn part_of(rels: &Rels, kind: &str) -> String {
    let hit = rels.values().find(|(t, _)| t.rsplit('/').next() == Some(kind));
    hit.map(|(_, t)| path_of(t)).unwrap_or_else(|| format!("word/{kind}.xml"))
}

const EMU_PER_MM: f64 = 36000.0;
const TWIP_PER_MM: f64 = 56.692_913;

fn on(e: Option<&El>) -> bool {
    e.is_some_and(|e| !matches!(e.attr("w:val"), Some("0" | "false" | "off" | "none")))
}

impl Ctx {
    fn style_chain(&self, id: &str) -> Vec<&StyleInfo> {
        let mut v = vec![];
        let mut cur = self.styles.get(id);
        while let Some(s) = cur {
            v.push(s);
            if v.len() > 10 {
                break;
            }
            cur = s.based_on.as_ref().and_then(|b| self.styles.get(b));
        }
        v
    }

    fn heading_level(&self, style: &str, ppr: Option<&El>) -> Option<u8> {
        if let Some(l) = ppr.and_then(|p| p.val("w:outlineLvl", "w:val")).and_then(|v| v.parse::<u8>().ok())
            && l < 9
        {
            return Some((l + 1).min(6));
        }
        for s in self.style_chain(style) {
            if let Some(d) = s.name.to_lowercase().strip_prefix("heading ").and_then(|d| d.trim().parse::<u8>().ok()) {
                return Some(d.clamp(1, 6));
            }
            if let Some(l) = s.outline {
                return (l < 9).then_some((l + 1).min(6)); // 9 = body text
            }
        }
        None
    }

    /// The look of normal text belongs to the theme here, so these styles give no fonts, sizes and distances of their own.
    fn is_body(&self, s: &StyleInfo) -> bool {
        let n = s.name.to_lowercase();
        const BODY: &[&str] = &[
            "normal",
            "body text",
            "text body",
            "default paragraph style",
            "list paragraph",
            "table text",
            "table contents",
            "table paragraph",
            "caption",
            "footnote text",
            "endnote text",
        ];
        BODY.contains(&n.as_str()) || self.styles.get(&self.def_style).is_some_and(|d| d.name == s.name)
    }

    /// Character formatting a paragraph style gives its text.
    fn style_look(&self, style: &str) -> Style {
        let mut s = Style::default();
        let chain = self.style_chain(style);
        chain.iter().rev().filter(|x| !self.is_body(x)).filter_map(|x| x.rpr.as_ref()).for_each(|r| self.apply(r, &mut s));
        s
    }

    /// Run properties on top of `s`.
    fn apply(&self, r: &El, s: &mut Style) {
        if let Some(b) = r.child("w:b") {
            s.strong = on(Some(b));
        }
        if let Some(i) = r.child("w:i") {
            s.emph = on(Some(i));
        }
        // plain underline and strike-through; tracked ones stay
        let line = |on: bool, x: &mut Option<Attrs>| {
            if on {
                x.get_or_insert_with(Attrs::new);
            } else if x.as_ref().is_some_and(Attrs::is_empty) {
                *x = None;
            }
        };
        if let Some(u) = r.child("w:u") {
            line(on(Some(u)), &mut s.ins);
        }
        if let Some(k) = r.child("w:strike").or_else(|| r.child("w:dstrike")) {
            line(on(Some(k)), &mut s.del);
        }
        let raised = r.val("w:position", "w:val").and_then(|v| v.parse::<i32>().ok()).unwrap_or(0);
        match r.val("w:vertAlign", "w:val") {
            Some("superscript") => (s.sup, s.sub) = (true, false),
            Some("subscript") => (s.sup, s.sub) = (false, true),
            Some(_) => (s.sup, s.sub) = (false, false),
            None if raised != 0 => (s.sup, s.sub) = (raised > 0, raised < 0),
            None => {}
        }
        if let Some(h) = r.child("w:highlight") {
            s.mark = h.attr("w:val") != Some("none");
        }
        let mut set = |k: &str, v: &str, plain: bool, css: String| {
            if !v.is_empty() && !plain {
                s.span.insert(k.into(), css);
            } else if !v.is_empty() {
                s.span.remove(k);
            }
        };
        let get = |c: &str, k: &str| r.val(c, k).unwrap_or("");
        let (c, f) = (get("w:color", "w:val"), get("w:shd", "w:fill"));
        set("color", c, matches!(c, "auto" | "000000"), format!("#{}", c.to_lowercase()));
        set("bg", f, matches!(f, "auto" | "FFFFFF"), format!("#{}", f.to_lowercase()));
        if let Some(n) = r.val("w:sz", "w:val").filter(|_| !s.sup && !s.sub).and_then(|v| v.parse::<f64>().ok()) {
            set("size", "sz", r.val("w:sz", "w:val") == self.def_size.as_deref(), format!("{}pt", n / 2.0));
        }
        let font = get("w:rFonts", "w:ascii");
        if is_mono(font) {
            s.code = true;
        } else {
            set("font", font, Some(font) == self.def_font.as_deref(), font.to_string());
        }
    }

    fn style_named(&self, style: &str, pred: impl Fn(&str) -> bool) -> bool {
        self.style_chain(style).iter().any(|s| pred(&s.name.to_lowercase()))
    }

    fn list_of(&self, ppr: Option<&El>, style: &str) -> Option<(String, usize)> {
        if let Some(np) = ppr.and_then(|p| p.child("w:numPr")) {
            let id = np.val("w:numId", "w:val").unwrap_or("0").to_string();
            let lvl = np.val("w:ilvl", "w:val").and_then(|v| v.parse().ok()).unwrap_or(0);
            return (id != "0").then_some((id, lvl));
        }
        self.style_chain(style).iter().find_map(|s| s.num.clone()).filter(|(id, _)| id != "0")
    }

    /// Marker and number of the next item of this list.
    fn marker(&mut self, num: &str, lvl: usize) -> (String, u64) {
        let n = self.nums.get(num);
        let l = n.and_then(|n| n.levels.get(&lvl));
        let m = match l.map_or("bullet", |l| l.fmt.as_str()) {
            "bullet" | "none" => "-",
            "lowerLetter" => "a.",
            "upperLetter" => "A.",
            "lowerRoman" => "i.",
            "upperRoman" => "I.",
            _ => "1.",
        };
        let over = l.is_some_and(|l| l.restarts) && self.begun.insert((num.into(), lvl));
        let next = self.next.entry(n.map_or(num, |n| n.abs.as_str()).into()).or_default();
        next.resize(lvl + 1, None); // deeper levels start over
        let at = next[lvl].filter(|_| !over).unwrap_or(l.map_or(1, |l| l.start));
        next[lvl] = Some(at.saturating_add(1));
        (m.into(), if m == "-" { 1 } else { at })
    }

    /// Address of a link to a bookmark: the id of the paragraph that holds it.
    fn anchor(&mut self, name: &str) -> String {
        let id = self.anchors.get(name).cloned().unwrap_or_else(|| name.to_string());
        self.linked.insert(id.clone());
        format!("#{id}")
    }

    /// Where a HYPERLINK or REF field goes.
    fn field_link(&mut self, instr: &str) -> Option<String> {
        let t = instr.trim();
        if let Some(rest) = t.strip_prefix("HYPERLINK") {
            let (url, place) = rest.split_once("\\l").unwrap_or((rest, ""));
            let quoted = |s: &str| s.split('"').nth(1).unwrap_or("").to_string();
            let place = quoted(place);
            return match (quoted(url), place.is_empty()) {
                (u, true) => (!u.is_empty()).then_some(u),
                (u, false) if u.is_empty() => Some(self.anchor(&place)),
                (u, false) => Some(format!("{u}#{place}")),
            };
        }
        let mut words = t.split_whitespace();
        let to_text = words.next() == Some("REF") && t.contains("\\h");
        words.next().filter(|_| to_text).map(|name| self.anchor(name))
    }

    fn media(&mut self, rid: &str) -> Option<String> {
        let (_, target) = self.rels.get(rid)?.clone();
        if let Some(n) = self.att_of.get(&target) {
            return Some(n.clone());
        }
        let path = path_of(&target);
        let bytes = self.files.get(&path)?;
        let name = path.rsplit('/').next().unwrap_or("image").to_string();
        self.atts.push(imp::att(&name, bytes));
        self.att_of.insert(target, name.clone());
        Some(name)
    }
}

pub fn import(bytes: &[u8]) -> Result<Imported, String> {
    let files = zip_files(bytes, MAX_UNZIPPED)?;
    // usually word/document.xml, but Word on the web names it word/document2.xml
    let main = rels_of(&files, "").into_values().find(|(t, _)| t.ends_with("/officeDocument")).map(|(_, t)| t.trim_start_matches('/').to_string());
    let main = main.filter(|m| files.contains_key(m)).unwrap_or_else(|| "word/document.xml".into());
    let doc = files.get(&main).ok_or("word/document.xml missing — not a Word document")?;
    let doc = imp::xml(&String::from_utf8_lossy(doc))?;
    let body = doc.child("w:body").ok_or("document body missing")?;
    let rels = rels_of(&files, &main);
    let part = |kind: &str| part_of(&rels, kind);
    let (styles_x, numbering_x, comments_x) = (part("styles"), part("numbering"), part("comments"));
    let notes_x = [(part("footnotes"), "w:footnote", ""), (part("endnotes"), "w:endnote", "e")];
    let mut ctx = Ctx {
        rels,
        styles: HashMap::new(),
        def_style: String::new(),
        nums: HashMap::new(),
        next: HashMap::new(),
        begun: HashSet::new(),
        files: HashMap::new(),
        atts: vec![],
        att_of: HashMap::new(),
        comments: HashMap::new(),
        open: vec![],
        shown: HashSet::new(),
        sections: section_breaks(body),
        anchors: anchors(body),
        linked: HashSet::new(),
        notes: vec![],
        def_size: None,
        def_font: None,
    };
    if let Some(st) = xml_of(&files, &styles_x) {
        if let Some(rpr) = st.child("w:docDefaults").and_then(|d| d.find("w:rPr")) {
            ctx.def_size = rpr.val("w:sz", "w:val").map(String::from);
            ctx.def_font = rpr.val("w:rFonts", "w:ascii").map(String::from);
        }
        for s in st.children("w:style") {
            let ppr = s.child("w:pPr");
            let id = s.attr("w:styleId").unwrap_or("").to_string();
            if s.attr("w:type") == Some("paragraph") && matches!(s.attr("w:default"), Some("1" | "true")) {
                ctx.def_style = id.clone();
                let own = |c: &str, k: &str| s.child("w:rPr").and_then(|r| r.val(c, k)).map(String::from);
                ctx.def_size = own("w:sz", "w:val").or(ctx.def_size.take());
                ctx.def_font = own("w:rFonts", "w:ascii").or(ctx.def_font.take());
            }
            ctx.styles.insert(
                id,
                StyleInfo {
                    name: s.val("w:name", "w:val").unwrap_or("").to_string(),
                    based_on: s.val("w:basedOn", "w:val").map(String::from),
                    outline: ppr.and_then(|p| p.val("w:outlineLvl", "w:val")).and_then(|v| v.parse().ok()),
                    num: ppr
                        .and_then(|p| p.child("w:numPr"))
                        .map(|np| (np.val("w:numId", "w:val").unwrap_or("0").to_string(), np.val("w:ilvl", "w:val").and_then(|v| v.parse().ok()).unwrap_or(0))),
                    ppr: ppr.cloned(),
                    rpr: s.child("w:rPr").cloned(),
                },
            );
        }
    }
    if let Some(nx) = xml_of(&files, &numbering_x) {
        let level = |l: &El, i: usize| {
            let fmt = l.val("w:numFmt", "w:val").unwrap_or("bullet").to_string();
            let start = l.val("w:start", "w:val").and_then(|v| v.parse().ok()).unwrap_or(1);
            (l.attr("w:ilvl").and_then(|v| v.parse().ok()).unwrap_or(i), Level { fmt, start, restarts: false })
        };
        let abs: HashMap<&str, HashMap<usize, Level>> = nx
            .children("w:abstractNum")
            .map(|a| (a.attr("w:abstractNumId").unwrap_or(""), a.children("w:lvl").enumerate().map(|(i, l)| level(l, i)).collect()))
            .collect();
        for n in nx.children("w:num") {
            let Some((id, mut levels)) = n.val("w:abstractNumId", "w:val").and_then(|id| Some((id, abs.get(id)?.clone()))) else {
                continue;
            };
            for o in n.children("w:lvlOverride") {
                let i = o.attr("w:ilvl").and_then(|v| v.parse().ok()).unwrap_or(0);
                if let Some(l) = o.child("w:lvl") {
                    levels.insert(i, level(l, i).1);
                }
                if let (Some(l), Some(v)) = (levels.get_mut(&i), o.val("w:startOverride", "w:val").and_then(|v| v.parse().ok())) {
                    (l.start, l.restarts) = (v, true);
                }
            }
            ctx.nums.insert(n.attr("w:numId").unwrap_or("").to_string(), Num { abs: id.to_string(), levels });
        }
    }
    if let Some(cx) = xml_of(&files, &comments_x) {
        for c in cx.children("w:comment") {
            let mut a = Attrs::new();
            let text: Vec<String> = c.children("w:p").map(|p| p.text()).collect();
            a.insert("comment".into(), text.join(" ").trim().to_string());
            if let Some(au) = c.attr("w:author") {
                a.insert("by".into(), au.to_string());
            }
            if let Some(d) = c.attr("w:date") {
                a.insert("at".into(), d.chars().take(10).collect());
            }
            ctx.comments.insert(c.attr("w:id").unwrap_or("").to_string(), a);
        }
    }
    ctx.files = files;
    // footnotes / endnotes: their links and pictures are named in their own part
    for (file, tag, prefix) in &notes_x {
        if let Some(fx) = xml_of(&ctx.files, file) {
            let own = rels_of(&ctx.files, file);
            let rels = std::mem::replace(&mut ctx.rels, own);
            for f in fx.children(tag) {
                if f.attr("w:type").is_some_and(|t| t != "normal") {
                    continue;
                }
                let label = format!("{prefix}{}", f.attr("w:id").unwrap_or("0"));
                let c = blocks(&mut ctx, f);
                ctx.notes.push(Node::Footnote { label, c });
            }
            ctx.rels = rels;
        }
    }
    let mut out = blocks(&mut ctx, body);
    // page setup, headers, footers, properties
    let mut meta: Vec<(&str, String)> = vec![];
    if let Some(core) = xml_of(&ctx.files, "docProps/core.xml") {
        meta.push(("title", core.child("dc:title").map(|e| e.text()).unwrap_or_default()));
        meta.push(("author", core.child("dc:creator").map(|e| e.text()).unwrap_or_default()));
    }
    if let Some(sp) = body.child("w:sectPr") {
        if let Some(sz) = sp.child("w:pgSz") {
            let w = sz.attr("w:w").and_then(|v| v.parse::<f64>().ok()).unwrap_or(11906.0) / TWIP_PER_MM;
            let h = sz.attr("w:h").and_then(|v| v.parse::<f64>().ok()).unwrap_or(16838.0) / TWIP_PER_MM;
            let (name, land) = imp::page_name(w, h);
            meta.push(("page", name));
            if land {
                meta.push(("orientation", "landscape".into()));
            }
        }
        if let Some(m) = sp.child("w:pgMar") {
            let g = |k: &str| m.attr(k).and_then(|v| v.parse::<f64>().ok()).map(|t| format!("{:.0}mm", t / TWIP_PER_MM)).unwrap_or_else(|| "25mm".into());
            meta.push(("margin", format!("{} {} {} {}", g("w:top"), g("w:right"), g("w:bottom"), g("w:left"))));
        }
        for (tag, key) in [("w:headerReference", "header"), ("w:footerReference", "footer")] {
            // a section without its own goes on with the one before
            if let Some(r) =
                sections(body).iter().rev().find_map(|sp| sp.children(tag).find(|r| r.attr("w:type") == Some("default"))).and_then(|r| r.attr("r:id"))
                && let Some((_, target)) = ctx.rels.get(r)
                && let Some(hx) = xml_of(&ctx.files, &path_of(target))
            {
                let t = hf_text(&ctx, &hx);
                if !t.trim().is_empty() {
                    meta.push((key, t));
                }
            }
        }
    }
    if let Some(m) = imp::meta_block(&meta) {
        out.insert(0, m);
    }
    out.extend(std::mem::take(&mut ctx.notes));
    out.iter_mut().for_each(|n| drop_ids(n, &ctx.linked));
    Ok(Imported { doc: imp::cap_depth(Node::Doc { a: Attrs::new(), c: out }), atts: ctx.atts })
}

/// Ids nothing links to are only noise (Word leaves bookmarks everywhere).
fn drop_ids(n: &mut Node, linked: &HashSet<String>) {
    if let Some(a) = n.attrs_mut()
        && a.get("id").is_some_and(|id| !linked.contains(id))
    {
        a.remove("id");
    }
    n.kids_mut().into_iter().flatten().for_each(|k| drop_ids(k, linked));
}

/// Every bookmark → the first one of its paragraph, which gives the paragraph its id.
fn anchors(body: &El) -> HashMap<String, String> {
    let mut ps = vec![];
    body.find_all("w:p", &mut ps);
    let mut out = HashMap::new();
    for p in ps {
        let names = bookmarks(p);
        out.extend(names.iter().map(|n| (n.to_string(), names[0].to_string())));
    }
    out
}

fn bookmarks(p: &El) -> Vec<&str> {
    let mut b = vec![];
    p.find_all("w:bookmarkStart", &mut b);
    b.iter().filter_map(|b| b.attr("w:name")).filter(|n| *n != "_GoBack").collect() // where the last edit was
}

/// The section properties in order; the last ones are the body's own.
fn sections(e: &El) -> Vec<&El> {
    e.els().flat_map(|k| if k.name == "w:sectPr" { vec![k] } else { sections(k) }).collect()
}

/// A section says itself how it starts, so the break before it depends on the next one.
fn section_breaks(body: &El) -> VecDeque<bool> {
    let new_page = |s: &&El| !matches!(s.val("w:type", "w:val"), Some("continuous" | "nextColumn"));
    sections(body).iter().skip(1).map(new_page).collect()
}

/// Header/footer text: `left | center | right`, with PAGE / NUMPAGES fields as {page} / {pages}.
fn hf_text(ctx: &Ctx, e: &El) -> String {
    // also in tables and content controls (Word's own page numbers are in one)
    fn paras<'a>(e: &'a El, out: &mut Vec<&'a El>) {
        for k in e.els() {
            if k.name == "w:p" { out.push(k) } else { paras(k, out) }
        }
    }
    let mut ps = vec![];
    paras(e, &mut ps);
    let mut parts: Vec<(&El, String)> = ps
        .into_iter()
        .map(|p| {
            let mut s = String::new();
            walk_hf(p, &mut s, &mut None);
            (p, s)
        })
        .collect();
    parts.retain(|(_, s)| !s.trim().is_empty());
    match parts.as_slice() {
        [(p, s)] => hf_place(ctx, p, s),
        _ => parts.iter().map(|(_, s)| s.split('\t').map(str::trim).filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" | ")).collect::<Vec<_>>().join(" | "),
    }
}

/// The text of a header with a single paragraph, put left, center or right by its tabs or its alignment.
fn hf_place(ctx: &Ctx, p: &El, s: &str) -> String {
    let ppr = p.child("w:pPr");
    let from = ctx.sources(ppr, ppr.and_then(|p| p.val("w:pStyle", "w:val")).unwrap_or(""));
    let mut parts: Vec<&str> = s.split('\t').map(str::trim).collect();
    if parts.len() == 1 {
        return match find(&from, "w:jc", "w:val") {
            Some("center") => parts[0].to_string(),
            Some("right" | "end") => format!("| {}", parts[0]),
            _ => format!("{} |", parts[0]),
        };
    }
    let centered = from.iter().filter_map(|x| x.child("w:tabs")).any(|t| t.children("w:tab").any(|t| t.attr("w:val") == Some("center")));
    if parts.len() == 2 && centered {
        parts.push("");
    }
    parts.join(" | ")
}

/// `field`: the instruction of an open field, until its result starts.
fn walk_hf(e: &El, s: &mut String, field: &mut Option<(String, bool)>) {
    let known = |instr: &str| match instr.split_whitespace().next().unwrap_or("").to_uppercase().as_str() {
        "NUMPAGES" | "SECTIONPAGES" => Some("{pages}"),
        "PAGE" => Some("{page}"),
        "TITLE" => Some("{title}"),
        _ => None,
    };
    for k in e.els() {
        match k.name.as_str() {
            "w:fldSimple" => match known(k.attr("w:instr").unwrap_or("")) {
                Some(v) => s.push_str(v),
                None => walk_hf(k, s, field),
            },
            "w:fldChar" => match (k.attr("w:fldCharType"), field.as_ref()) {
                (Some("begin"), _) => *field = Some((String::new(), true)),
                (kind, Some((instr, true))) => {
                    let v = known(instr);
                    s.push_str(v.unwrap_or(""));
                    // the result of a field known here is replaced
                    *field = (v.is_some() && kind == Some("separate")).then(|| (String::new(), false));
                }
                _ => *field = None,
            },
            "w:instrText" => {
                if let Some((instr, true)) = field {
                    instr.push_str(&k.text());
                }
            }
            "w:t" if field.is_none() => s.push_str(&k.text()),
            "w:tab" => s.push('\t'),
            "w:ptab" => {
                let to = if k.attr("w:alignment") == Some("right") { 2 } else { 1 };
                (s.matches('\t').count()..to).for_each(|_| s.push('\t'));
            }
            "w:pPr" => {} // its tab stops are no tabs
            _ => walk_hf(k, s, field),
        }
    }
}

// ── block level ──

enum Pending {
    None,
    List(Vec<ListPara>),
    Quote(Vec<Node>),
    Code(Vec<String>),
}

fn flush(p: &mut Pending, out: &mut Vec<Node>) {
    match std::mem::replace(p, Pending::None) {
        Pending::List(items) => out.extend(imp::nest_lists(items)),
        Pending::Quote(c) => out.push(Node::Blockquote { a: Attrs::new(), c }),
        Pending::Code(lines) => out.push(Node::Code { a: Attrs::new(), lang: String::new(), s: lines.join("\n") + "\n" }),
        Pending::None => {}
    }
}

fn blocks(ctx: &mut Ctx, parent: &El) -> Vec<Node> {
    let mut out = vec![];
    let mut pend = Pending::None;
    for e in parent.els() {
        match e.name.as_str() {
            "w:p" => paragraph(ctx, e, &mut pend, &mut out),
            "w:commentRangeStart" | "w:commentRangeEnd" => comment_range(ctx, e),
            "w:tbl" => {
                flush(&mut pend, &mut out);
                out.push(table(ctx, e));
            }
            "w:sdt" => {
                flush(&mut pend, &mut out);
                match e.child("w:sdtContent") {
                    Some(c) if e.child("w:sdtPr").and_then(|p| p.find("w:docPartGallery")).is_some_and(|g| g.attr("w:val") == Some("Table of Contents")) => {
                        out.extend(contents(ctx, c));
                    }
                    Some(c) => out.extend(blocks(ctx, c)),
                    None => {}
                }
            }
            "w:customXml" | "w:ins" | "w:smartTag" => {
                flush(&mut pend, &mut out);
                out.extend(blocks(ctx, e));
            }
            "mc:AlternateContent" => {
                flush(&mut pend, &mut out);
                if let Some(c) = alternate(e) {
                    out.extend(blocks(ctx, c));
                }
            }
            _ => {}
        }
    }
    flush(&mut pend, &mut out);
    // Word wants a paragraph after a last table
    let blank = |n: &Node| matches!(n, Node::Para { a, c } if a.is_empty() && matches!(c.as_slice(), [Node::Str { s }] if s == "\u{a0}"));
    let table = |n: &Node| matches!(n, Node::Table { .. }) || matches!(n, Node::Div { class, .. } if class == "table");
    if let [.., t, last] = out.as_slice()
        && table(t)
        && blank(last)
    {
        out.pop();
    }
    out
}

/// A paragraph, taken apart at its page breaks.
fn paragraph(ctx: &mut Ctx, e: &El, pend: &mut Pending, out: &mut Vec<Node>) {
    let ppr = e.child("w:pPr");
    let style = ppr.and_then(|p| p.val("w:pStyle", "w:val")).map(String::from).unwrap_or_else(|| ctx.def_style.clone());
    let from = |ctx: &Ctx, tag: &str| ctx.sources(ppr, &style).iter().find_map(|p| p.child(tag)).cloned();
    if on(from(ctx, "w:pageBreakBefore").as_ref()) {
        flush(pend, out);
        new_page(out);
    }
    let level = ctx.heading_level(&style, ppr);
    let is_code = level.is_none() && ctx.style_named(&style, |n| n.contains("code") || n.contains("preformatted") || n == "plain text");
    let is_quote = level.is_none() && ctx.style_named(&style, |n| n.contains("quot"));
    let class = ["title", "subtitle"].into_iter().find(|c| ctx.style_named(&style, |n| n == *c));
    let mut list = if level.is_none() && !is_code { ctx.list_of(ppr, &style) } else { None };
    // headings, quotes and code have their look from the theme
    let themed = level.is_some() || is_code || is_quote || class.is_some();
    let base = if themed { Style::default() } else { ctx.style_look(&style) };
    let mut a = align(&ctx.sources(ppr, &style));
    if list.is_none() {
        ctx.layout(ppr, &style, themed, &mut a); // lists get their indent from the list itself
    }
    if let Some(f) = ppr.and_then(|p| p.val("w:shd", "w:fill")).filter(|f| *f != "auto" && *f != "FFFFFF") {
        a.insert("bg".into(), format!("#{}", f.to_lowercase()));
    }
    if let Some(c) = class {
        a.insert("class".into(), c.into());
    }
    if let Some(id) = bookmarks(e).first().and_then(|b| ctx.anchors.get(*b)) {
        a.insert("id".into(), id.clone());
    }
    let ends_section = ppr.is_some_and(|p| p.child("w:sectPr").is_some());
    let (runs, extra) = para_runs(ctx, e, base);
    let pieces: Vec<&[Run]> = runs.split(is_break).collect();
    for (i, runs) in pieces.iter().enumerate() {
        if i > 0 {
            flush(pend, out);
            out.push(page_break());
        }
        let inl = trim_inl(imp::inlines(runs));
        if inl.is_empty() && (pieces.len() > 1 || ends_section) {
            continue; // only there to hold the break
        }
        if inl.is_empty() && list.is_none() && from(ctx, "w:pBdr").is_some_and(|b| b.els().any(|l| on(Some(l)))) {
            flush(pend, out);
            out.push(Node::Hr { a: Attrs::new() });
        } else if is_code {
            let line = Node::para(inl).text();
            if let Pending::Code(v) = pend {
                v.push(line);
            } else {
                flush(pend, out);
                *pend = Pending::Code(vec![line]);
            }
        } else if let Some((num, lvl)) = list.take() {
            let lvl = lvl.min(8); // Word has nine levels
            let (marker, start) = ctx.marker(&num, lvl);
            let (checked, inl) = if marker == "-" { checkbox(inl) } else { (None, inl) };
            let item = ListPara { level: lvl, marker, start, checked, block: para_or_nbsp(a.clone(), inl) };
            if let Pending::List(v) = pend {
                v.push(item);
            } else {
                flush(pend, out);
                *pend = Pending::List(vec![item]);
            }
        } else if is_quote {
            let p = para_or_nbsp(a.clone(), inl);
            if let Pending::Quote(v) = pend {
                v.push(p);
            } else {
                flush(pend, out);
                *pend = Pending::Quote(vec![p]);
            }
        } else {
            flush(pend, out);
            out.push(match level {
                Some(level) => Node::Heading { a: a.clone(), level, c: imp::clean_heading(inl) },
                None => para_or_nbsp(a.clone(), inl),
            });
        }
        a.remove("id"); // the first piece has it
    }
    if !extra.is_empty() {
        flush(pend, out);
        out.extend(extra);
    }
    if ends_section && ctx.sections.pop_front() == Some(true) {
        flush(pend, out);
        new_page(out);
    }
}

/// An item that starts with a box is one of a checklist.
fn checkbox(mut c: Vec<Node>) -> (Option<bool>, Vec<Node>) {
    let Some(Node::Str { s }) = c.first_mut() else {
        return (None, c);
    };
    let checked = match s.chars().next() {
        Some('☐') => false,
        Some('☑' | '☒') => true,
        _ => return (None, c),
    };
    *s = s.chars().skip(1).collect::<String>().trim_start().to_string();
    (Some(checked), trim_inl(c))
}

fn is_break(r: &Run) -> bool {
    matches!(r, Run::Node(Node::Hr { .. }, _))
}

/// A page break, unless the text is at the start of a page already.
fn new_page(out: &mut Vec<Node>) {
    if !matches!(out.last(), Some(Node::Hr { a }) if a.contains_key("class")) {
        out.push(page_break());
    }
}

/// Word's table of contents → a live one; only its title is kept.
fn contents(ctx: &mut Ctx, c: &El) -> Vec<Node> {
    let titled = |p: &&El| ctx.style_named(p.child("w:pPr").and_then(|x| x.val("w:pStyle", "w:val")).unwrap_or(""), |n| n == "toc heading");
    let title = El { name: "#".into(), attrs: vec![], kids: c.children("w:p").filter(titled).cloned().map(X::El).collect() };
    let mut instr = vec![];
    c.find_all("w:instrText", &mut instr);
    let depth = instr.iter().find_map(|i| i.text().split_once("\\o \"1-").and_then(|(_, r)| r.chars().next())).filter(|d| ('1'..='9').contains(d) && *d != '3');
    let mut out = blocks(ctx, &title);
    out.push(Node::Div { a: depth.map(|d| ("depth".to_string(), d.to_string())).into_iter().collect(), class: "toc".into(), c: vec![] });
    out
}

/// The branch of `mc:AlternateContent` this importer can read.
fn alternate(e: &El) -> Option<&El> {
    let choice = e.child("mc:Choice").filter(|c| ["w:txbxContent", "a:blip", "w:t", "m:oMath"].iter().any(|n| c.find(n).is_some()));
    choice.or_else(|| e.child("mc:Fallback"))
}

/// Children with this name, also inside content controls and tracked or custom-XML wrappers.
fn unwrapped<'a>(e: &'a El, name: &str) -> Vec<&'a El> {
    let mut out = vec![];
    for k in e.els() {
        if k.name == name {
            out.push(k);
        } else if matches!(k.name.as_str(), "w:sdt" | "w:sdtContent" | "w:customXml" | "w:ins" | "w:moveTo") {
            out.extend(unwrapped(k, name));
        }
    }
    out
}

fn page_break() -> Node {
    let mut a = Attrs::new();
    a.insert("class".into(), "page-break".into());
    Node::Hr { a }
}

/// `attr` of the first `child` that has it: the paragraph's own properties come first, then its styles'.
fn find<'a>(from: &[&'a El], child: &str, attr: &str) -> Option<&'a str> {
    from.iter().find_map(|p| p.val(child, attr))
}

/// Alignment and direction. In a right-to-left paragraph Word's `right` means the end of the line, which is on the left.
fn align(from: &[&El]) -> Attrs {
    let rtl = from.iter().find_map(|p| p.child("w:bidi")).is_some_and(|b| on(Some(b)));
    let align = match find(from, "w:jc", "w:val") {
        Some("center") => Some("center"),
        Some("right" | "end") => Some(if rtl { "left" } else { "right" }),
        Some("both" | "distribute") => Some("justify"),
        _ => None,
    };
    [("align", align), ("dir", rtl.then_some("rtl"))].into_iter().filter_map(|(k, v)| Some((k.to_string(), v?.to_string()))).collect()
}

impl Ctx {
    /// Paragraph properties that apply, the nearest first.
    fn sources<'a>(&'a self, ppr: Option<&'a El>, style: &str) -> Vec<&'a El> {
        ppr.into_iter().chain(self.style_chain(style).into_iter().filter_map(|s| s.ppr.as_ref())).collect()
    }

    /// Indents, line spacing and the space above and below (`w:ind`, `w:spacing`) as Writy attributes. What a body style or
    /// (`themed`) any style says is the look of the theme here, also when Word repeats it on the paragraph.
    fn layout(&self, ppr: Option<&El>, style: &str, themed: bool, a: &mut Attrs) {
        let chain = self.style_chain(style);
        let (look, own): (Vec<&StyleInfo>, Vec<&StyleInfo>) = chain.into_iter().partition(|s| themed || self.is_body(s));
        let look: Vec<&El> = look.into_iter().filter_map(|s| s.ppr.as_ref()).collect();
        let own: Vec<&El> = ppr.into_iter().chain(own.into_iter().filter_map(|s| s.ppr.as_ref())).collect();
        let num = |c: &str, k: &str| find(&own, c, k).filter(|v| find(&look, c, k) != Some(*v)).and_then(|v| v.parse::<f64>().ok());
        let mm = |twips: f64| format!("{}mm", (twips / 1440.0 * 25.4 * 10.0).round() / 10.0);
        let mut set = |k: &str, v: String| drop(a.insert(k.into(), v));
        if let Some(l) = num("w:ind", "w:left").or_else(|| num("w:ind", "w:start")).filter(|l| *l > 0.0) {
            set("indent", mm(l));
        }
        if let Some(f) = num("w:ind", "w:firstLine").filter(|f| *f > 0.0) {
            set("first", mm(f));
        } else if let Some(h) = num("w:ind", "w:hanging").filter(|h| *h > 0.0) {
            set("first", format!("-{}", mm(h)));
        }
        // `auto` lines are 240ths of single spacing; exact / atLeast are twips, which have no factor — leave those alone
        if let Some(line) = num("w:spacing", "w:line").filter(|_| find(&own, "w:spacing", "w:lineRule").unwrap_or("auto") == "auto") {
            let f = (line / 240.0 * 100.0).round() / 100.0;
            if (f - 1.0).abs() > 0.01 && (0.5..=4.0).contains(&f) {
                set("spacing", trim(f));
            }
        }
        if let Some(b) = num("w:spacing", "w:before").filter(|b| *b > 0.0) {
            set("before", format!("{}pt", b / 20.0));
        }
        if let Some(b) = num("w:spacing", "w:after").filter(|b| *b >= 0.0) {
            set("after", format!("{}pt", b / 20.0));
        }
    }
}

fn trim(f: f64) -> String {
    let s = format!("{f:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn para_or_nbsp(a: Attrs, c: Vec<Node>) -> Node {
    Node::Para { a, c: if c.is_empty() { vec![Node::str("\u{a0}")] } else { c } }
}

/// Trim leading/trailing plain whitespace of a paragraph.
fn trim_inl(mut c: Vec<Node>) -> Vec<Node> {
    if let Some(Node::Str { s }) = c.first_mut() {
        *s = s.trim_start_matches([' ', '\t']).to_string();
    }
    if let Some(Node::Str { s }) = c.last_mut() {
        *s = s.trim_end_matches([' ', '\t']).to_string();
    }
    c.retain(|n| !matches!(n, Node::Str { s } if s.is_empty()));
    c
}

// ── runs ──

/// Fields may hold fields (an address inside an index entry), so they are a stack.
#[derive(Default)]
struct Field {
    instr: String,
    result: bool, // past the instruction
    link: Option<String>,
}

struct RunCtx {
    style: Style,
    fields: Vec<Field>,
}

/// The runs of a paragraph, with its page breaks among them, and the boxes anchored in it.
fn para_runs(ctx: &mut Ctx, p: &El, style: Style) -> (Vec<Run>, Vec<Node>) {
    let (mut runs, mut extra) = (vec![], vec![]);
    walk_runs(ctx, p, &mut RunCtx { style, fields: vec![] }, &mut runs, &mut extra);
    (runs, extra)
}

fn is_mono(font: &str) -> bool {
    let f = font.to_lowercase();
    f.contains("courier") || f.contains("consolas") || f.contains("mono")
}

/// Formatting of a run, and whether Word hides it.
fn run_style(ctx: &Ctx, rpr: Option<&El>, base: &Style) -> (Style, bool) {
    let mut s = base.clone();
    let Some(r) = rpr else { return (s, false) };
    let id = r.val("w:rStyle", "w:val").unwrap_or("");
    let chain = ctx.style_chain(id);
    let link = |n: &str| n.contains("hyperlink") || n.contains("internet link"); // the theme colours links
    if !ctx.style_named(id, link) {
        chain.iter().rev().filter_map(|st| st.rpr.as_ref()).for_each(|r| ctx.apply(r, &mut s));
    }
    let n = id.to_lowercase();
    s.code |= n.contains("code") || n.contains("verbatim");
    ctx.apply(r, &mut s);
    let from: Vec<&El> = std::iter::once(r).chain(chain.iter().filter_map(|st| st.rpr.as_ref())).collect();
    (s, on(from.iter().find_map(|r| r.child("w:vanish"))))
}

fn comment_range(ctx: &mut Ctx, e: &El) {
    let id = e.attr("w:id").unwrap_or("");
    if e.name == "w:commentRangeStart" { ctx.open.push(id.to_string()) } else { ctx.open.retain(|c| c != id) }
}

/// A comment no text shows yet (it marks a point, or shares its text with a reply) goes to the text before its mark.
fn point_comment(ctx: &mut Ctx, id: &str, runs: &mut Vec<Run>) {
    let Some(new) = ctx.comments.get(id).filter(|_| !ctx.shown.contains(id)).cloned() else {
        return;
    };
    ctx.shown.insert(id.to_string());
    if !runs.iter().any(|r| matches!(r, Run::Text(..))) {
        runs.push(Run::Text("\u{a0}".into(), Style::default()));
    }
    let of = |r: &Run| if let Run::Text(_, s) = r { Some(s.comment.clone()) } else { None };
    let old = runs.iter().rev().find_map(of).flatten();
    let both = old.as_ref().map(|o| {
        let get = |a: &Attrs, k: &str| a.get(k).cloned().unwrap_or_default();
        let mut a = new.clone();
        a.insert("comment".into(), format!("{} — {}: {}", get(&new, "comment"), get(o, "by"), get(o, "comment")));
        a
    });
    for r in runs.iter_mut().rev() {
        if let Run::Text(_, s) = r {
            if s.comment != old {
                break;
            }
            s.comment = Some(both.clone().unwrap_or_else(|| new.clone()));
            if old.is_none() {
                break;
            }
        }
    }
}

fn walk_runs(ctx: &mut Ctx, e: &El, rc: &mut RunCtx, runs: &mut Vec<Run>, extra: &mut Vec<Node>) {
    for k in e.els() {
        match k.name.as_str() {
            "w:r" => {
                let (mut st, hidden) = run_style(ctx, k.child("w:rPr"), &rc.style);
                if let Some(c) = ctx.open.last() {
                    st.comment = ctx.comments.get(c).cloned();
                }
                if let Some(l) = rc.fields.iter().rev().find_map(|f| f.link.clone()) {
                    st.link = Some(l);
                }
                let parts =
                    k.els().flat_map(|x| if x.name == "mc:AlternateContent" { alternate(x).map(|a| a.els().collect()).unwrap_or_default() } else { vec![x] });
                for x in parts {
                    match x.name.as_str() {
                        "w:t" | "w:delText" if !hidden && rc.fields.iter().all(|f| f.result) => {
                            let text = x.text();
                            if !text.trim().is_empty() {
                                ctx.shown.extend(ctx.open.last().cloned());
                            }
                            runs.push(Run::Text(text, st.clone()));
                        }
                        "w:tab" => runs.push(Run::Text("\t".into(), st.clone())),
                        "w:noBreakHyphen" => runs.push(Run::Text("\u{2011}".into(), st.clone())),
                        "w:softHyphen" => runs.push(Run::Text("\u{ad}".into(), st.clone())),
                        "w:sym" => {
                            if let Some(ch) =
                                x.attr("w:char").and_then(|c| u32::from_str_radix(c, 16).ok()).and_then(|c| symbol(x.attr("w:font").unwrap_or(""), c))
                            {
                                runs.push(Run::Text(ch.to_string(), st.clone()));
                            }
                        }
                        "w:br" => match x.attr("w:type") {
                            Some("page") => runs.push(Run::Node(page_break(), Style::default())),
                            _ => runs.push(Run::Node(Node::Hard, st.clone())),
                        },
                        "w:cr" => runs.push(Run::Node(Node::Hard, st.clone())),
                        "w:footnoteReference" => runs.push(Run::Node(Node::FnRef { label: x.attr("w:id").unwrap_or("0").into() }, Style::default())),
                        "w:endnoteReference" => runs.push(Run::Node(Node::FnRef { label: format!("e{}", x.attr("w:id").unwrap_or("0")) }, Style::default())),
                        "w:commentReference" => point_comment(ctx, x.attr("w:id").unwrap_or(""), runs),
                        "w:fldChar" => match x.attr("w:fldCharType") {
                            Some("begin") => rc.fields.push(Field::default()),
                            Some("separate") => {
                                if let Some(f) = rc.fields.last_mut() {
                                    f.result = true;
                                    f.link = ctx.field_link(&f.instr);
                                }
                            }
                            _ => drop(rc.fields.pop()),
                        },
                        "w:instrText" => {
                            if let Some(f) = rc.fields.last_mut() {
                                f.instr.push_str(&x.text());
                            }
                        }
                        // reading aid over the text: base (reading)
                        "w:ruby" => {
                            if let Some(b) = x.child("w:rubyBase") {
                                walk_runs(ctx, b, rc, runs, extra);
                            }
                            let rt = x.child("w:rt").map(El::text).unwrap_or_default();
                            if !rt.trim().is_empty() {
                                runs.push(Run::Text(format!("({})", rt.trim()), st.clone()));
                            }
                        }
                        "w:drawing" => drawing(ctx, x, &st, runs, extra),
                        "w:pict" | "w:object" => {
                            if let Some(tx) = x.find("w:txbxContent") {
                                text_box(ctx, tx, extra);
                            } else if let Some(id) = x.find("v:imagedata").and_then(|i| i.attr("r:id"))
                                && let Some(name) = ctx.media(id)
                            {
                                runs.push(Run::Node(Node::Image { a: Attrs::new(), src: format!("#att:{name}"), c: vec![] }, st.clone()));
                            }
                        }
                        _ => {}
                    }
                }
            }
            "w:hyperlink" => {
                let saved = rc.style.clone();
                let url = k.attr("r:id").and_then(|id| ctx.rels.get(id)).map(|r| r.1.clone());
                rc.style.link = match (url, k.attr("w:anchor")) {
                    (Some(u), Some(a)) if !u.contains('#') => Some(format!("{u}#{a}")),
                    (None, Some(a)) => Some(ctx.anchor(a)),
                    (u, _) => u,
                };
                walk_runs(ctx, k, rc, runs, extra);
                rc.style = saved;
            }
            "w:ins" | "w:del" | "w:moveFrom" | "w:moveTo" => {
                let saved = rc.style.clone();
                let mut a = Attrs::new();
                a.insert("by".into(), k.attr("w:author").unwrap_or("author").to_string());
                if let Some(d) = k.attr("w:date") {
                    a.insert("at".into(), d.chars().take(10).collect());
                }
                if k.name == "w:ins" || k.name == "w:moveTo" {
                    rc.style.ins = Some(a);
                } else {
                    rc.style.del = Some(a);
                }
                walk_runs(ctx, k, rc, runs, extra);
                rc.style = saved;
            }
            "w:commentRangeStart" | "w:commentRangeEnd" => comment_range(ctx, k),
            "w:fldSimple" => {
                let saved = rc.style.clone();
                rc.style.link = ctx.field_link(k.attr("w:instr").unwrap_or("")).or(rc.style.link.take());
                walk_runs(ctx, k, rc, runs, extra);
                rc.style = saved;
            }
            "m:oMathPara" | "m:oMath" => {
                runs.push(Run::Node(Node::Math { display: k.name == "m:oMathPara", s: omml(k) }, rc.style.clone()));
            }
            "mc:AlternateContent" => {
                if let Some(c) = alternate(k) {
                    walk_runs(ctx, c, rc, runs, extra);
                }
            }
            "w:smartTag" | "w:customXml" | "w:sdt" | "w:sdtContent" | "w:bdo" | "w:dir" => walk_runs(ctx, k, rc, runs, extra),
            _ => {}
        }
    }
}

/// A character of a symbol font (Word keeps them at U+F000 + code) as the Unicode character that looks like it.
fn symbol(font: &str, code: u32) -> Option<char> {
    const WINGDINGS: &str = "J☺L☹l●n■o□q❑r❒u◆v❖¡○¤◉§▪¨◻«★Ø➢ß←à→á↑â↓è➔ï⇦ð⇨ñ⇧ò⇩û✗ü✓ý☒þ☑";
    const SYMBOL: &str = "AΑBΒCΧDΔEΕFΦGΓHΗIΙKΚLΛMΜNΝOΟPΠQΘRΡSΣTΤUΥWΩXΞYΨZΖaαbβcχdδeεfφgγhηiιjϕkκlλmμnνoοpπqθrρsσtτuυwωxξyψzζ\
        £≤¥∞«↔¬←­↑®→¯↓°°±±³≥´×¶∂·•¸÷¹≠º≡»≈Ç∩È∪Î∈Ï∉Ñ∇Õ∏Ö√×⋅Ù∧Ú∨Û⇔Ü⇐Ý⇑Þ⇒ß⇓å∑ò∫";
    let c = char::from_u32(if (0xF000..=0xF0FF).contains(&code) { code - 0xF000 } else { code })?;
    let table = match font.to_lowercase().as_str() {
        "wingdings" => WINGDINGS,
        "symbol" => SYMBOL,
        f if f.contains("dings") => "",
        _ => return Some(c),
    };
    let pairs: Vec<char> = table.chars().filter(|c| !c.is_whitespace()).collect();
    pairs.chunks(2).find(|p| p[0] == c).map(|p| p[1]).or(if table == SYMBOL && c.is_ascii() { Some(c) } else { Some('\u{fffd}') })
}

/// OMML → LaTeX: fractions, scripts, roots, brackets, sums, matrices, accents; the rest as its text.
fn omml(e: &El) -> String {
    e.els().map(omml1).collect()
}

fn omml1(k: &El) -> String {
    let arg = |n: &str| k.child(n).map(omml).unwrap_or_default();
    let pr = |p: &str, n: &str| k.child(p).and_then(|p| p.val(n, "m:val"));
    let scripts = |sub: String, sup: String| {
        let one = |c: char, s: String| if s.is_empty() { s } else { format!("{c}{{{s}}}") };
        one('_', sub) + &one('^', sup)
    };
    match k.name.as_str() {
        "m:r" => k.children("m:t").map(|t| tex_text(&t.text())).collect(),
        "m:f" => format!("\\frac{{{}}}{{{}}}", arg("m:num"), arg("m:den")),
        "m:sSup" | "m:sSub" | "m:sSubSup" => format!("{{{}}}{}", arg("m:e"), scripts(arg("m:sub"), arg("m:sup"))),
        "m:sPre" => format!("{{}}{}{{{}}}", scripts(arg("m:sub"), arg("m:sup")), arg("m:e")),
        "m:rad" if arg("m:deg").is_empty() => format!("\\sqrt{{{}}}", arg("m:e")),
        "m:rad" => format!("\\sqrt[{}]{{{}}}", arg("m:deg"), arg("m:e")),
        "m:d" => {
            let side = |n: &str, d: &'static str| match pr("m:dPr", n) {
                Some("") => ".".into(),
                Some(c) => tex_text(c),
                None => d.to_string(),
            };
            let sep = tex_text(pr("m:dPr", "m:sepChr").unwrap_or("|"));
            let inner = k.children("m:e").map(omml).collect::<Vec<_>>().join(&sep);
            format!("\\left{}{inner}\\right{}", side("m:begChr", "("), side("m:endChr", ")"))
        }
        "m:nary" => {
            let op = match pr("m:naryPr", "m:chr").unwrap_or("∫") {
                "∑" => "\\sum",
                "∏" => "\\prod",
                "∫" => "\\int",
                "∬" => "\\iint",
                "∮" => "\\oint",
                "⋃" => "\\bigcup",
                "⋂" => "\\bigcap",
                c => c,
            };
            format!("{op}{}{{{}}}", scripts(arg("m:sub"), arg("m:sup")), arg("m:e"))
        }
        "m:func" => format!("{}{{{}}}", arg("m:fName"), arg("m:e")),
        "m:limLow" => format!("\\underset{{{}}}{{{}}}", arg("m:lim"), arg("m:e")),
        "m:limUpp" => format!("\\overset{{{}}}{{{}}}", arg("m:lim"), arg("m:e")),
        "m:bar" if pr("m:barPr", "m:pos") != Some("top") => format!("\\underline{{{}}}", arg("m:e")),
        "m:bar" => format!("\\overline{{{}}}", arg("m:e")),
        "m:acc" => {
            let over = match pr("m:accPr", "m:chr") {
                Some("\u{303}" | "~") => "tilde",
                Some("\u{304}" | "\u{305}") => "bar",
                Some("\u{307}") => "dot",
                Some("\u{308}") => "ddot",
                Some("\u{20d7}") => "vec",
                _ => "hat",
            };
            format!("\\{over}{{{}}}", arg("m:e"))
        }
        "m:m" => {
            let rows: Vec<String> = k.children("m:mr").map(|r| r.children("m:e").map(omml).collect::<Vec<_>>().join(" & ")).collect();
            format!("\\begin{{matrix}}{}\\end{{matrix}}", rows.join(" \\\\ "))
        }
        "m:eqArr" => format!("\\begin{{matrix}}{}\\end{{matrix}}", k.children("m:e").map(omml).collect::<Vec<_>>().join(" \\\\ ")),
        _ => omml(k),
    }
}

/// Text of a formula, with the characters LaTeX gives a meaning escaped.
fn tex_text(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '\\' => "\\backslash ".into(),
            '{' | '}' | '%' | '#' | '&' | '$' | '_' => format!("\\{c}"),
            '\u{2061}'..='\u{2064}' => String::new(), // invisible operators
            c => c.to_string(),
        })
        .collect()
}

fn text_box(ctx: &mut Ctx, tx: &El, extra: &mut Vec<Node>) {
    let c = blocks(ctx, tx);
    if !c.is_empty() {
        extra.push(Node::Div { a: Attrs::new(), class: "textbox".into(), c });
    }
}

fn drawing(ctx: &mut Ctx, d: &El, st: &Style, runs: &mut Vec<Run>, extra: &mut Vec<Node>) {
    let holder = d.child("wp:inline").or_else(|| d.child("wp:anchor"));
    let Some(h) = holder else { return };
    // text boxes become a side box after the paragraph
    if let Some(tx) = h.find("w:txbxContent") {
        text_box(ctx, tx, extra);
        return;
    }
    let Some(id) = h.find("a:blip").and_then(|b| b.attr("r:embed")) else {
        return;
    };
    let Some(name) = ctx.media(id) else { return };
    let mut a = Attrs::new();
    if let Some(cx) = h.child("wp:extent").and_then(|e| e.attr("cx")).and_then(|v| v.parse::<f64>().ok()) {
        a.insert("width".into(), format!("{:.0}mm", cx / EMU_PER_MM));
    }
    if h.name == "wp:anchor" {
        let align = h.find("wp:positionH").and_then(|p| p.child("wp:align")).map(|a| a.text()).unwrap_or_default();
        if h.child("wp:wrapSquare").is_some() || h.child("wp:wrapTight").is_some() {
            a.insert("float".into(), if align == "left" { "left".into() } else { "right".into() });
        }
    }
    let alt = h.child("wp:docPr").and_then(|p| p.attr("descr").or(p.attr("title"))).unwrap_or("").to_string();
    let c = if alt.is_empty() { vec![] } else { vec![Node::str(alt)] };
    let mut st = st.clone();
    st.comment = None;
    runs.push(Run::Node(Node::Image { a, src: format!("#att:{name}"), c }, st));
}

// ── tables ──

fn table(ctx: &mut Ctx, t: &El) -> Node {
    let grid: Vec<f64> =
        t.child("w:tblGrid").map(|g| g.children("w:gridCol").filter_map(|c| c.attr("w:w").and_then(|v| v.parse().ok())).collect()).unwrap_or_default();
    let total: f64 = grid.iter().sum();
    let equal = grid.iter().all(|w| (w * grid.len() as f64 / total - 1.0).abs() < 0.02); // says nothing
    let widths: Vec<String> =
        if grid.len() > 1 && total > 0.0 && !equal { grid.iter().map(|w| format!("{:.0}%", w / total * 100.0)).collect() } else { vec![] };
    // rows of (grid column, cell)
    let mut rows: Vec<Vec<(usize, Cell, bool)>> = vec![]; // bool = vMerge continue
    for tr in unwrapped(t, "w:tr") {
        let cells = unwrapped(tr, "w:tc");
        let head = tr.child("w:trPr").is_some_and(|p| on(p.child("w:tblHeader")))
            || (!cells.is_empty()
                && cells.iter().all(|tc| {
                    tc.children("w:p").all(|p| {
                        let st = p.child("w:pPr").and_then(|x| x.val("w:pStyle", "w:val")).unwrap_or("");
                        ctx.style_named(st, |n| n.contains("table heading"))
                    })
                }));
        // cells the row leaves out at its start
        let mut col = tr.child("w:trPr").and_then(|p| p.val("w:gridBefore", "w:val")).and_then(|v| v.parse().ok()).unwrap_or(0usize).min(64);
        let mut row = vec![];
        if col > 0 {
            row.push((0, Cell { colspan: col, rowspan: 1, ..Default::default() }, false));
        }
        for tc in cells {
            let pr = tc.child("w:tcPr");
            let span = pr.and_then(|p| p.val("w:gridSpan", "w:val")).and_then(|v| v.parse().ok()).unwrap_or(1usize);
            let vm = pr.and_then(|p| p.child("w:vMerge"));
            let cont = vm.is_some_and(|v| v.attr("w:val").is_none_or(|x| x == "continue"));
            let mut blocks_ = blocks(ctx, tc);
            // single centred/right paragraph → cell alignment
            let mut align = String::new();
            if blocks_.len() == 1
                && let Some(Node::Para { a, .. }) = blocks_.first_mut()
                && let Some(al) = a.remove("align")
            {
                align = al;
            }
            if blocks_
                .iter()
                .all(|b| matches!(b, Node::Para { c, .. } if c.iter().all(|x| matches!(x, Node::Str { s } if s.trim_matches(['\u{a0}', ' ']).is_empty()))))
            {
                blocks_.clear();
            }
            let bg = pr
                .and_then(|p| p.val("w:shd", "w:fill"))
                .filter(|f| *f != "auto" && *f != "FFFFFF")
                .map(|f| format!("#{}", f.to_lowercase()))
                .unwrap_or_default();
            row.push((col, Cell { blocks: blocks_, colspan: span, rowspan: 1, head, align, bg }, cont));
            col = col.saturating_add(span);
        }
        rows.push(row);
    }
    // vertical merges: add to the rowspan of the origin cell above, drop the continuation
    for r in 1..rows.len() {
        for i in 0..rows[r].len() {
            if !rows[r][i].2 {
                continue;
            }
            let col = rows[r][i].0;
            for up in (0..r).rev() {
                if let Some(j) = rows[up].iter().position(|c| c.0 == col && !c.2) {
                    rows[up][j].1.rowspan += 1;
                    break;
                }
            }
        }
    }
    let rows: Vec<Vec<Cell>> = rows.into_iter().map(|r| r.into_iter().filter(|c| !c.2).map(|c| c.1).collect()).collect();
    imp::table(rows, widths, None)
}
