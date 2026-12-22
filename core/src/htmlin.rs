//! Generic HTML → XAST (web pages, Word/LibreOffice HTML exports).
use crate::ast::{Attrs, Node};
use crate::html::Att;
use crate::imp::{self, Cell, Imported, Run, Style, collapse_ws};
use tl::{NodeHandle, Parser, ParserOptions};

struct Ctx<'a> {
    p: &'a Parser<'a>,
    atts: Vec<Att>,
    n_img: usize,
}

pub fn decode(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut o = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        o.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest.bytes().take(12).position(|b| b == b';');
        let ent = end.map(|e| &rest[1..e]);
        let ch = ent.and_then(|e| {
            if let Some(h) = e.strip_prefix("#x").or_else(|| e.strip_prefix("#X")) {
                u32::from_str_radix(h, 16).ok().and_then(char::from_u32).map(String::from)
            } else if let Some(d) = e.strip_prefix('#') {
                d.parse::<u32>().ok().and_then(char::from_u32).map(String::from)
            } else {
                Some(
                    match e {
                        "amp" => "&",
                        "lt" => "<",
                        "gt" => ">",
                        "quot" => "\"",
                        "apos" => "'",
                        "nbsp" => "\u{a0}",
                        "copy" => "©",
                        "reg" => "®",
                        "trade" => "™",
                        "hellip" => "…",
                        "mdash" => "—",
                        "ndash" => "–",
                        "lsquo" => "‘",
                        "rsquo" => "’",
                        "ldquo" => "“",
                        "rdquo" => "”",
                        "bull" => "•",
                        "middot" => "·",
                        "euro" => "€",
                        "pound" => "£",
                        "yen" => "¥",
                        "deg" => "°",
                        "times" => "×",
                        "divide" => "÷",
                        "laquo" => "«",
                        "raquo" => "»",
                        "shy" => "\u{ad}",
                        "sect" => "§",
                        "para" => "¶",
                        _ => return None,
                    }
                    .to_string(),
                )
            }
        });
        match (ch, end) {
            (Some(c), Some(e)) => {
                o.push_str(&c);
                rest = &rest[e + 1..];
            }
            _ => {
                o.push('&');
                rest = &rest[1..];
            }
        }
    }
    o.push_str(rest);
    o
}

fn attr(t: &tl::HTMLTag, k: &str) -> Option<String> {
    t.attributes().get(k).flatten().map(|v| decode(&v.as_utf8_str()))
}

fn css(t: &tl::HTMLTag) -> Vec<(String, String)> {
    attr(t, "style").unwrap_or_default().split(';').filter_map(|d| d.split_once(':').map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_string()))).collect()
}

const BLOCK: &[&str] = &[
    "p",
    "div",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "ul",
    "ol",
    "li",
    "table",
    "blockquote",
    "pre",
    "hr",
    "figure",
    "dl",
    "section",
    "article",
    "main",
    "header",
    "footer",
    "aside",
    "nav",
    "address",
    "center",
    "form",
    "details",
    "summary",
    "body",
    "html",
];

// ── well-formed HTML ──

/// Deepest element nesting; deeper tags are dropped, their contents stay.
const MAX_TAGS: usize = 256;
const VOID: &[&str] = &["area", "base", "br", "col", "embed", "hr", "img", "input", "keygen", "link", "meta", "param", "source", "track", "wbr"];
const FORMATTING: &[&str] = &["a", "b", "big", "code", "em", "font", "i", "s", "small", "strike", "strong", "tt", "u"];

/// Which open elements end when `name` starts: (elements, looking no further out than these).
fn implied_end(name: &str) -> &'static [(&'static [&'static str], &'static [&'static str])] {
    const P: (&[&str], &[&str]) = (&["p"], &["td", "th", "table", "caption", "button"]);
    match name {
        "li" => &[P, (&["li"], &["ul", "ol", "table", "td", "th"])],
        "dt" | "dd" => &[P, (&["dt", "dd"], &["dl", "table", "td", "th"])],
        "td" | "th" => &[(&["td", "th"], &["tr", "table"])],
        "tr" => &[(&["tr"], &["table"])],
        "thead" | "tbody" | "tfoot" => &[(&["tr", "thead", "tbody", "tfoot"], &["table"])],
        "body" => &[(&["head"], &[])],
        n if BLOCK.contains(&n) && n != "html" => &[P],
        _ => &[],
    }
}

struct Open<'a> {
    name: String,
    raw: &'a str, // the start tag
    kept: bool,
}

/// Close open elements down to index `to`.
fn close<'a>(stack: &mut Vec<Open<'a>>, to: usize, o: &mut String) -> Vec<Open<'a>> {
    let closed = stack.split_off(to);
    for t in closed.iter().rev().filter(|t| t.kept) {
        o.push_str(&format!("</{}>", t.name));
    }
    closed
}

fn open<'a>(stack: &mut Vec<Open<'a>>, name: String, raw: &'a str, o: &mut String) {
    let kept = stack.len() < MAX_TAGS;
    if kept {
        o.push_str(&format!("<{name}{}", &raw[1 + name.len()..]));
    }
    stack.push(Open { name, raw, kept });
}

/// End of the tag that starts `s` (just past its `>`), minding quoted attribute values.
fn tag_end(s: &str) -> Option<usize> {
    let mut quote = None;
    let mut prev = b' ';
    for (i, b) in s.bytes().enumerate() {
        match (quote, b) {
            (Some(q), _) if q == b => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'') if prev == b'=' => quote = Some(b),
            (None, b'>') => return Some(i + 1),
            _ => {}
        }
        if !b.is_ascii_whitespace() {
            prev = b;
        }
    }
    s.find('>').map(|i| i + 1) // an unclosed quote
}

/// Tag soup → every element closed and properly nested, the way browsers read it (omitted `</p>`, `</li>`, `</td>` …);
/// no comments, scripts or styles.
fn well_formed(html: &str) -> String {
    let mut o = String::with_capacity(html.len());
    let mut stack: Vec<Open> = vec![];
    let mut rest = html;
    while let Some(i) = rest.find('<') {
        o.push_str(&rest[..i]);
        rest = &rest[i..];
        if rest.starts_with("<!--") {
            rest = rest[2..].find("-->").map_or("", |e| &rest[2 + e + 3..]);
            continue;
        }
        let closing = rest.starts_with("</");
        let body = &rest[1 + closing as usize..];
        let name = body[..body.find(|c: char| !c.is_ascii_alphanumeric() && !"-:_".contains(c)).unwrap_or(body.len())].to_ascii_lowercase();
        let is_tag = name.starts_with(|c: char| c.is_ascii_alphabetic());
        if !is_tag && !rest.starts_with("<!") && !rest.starts_with("<?") {
            o.push_str("&lt;"); // a bare `<`
            rest = &rest[1..];
            continue;
        }
        let Some(end) = tag_end(rest) else {
            break; // cut off inside a tag
        };
        let raw = &rest[..end];
        rest = &rest[end..];
        if !is_tag {
            continue; // doctype, processing instruction
        }
        if closing {
            // what follows </body> still belongs to the body; an end tag never reaches out of its table cell
            if name != "body" && name != "html" {
                let cell = matches!(name.as_str(), "td" | "th" | "tr" | "thead" | "tbody" | "tfoot" | "table");
                let hit = stack.iter().rev().take(2 * MAX_TAGS).take_while(|t| cell || !matches!(t.name.as_str(), "td" | "th")).position(|t| t.name == name);
                if let Some(up) = hit {
                    let to = stack.len() - 1 - up;
                    close(&mut stack, to, &mut o);
                }
            }
            continue;
        }
        if VOID.contains(&name.as_str()) || (raw.ends_with("/>") && name != "script" && name != "style") {
            end_implied(&mut stack, implied_end(&name), &mut o);
            o.push_str(&format!("<{name}{}", &raw[1 + name.len()..]));
            continue;
        }
        if name == "script" || name == "style" {
            // raw text up to the end tag
            let stop = format!("</{name}");
            let at = rest.as_bytes().windows(stop.len()).position(|w| w.eq_ignore_ascii_case(stop.as_bytes()));
            rest = at.map_or("", |e| &rest[e..]);
            continue;
        }
        if name == "body" && stack.iter().any(|t| t.name == "body") {
            continue;
        }
        let again = end_implied(&mut stack, implied_end(&name), &mut o);
        open(&mut stack, name, raw, &mut o);
        again.into_iter().for_each(|t| open(&mut stack, t.name, t.raw, &mut o));
    }
    o.push_str(&rest.replace('<', "&lt;"));
    close(&mut stack, 0, &mut o);
    o
}

/// Ends the elements an opening tag implies; returns the formatting that goes on after a paragraph (`<p><b>a<p>b`).
fn end_implied<'a>(stack: &mut Vec<Open<'a>>, ends: &[(&[&str], &[&str])], o: &mut String) -> Vec<Open<'a>> {
    let mut again: Vec<Open> = vec![];
    for (names, stops) in ends {
        let hit = stack.iter().rev().take(2 * MAX_TAGS).take_while(|t| !stops.contains(&t.name.as_str())).position(|t| names.contains(&t.name.as_str()));
        if let Some(up) = hit {
            let to = stack.len() - 1 - up;
            let closed = close(stack, to, o);
            if names.contains(&"p") {
                for t in closed {
                    if FORMATTING.contains(&t.name.as_str()) && !again.iter().any(|x| x.raw == t.raw) {
                        again.push(t);
                    }
                }
            }
        }
    }
    again
}

pub fn import(html: &str) -> Imported {
    let html = &well_formed(html);
    let dom = match tl::parse(html, ParserOptions::default()) {
        Ok(d) => d,
        Err(_) => {
            return Imported { doc: Node::Doc { a: Attrs::new(), c: vec![] }, atts: vec![] };
        }
    };
    let p = dom.parser();
    let mut ctx = Ctx { p, atts: vec![], n_img: 0 };
    let title = dom.query_selector("title").and_then(|mut q| q.next()).and_then(|h| h.get(p)).map(|n| decode(&n.inner_text(p))).unwrap_or_default();
    let roots: Vec<NodeHandle> = match dom.query_selector("body").and_then(|mut q| q.next()) {
        Some(b) => b.get(p).and_then(|n| n.children()).map(|c| c.top().to_vec()).unwrap_or_default(),
        None => dom.children().to_vec(),
    };
    let mut c = blocks(&mut ctx, &roots, &Style::default());
    for root in ["html", "body"] {
        let t = dom.query_selector(root).and_then(|mut q| q.next()).and_then(|h| h.get(p)).and_then(|n| n.as_tag());
        t.iter().for_each(|t| set_dir(&mut c, t));
    }
    c.iter_mut().for_each(drop_ltr);
    if let Some(m) = imp::meta_block(&[("title", title)]) {
        c.insert(0, m);
    }
    Imported { doc: imp::cap_depth(Node::Doc { a: Attrs::new(), c }), atts: ctx.atts }
}

fn tag_name(ctx: &Ctx, h: NodeHandle) -> Option<String> {
    h.get(ctx.p).and_then(|n| n.as_tag()).map(|t| t.name().as_utf8_str().to_lowercase())
}

fn kids(ctx: &Ctx, h: NodeHandle) -> Vec<NodeHandle> {
    h.get(ctx.p).and_then(|n| n.children()).map(|c| c.top().to_vec()).unwrap_or_default()
}

fn is_block(ctx: &Ctx, h: NodeHandle) -> bool {
    tag_name(ctx, h).is_some_and(|n| BLOCK.contains(&n.as_str()))
}

fn has_block(ctx: &Ctx, h: NodeHandle) -> bool {
    kids(ctx, h).into_iter().any(|k| is_block(ctx, k) || has_block(ctx, k))
}

/// Text of a `<pre>`: whitespace as is, `<br>` as a line break.
fn pre_text(ctx: &Ctx, h: NodeHandle) -> String {
    match h.get(ctx.p) {
        Some(tl::Node::Raw(t)) => decode(&t.as_utf8_str()),
        Some(tl::Node::Tag(_)) if tag_name(ctx, h).as_deref() == Some("br") => "\n".into(),
        _ => kids(ctx, h).into_iter().map(|k| pre_text(ctx, k)).collect(),
    }
}

fn block_attrs(t: &tl::HTMLTag) -> Attrs {
    let mut a = Attrs::new();
    for (k, v) in css(t) {
        if k == "text-align" && ["center", "right", "justify"].contains(&v.as_str()) {
            a.insert("align".into(), v);
        }
    }
    if let Some(al) = attr(t, "align").filter(|v| ["center", "right", "justify"].contains(&v.as_str())) {
        a.insert("align".into(), al);
    }
    a
}

/// `dir` of an element, on the paragraphs in it that have none of their own.
fn set_dir(c: &mut [Node], t: &tl::HTMLTag) {
    fn put(n: &mut Node, dir: &str) {
        match n {
            Node::Para { a, .. } | Node::Heading { a, .. } => drop(a.entry("dir".into()).or_insert(dir.into())),
            n => n.kids_mut().into_iter().flatten().for_each(|k| put(k, dir)),
        }
    }
    if let Some(dir) = attr(t, "dir").map(|d| d.to_lowercase()).filter(|d| d == "rtl" || d == "ltr") {
        c.iter_mut().for_each(|n| put(n, &dir));
    }
}

/// Left to right is what a paragraph is anyway.
fn drop_ltr(n: &mut Node) {
    if let Some(a) = n.attrs_mut() {
        a.retain(|k, v| k != "dir" || v != "ltr");
    }
    n.kids_mut().into_iter().flatten().for_each(drop_ltr);
}

fn blocks(ctx: &mut Ctx, hs: &[NodeHandle], st: &Style) -> Vec<Node> {
    let mut out = vec![];
    let mut inline_run: Vec<NodeHandle> = vec![];
    let flush = |ctx: &mut Ctx, run: &mut Vec<NodeHandle>, out: &mut Vec<Node>| {
        if run.is_empty() {
            return;
        }
        let mut runs = vec![];
        for h in run.drain(..) {
            inline(ctx, h, st, &mut runs);
        }
        let c = trim(imp::inlines(&runs));
        if !c.is_empty() {
            out.push(Node::para(c));
        }
    };
    for &h in hs {
        let Some(name) = tag_name(ctx, h) else {
            inline_run.push(h);
            continue;
        };
        if !BLOCK.contains(&name.as_str())
            && !matches!(name.as_str(), "script" | "style" | "head" | "title" | "meta" | "link" | "noscript" | "template" | "svg")
        {
            if has_block(ctx, h) {
                // an inline element around blocks (Google Docs' <b>, custom elements): its formatting goes to their text
                flush(ctx, &mut inline_run, &mut out);
                let s = h.get(ctx.p).and_then(|n| n.as_tag()).map(|t| style_of(t, &name, st)).unwrap_or_default();
                let ks = kids(ctx, h);
                out.extend(blocks(ctx, &ks, &s));
            } else {
                inline_run.push(h);
            }
            continue;
        }
        flush(ctx, &mut inline_run, &mut out);
        let from = out.len();
        let node = h.get(ctx.p).unwrap();
        let t = node.as_tag().unwrap();
        let ks = kids(ctx, h);
        match name.as_str() {
            "script" | "style" | "head" | "title" | "meta" | "link" | "noscript" | "template" | "svg" => {}
            "summary" | "address" | "center" if has_block(ctx, h) => {
                let mut c = blocks(ctx, &ks, st);
                if name == "center" {
                    for n in c.iter_mut() {
                        if let Node::Para { a, .. } | Node::Heading { a, .. } = n {
                            a.entry("align".into()).or_insert("center".into());
                        }
                    }
                }
                out.extend(c);
            }
            "p" | "summary" | "address" | "center" => {
                let mut runs = vec![];
                for k in &ks {
                    inline(ctx, *k, st, &mut runs);
                }
                let mut a = block_attrs(t);
                if name == "center" {
                    a.insert("align".into(), "center".into());
                }
                let c = trim(imp::inlines(&runs));
                out.push(Node::Para { a, c: if c.is_empty() { vec![Node::str("\u{a0}")] } else { c } });
            }
            n if n.len() == 2 && n.starts_with('h') && n.as_bytes()[1].is_ascii_digit() => {
                let mut runs = vec![];
                for k in &ks {
                    inline(ctx, *k, st, &mut runs);
                }
                out.push(Node::Heading { a: block_attrs(t), level: (n.as_bytes()[1] - b'0').clamp(1, 6), c: trim(imp::inlines(&runs)) });
            }
            "ul" | "ol" => {
                let mut items = vec![];
                let mut task = false;
                for k in ks.iter() {
                    if tag_name(ctx, *k).as_deref() != Some("li") {
                        // a list right inside a list (or loose text) belongs to the item before it
                        let c = blocks(ctx, &[*k], st);
                        match items.last_mut() {
                            Some(Node::Item { c: ic, .. }) => ic.extend(c),
                            _ if c.is_empty() => {}
                            _ => items.push(Node::Item { checked: None, c }),
                        }
                        continue;
                    }
                    let kk = kids(ctx, *k);
                    let mut checked = None;
                    if let Some(first) = kk.iter().find(|x| tag_name(ctx, **x).as_deref() == Some("input"))
                        && let Some(it) = first.get(ctx.p).and_then(|n| n.as_tag())
                        && attr(it, "type").as_deref() == Some("checkbox")
                    {
                        checked = Some(it.attributes().contains("checked"));
                        task = true;
                    }
                    let c = blocks(ctx, &kk, st);
                    items.push(Node::Item { checked, c: if c.is_empty() { vec![Node::para(vec![])] } else { c } });
                }
                let ordered = name == "ol";
                let marker = if ordered {
                    match attr(t, "type").as_deref() {
                        Some("a") => "a.",
                        Some("A") => "A.",
                        Some("i") => "i.",
                        Some("I") => "I.",
                        _ => "1.",
                    }
                } else {
                    "-"
                };
                let tight = items.iter().all(|i| i.kids().len() <= 1);
                if task {
                    for i in items.iter_mut() {
                        if let Node::Item { checked, .. } = i {
                            checked.get_or_insert(false);
                        }
                    }
                }
                out.push(Node::List {
                    a: Attrs::new(),
                    marker: marker.into(),
                    start: attr(t, "start").and_then(|s| s.parse().ok()).unwrap_or(1),
                    task,
                    tight,
                    c: items,
                });
            }
            "blockquote" => out.push(Node::Blockquote { a: Attrs::new(), c: blocks(ctx, &ks, st) }),
            "pre" => {
                let text = pre_text(ctx, h);
                let lang = ks
                    .iter()
                    .find_map(|k| k.get(ctx.p).and_then(|n| n.as_tag()).and_then(|ct| attr(ct, "class")))
                    .and_then(|c| c.split_whitespace().find_map(|x| x.strip_prefix("language-").map(String::from)))
                    .unwrap_or_default();
                let s = if text.ends_with('\n') { text } else { text + "\n" };
                out.push(Node::Code { a: Attrs::new(), lang, s });
            }
            "hr" => {
                let page = css(t).iter().any(|(k, v)| k.starts_with("page-break") || (k.starts_with("break-") && v == "page"));
                let mut a = Attrs::new();
                if page {
                    a.insert("class".into(), "page-break".into());
                }
                out.push(Node::Hr { a });
            }
            "table" => out.push(table(ctx, h)),
            "dl" => {
                let mut c = vec![];
                // <dl> may group its pairs in <div>s
                let pairs: Vec<NodeHandle> =
                    ks.iter().flat_map(|k| if tag_name(ctx, *k).as_deref() == Some("div") { kids(ctx, *k) } else { vec![*k] }).collect();
                for k in &pairs {
                    match tag_name(ctx, *k).as_deref() {
                        Some("dt") => {
                            let mut runs = vec![];
                            for x in kids(ctx, *k) {
                                inline(ctx, x, st, &mut runs);
                            }
                            c.push(Node::Term { c: trim(imp::inlines(&runs)) });
                        }
                        Some("dd") => c.push(Node::Dd { c: blocks(ctx, &kids(ctx, *k), st) }),
                        _ => {}
                    }
                }
                out.push(Node::Dl { a: Attrs::new(), c });
            }
            "figure" => out.push(Node::Div { a: Attrs::new(), class: "figure".into(), c: blocks(ctx, &ks, st) }),
            _ => {
                // div/section/…: page breaks, then contents inline into the flow
                if css(t).iter().any(|(k, v)| (k == "page-break-before" || k == "break-before") && (v == "always" || v == "page")) {
                    let mut a = Attrs::new();
                    a.insert("class".into(), "page-break".into());
                    out.push(Node::Hr { a });
                }
                out.extend(blocks(ctx, &ks, st));
            }
        }
        set_dir(&mut out[from..], t);
    }
    flush(ctx, &mut inline_run, &mut out);
    out
}

fn trim(mut c: Vec<Node>) -> Vec<Node> {
    if let Some(Node::Str { s }) = c.first_mut() {
        *s = s.trim_start().to_string();
    }
    if let Some(Node::Str { s }) = c.last_mut() {
        *s = s.trim_end().to_string();
    }
    c.retain(|n| !matches!(n, Node::Str { s } if s.is_empty()));
    c
}

/// Formatting of an inline element on top of `st`; its CSS beats its tag (`<b style="font-weight:normal">`).
fn style_of(t: &tl::HTMLTag, name: &str, st: &Style) -> Style {
    let mut s = st.clone();
    match name {
        "b" | "strong" => s.strong = true,
        "i" | "em" | "cite" | "var" | "dfn" => s.emph = true,
        "u" | "ins" => drop(s.ins.get_or_insert_with(Attrs::new)),
        "s" | "del" | "strike" => drop(s.del.get_or_insert_with(Attrs::new)),
        "mark" => s.mark = true,
        "sup" => s.sup = true,
        "sub" => s.sub = true,
        "code" | "kbd" | "samp" | "tt" => s.code = true,
        "a" => s.link = attr(t, "href"),
        _ => {}
    }
    for (k, v) in css(t) {
        match k.as_str() {
            "font-weight" if v == "bold" || v.parse::<u32>().is_ok_and(|n| n >= 600) => s.strong = true,
            "font-weight" if v == "normal" || v.parse::<u32>().is_ok() => s.strong = false,
            "font-style" if v == "italic" => s.emph = true,
            "font-style" if v == "normal" => s.emph = false,
            "text-decoration" | "text-decoration-line" if v.contains("underline") => drop(s.ins.get_or_insert_with(Attrs::new)),
            "text-decoration" | "text-decoration-line" if v.contains("line-through") => drop(s.del.get_or_insert_with(Attrs::new)),
            "color" => drop(s.span.insert("color".into(), v)),
            "background" | "background-color" if v != "transparent" => drop(s.span.insert("bg".into(), v)),
            "font-family" => drop(s.span.insert("font".into(), v.replace(['"', '\''], ""))),
            "font-size" if v.ends_with("pt") || v.ends_with("px") || v.ends_with("em") => drop(s.span.insert("size".into(), v)),
            _ => {}
        }
    }
    s
}

fn inline(ctx: &mut Ctx, h: NodeHandle, st: &Style, runs: &mut Vec<Run>) {
    let Some(node) = h.get(ctx.p) else { return };
    let Some(t) = node.as_tag() else {
        if let Some(raw) = node.as_raw() {
            runs.push(Run::Text(collapse_ws(&decode(&raw.as_utf8_str())), st.clone()));
        }
        return;
    };
    let name = t.name().as_utf8_str().to_lowercase();
    match name.as_str() {
        "br" => return runs.push(Run::Node(Node::Hard, st.clone())),
        "img" => {
            let src = attr(t, "src").unwrap_or_default();
            let alt = attr(t, "alt").unwrap_or_default();
            let mut a = Attrs::new();
            if let Some(w) = attr(t, "width").filter(|w| !w.is_empty()) {
                a.insert("width".into(), if w.chars().all(|c| c.is_ascii_digit()) { format!("{w}px") } else { w });
            }
            let Some(src) = media(ctx, src) else {
                return runs.push(Run::Text(alt, st.clone()));
            };
            return runs.push(Run::Node(Node::Image { a, src, c: if alt.is_empty() { vec![] } else { vec![Node::str(alt)] } }, st.clone()));
        }
        "video" | "audio" => {
            let src = attr(t, "src")
                .or_else(|| kids(ctx, h).iter().find_map(|k| k.get(ctx.p).and_then(|n| n.as_tag()).and_then(|x| attr(x, "src"))))
                .unwrap_or_default();
            if let Some(src) = media(ctx, src) {
                runs.push(Run::Node(Node::Image { a: Attrs::new(), src, c: vec![] }, st.clone()));
            }
            return;
        }
        "script" | "style" | "noscript" | "template" | "head" | "svg" | "input" | "button" | "select" => return,
        _ => {}
    }
    let s = style_of(t, &name, st);
    for k in kids(ctx, h) {
        if is_block(ctx, k) && !runs.is_empty() {
            runs.push(Run::Node(Node::Hard, s.clone())); // block inside inline: keep the line break
        }
        inline(ctx, k, &s, runs);
    }
}

/// A picture, sound or video address: embedded when it is a `data:` URI, as is when its scheme is fine.
fn media(ctx: &mut Ctx, src: String) -> Option<String> {
    embed(ctx, &src).or_else(|| imp::safe_media(&src).then_some(src))
}

/// `data:` URIs become attachments.
fn embed(ctx: &mut Ctx, src: &str) -> Option<String> {
    let rest = src.strip_prefix("data:")?;
    let (mime, b64) = rest.split_once(";base64,")?;
    let kind = mime.split_once('/').filter(|(_, sub)| sub.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)))?.0;
    if !matches!(kind, "image" | "video" | "audio") {
        return None;
    }
    ctx.n_img += 1;
    let ext = mime.rsplit('/').next().unwrap_or("bin").replace("svg+xml", "svg").replace("jpeg", "jpg");
    let name = format!("image{}.{ext}", ctx.n_img);
    ctx.atts.push(Att { name: name.clone(), mime: mime.into(), b64: b64.chars().filter(|c| !c.is_whitespace()).collect() });
    Some(format!("#att:{name}"))
}

fn table(ctx: &mut Ctx, h: NodeHandle) -> Node {
    let mut rows: Vec<Vec<Cell>> = vec![];
    let mut caption = None;
    fn collect(ctx: &Ctx, h: NodeHandle, head: bool, out: &mut Vec<(NodeHandle, bool)>, cap: &mut Option<NodeHandle>) {
        for k in kids(ctx, h) {
            match tag_name(ctx, k).as_deref() {
                Some("tr") => out.push((k, head)),
                Some("thead") => collect(ctx, k, true, out, cap),
                Some("tbody") | Some("tfoot") => collect(ctx, k, false, out, cap),
                Some("caption") => *cap = Some(k),
                _ => {}
            }
        }
    }
    let mut trs = vec![];
    let mut cap = None;
    collect(ctx, h, false, &mut trs, &mut cap);
    if let Some(c) = cap {
        let mut runs = vec![];
        for k in kids(ctx, c) {
            inline(ctx, k, &Style::default(), &mut runs);
        }
        caption = Some(trim(imp::inlines(&runs)));
    }
    for (tr, head) in trs {
        let mut row = vec![];
        for td in kids(ctx, tr) {
            let n = tag_name(ctx, td);
            if !matches!(n.as_deref(), Some("td" | "th")) {
                continue;
            }
            let t = td.get(ctx.p).and_then(|x| x.as_tag()).unwrap();
            let mut align = attr(t, "align").unwrap_or_default();
            let mut bg = attr(t, "bgcolor").unwrap_or_default();
            for (k, v) in css(t) {
                if k == "text-align" {
                    align = v;
                } else if k == "background" || k == "background-color" {
                    bg = v;
                }
            }
            let mut b = blocks(ctx, &kids(ctx, td), &Style::default());
            if b.iter()
                .all(|x| matches!(x, Node::Para { c, .. } if c.iter().all(|y| matches!(y, Node::Str { s } if s.trim_matches(['\u{a0}', ' ']).is_empty()))))
            {
                b.clear();
            }
            row.push(Cell {
                blocks: b,
                colspan: attr(t, "colspan").and_then(|v| v.parse().ok()).unwrap_or(1),
                rowspan: attr(t, "rowspan").and_then(|v| v.parse().ok()).unwrap_or(1),
                head: head || n.as_deref() == Some("th"),
                align: if ["left", "center", "right"].contains(&align.as_str()) { align } else { String::new() },
                bg,
            });
        }
        rows.push(row);
    }
    imp::table(rows, vec![], caption)
}
