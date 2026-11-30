//! Djot text → XAST (via jotdown events).
use crate::ast::{Attrs, Node, merge_str};
use crate::imp::too_deep;
use jotdown::{
    Alignment, AttributeKind, Attributes, Container, Event, LinkType, ListBulletType as Bul, ListKind, OrderedListNumbering as Num, OrderedListStyle as Sty,
};

pub fn attrs(a: &Attributes) -> Attrs {
    let mut m = Attrs::new();
    for (k, v) in a.iter() {
        let v = v.to_string();
        match k {
            AttributeKind::Class => {
                let c = m.entry("class".into()).or_default();
                if !c.is_empty() {
                    c.push(' ');
                }
                c.push_str(&v);
            }
            AttributeKind::Id => {
                m.insert("id".into(), v);
            }
            AttributeKind::Pair { key } => {
                m.insert(key.to_string(), v);
            }
            AttributeKind::Comment => {}
        }
    }
    m
}

fn bullet(b: Bul) -> &'static str {
    match b {
        Bul::Dash => "-",
        Bul::Star => "*",
        Bul::Plus => "+",
    }
}

fn ordered_marker(n: Num, s: Sty) -> String {
    let d = match n {
        Num::Decimal => "1",
        Num::AlphaLower => "a",
        Num::AlphaUpper => "A",
        Num::RomanLower => "i",
        Num::RomanUpper => "I",
    };
    match s {
        Sty::Period => format!("{d}."),
        Sty::Paren => format!("{d})"),
        Sty::ParenParen => format!("({d})"),
    }
}

fn open(c: &Container, a: Attrs) -> Option<Node> {
    use Container as C;
    let e = Vec::new;
    Some(match c {
        C::Document | C::Section { .. } => return None,
        C::Paragraph => Node::Para { a, c: e() },
        C::Heading { level, .. } => Node::Heading { a, level: *level as u8, c: e() },
        C::Blockquote => Node::Blockquote { a, c: e() },
        C::List { kind, tight } => {
            let (marker, start, task) = match kind {
                ListKind::Unordered(b) => (bullet(*b).to_string(), 1, false),
                ListKind::Task(b) => (bullet(*b).to_string(), 1, true),
                ListKind::Ordered { numbering, style, start } => (ordered_marker(*numbering, *style), *start, false),
            };
            Node::List { a, marker, start, task, tight: *tight, c: e() }
        }
        C::ListItem => Node::Item { checked: None, c: e() },
        C::TaskListItem { checked } => Node::Item { checked: Some(*checked), c: e() },
        C::DescriptionList => Node::Dl { a, c: e() },
        C::DescriptionTerm => Node::Term { c: e() },
        C::DescriptionDetails => Node::Dd { c: e() },
        C::Footnote { label } => Node::Footnote { label: label.to_string(), c: e() },
        C::Table => Node::Table { a, c: e() },
        C::TableRow { head } => Node::Row { head: *head, c: e() },
        C::TableCell { alignment, head } => Node::Cell {
            head: *head,
            align: match alignment {
                Alignment::Unspecified => "",
                Alignment::Left => "left",
                Alignment::Center => "center",
                Alignment::Right => "right",
            }
            .into(),
            c: e(),
        },
        C::Caption => Node::Caption { c: e() },
        C::Div { class } => Node::Div { a, class: class.to_string(), c: e() },
        C::CodeBlock { language } => Node::Code { a, lang: language.to_string(), s: String::new() },
        C::RawBlock { format } => Node::Raw { a, format: format.to_string(), s: String::new() },
        C::LinkDefinition { .. } => Node::Span { a: Attrs::new(), c: e() }, // discarded on close
        C::Span => Node::Span { a, c: e() },
        C::Link(url, kind) => Node::Link {
            a,
            href: match kind {
                LinkType::Email => format!("mailto:{url}"),
                _ => url.to_string(),
            },
            c: e(),
        },
        C::Image(src, _) => Node::Image { a, src: src.to_string(), c: e() },
        C::Verbatim => Node::Verb { a, s: String::new() },
        C::Math { display } => Node::Math { display: *display, s: String::new() },
        C::RawInline { format } => Node::RawI { format: format.to_string(), s: String::new() },
        C::Subscript => Node::Sub { a, c: e() },
        C::Superscript => Node::Sup { a, c: e() },
        C::Insert => Node::Ins { a, c: e() },
        C::Delete => Node::Del { a, c: e() },
        C::Strong => Node::Strong { a, c: e() },
        C::Emphasis => Node::Emph { a, c: e() },
        C::Mark => Node::Mark { a, c: e() },
    })
}

fn text(top: &mut Node, t: &str) {
    match top {
        Node::Verb { s, .. } | Node::Math { s, .. } | Node::RawI { s, .. } | Node::Code { s, .. } | Node::Raw { s, .. } => s.push_str(t),
        n => {
            if let Some(c) = n.kids_mut() {
                c.push(Node::str(t))
            }
        }
    }
}

fn push(top: &mut Node, n: Node) {
    if let Some(c) = top.kids_mut() {
        c.push(n)
    }
}

/// jotdown recurses per nested block: source beyond this many levels (per line / open fences) becomes text before it gets there.
const SRC_DEPTH: usize = 200;

/// Length of the block-container marker (`> `, `- [ ] `, `1. `, `[^x]: ` …) `l` starts with. Generous: it only has to find them all.
fn marker(l: &str) -> Option<usize> {
    let k = if l.starts_with("[^") { l.find("]:")? + 2 } else { l.find([' ', '\t', '\r', '\n']).unwrap_or(l.len()) };
    let (head, end) = (l.get(..k)?, l[..k].chars().next_back()?);
    let ok =
        head.starts_with("[^") || "-+*:>".contains(head) || ".)".contains(end) && head.chars().rev().skip(1).all(|c| c.is_ascii_alphanumeric() || c == '(');
    let task = l[k..].starts_with(" [ ] ") || l[k..].starts_with(" [x] ") || l[k..].starts_with(" [X] ");
    ok.then_some(if task { k + 4 } else { k })
}

/// Up to 0.1.4 a non-breaking space at the end of a paragraph (every blank paragraph) was written `\ `, which Djot reads as a
/// backslash. `next`: the line after; `lead`: where the text of `l` starts.
fn blank_ends(l: &str, lead: usize, next: Option<&str>) -> Option<String> {
    let body = l.trim_end_matches(['\r', '\n']);
    let (mut k, mut n) = (body, 0);
    while let Some(rest) = k.strip_suffix("\\ ").filter(|r| r.bytes().rev().take_while(|b| *b == b'\\').count() % 2 == 0) {
        (k, n) = (rest, n + 1);
    }
    // before another line of text it is a hard break
    let last = k.len() <= lead || next.is_none_or(|l| l.trim_matches(['>', ' ', '\t', '\r', '\n']).is_empty());
    (n > 0 && last).then(|| format!("{k}{}{}", "\u{a0}".repeat(n), &l[body.len()..]))
}

/// Absurdly nested source (an attack, a broken converter): the first marker too deep is escaped, so the rest of that line is text.
fn tame(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let mut divs: Vec<usize> = vec![]; // open `:::` fences
    let mut code = 0; // ticks of the open code block (top-level ones: those are not nested)
    let mut blank = true; // a code block starts after a blank line
    let mut inner = false; // in a code block inside a list or quote (as far as one can tell)
    let mut lines = src.split_inclusive('\n').peekable();
    while let Some(l) = lines.next() {
        let t = l.trim_end();
        let ticks = t.len() - t.trim_start_matches('`').len();
        let verbatim = code > 0;
        if verbatim && ticks >= code && ticks == t.len() {
            code = 0;
        } else if !verbatim && blank && ticks >= 3 && t[ticks..].trim().chars().all(|c| c.is_alphanumeric() || "=_+#.-".contains(c)) {
            code = ticks;
        }
        blank = code == 0 && (t.is_empty() || verbatim || t.starts_with('{') && t.ends_with('}'));
        if verbatim || code > 0 {
            out.push_str(l);
            continue;
        }
        let ind = |i: usize| l.len() - l[i..].trim_start_matches([' ', '\t']).len();
        let (mut i, mut n, mut cut) = (ind(0), ind(0), None);
        while let Some(k) = marker(&l[i..]) {
            if n >= SRC_DEPTH {
                cut = Some(i + l[i..i + k].find(|c: char| ".)-+*:>".contains(c)).unwrap_or(0));
                break;
            }
            (i, n) = (ind(i + k), n + 1);
        }
        inner ^= l[i..].starts_with("```");
        if !inner
            && cut.is_none()
            && let Some(s) = blank_ends(l, i, lines.peek().copied())
        {
            out.push_str(&s);
            continue;
        }
        let colons = l[i..].len() - l[i..].trim_start_matches(':').len();
        if colons >= 3 {
            let bare = l[i + colons..].trim().is_empty();
            if bare && divs.last().is_some_and(|d| colons >= *d) {
                divs.pop();
            } else if divs.len() < SRC_DEPTH {
                divs.push(colons);
            } else {
                cut = Some(i);
            }
        }
        let rule = l.chars().all(|c| "-* \t\r\n".contains(c)); // `* * * …` is a thematic break, not nested lists
        let at = cut.filter(|_| !rule).unwrap_or(l.len());
        out.push_str(&l[..at]);
        if at < l.len() {
            out.push('\\');
        }
        out.push_str(&l[at..]);
    }
    out
}

/// Parse Djot into a canonical XAST document. Footnotes are collected at the end.
pub fn parse(src: &str) -> Node {
    let mut stack = vec![Node::Doc { a: Attrs::new(), c: vec![] }];
    let mut kept: Vec<bool> = vec![]; // per open container: on the stack, or flattened into its parent (too deep)
    let mut section = Attrs::new(); // jotdown puts a heading's attributes on the section it starts
    let mut notes = vec![];
    for ev in jotdown::Parser::new(&tame(src)) {
        let top = stack.last_mut().unwrap();
        match ev {
            Event::Start(c, a) => {
                let mut a = attrs(&a);
                match c {
                    Container::Section { .. } => section = a,
                    Container::Document => {}
                    _ => {
                        if matches!(c, Container::Heading { .. }) {
                            a.append(&mut section);
                        }
                        if let Some(n) = open(&c, a) {
                            let keep = match &n {
                                Node::Item { .. } | Node::Term { .. } | Node::Dd { .. } => kept.last() != Some(&false),
                                n => !too_deep(n, stack.len()),
                            };
                            kept.push(keep);
                            if keep {
                                stack.push(n)
                            }
                        }
                    }
                }
            }
            Event::End(c) => {
                if matches!(c, Container::Document | Container::Section { .. }) || kept.pop() == Some(false) {
                    continue;
                }
                let n = stack.pop().unwrap();
                if matches!(c, Container::LinkDefinition { .. }) {
                    continue;
                }
                if let Node::Footnote { .. } = n {
                    notes.push(n);
                } else {
                    push(stack.last_mut().unwrap(), n);
                }
            }
            Event::Str(s) => text(top, &s),
            Event::FootnoteReference(l) => push(top, Node::FnRef { label: l.to_string() }),
            Event::Symbol(s) => push(top, Node::Sym { s: s.to_string() }),
            Event::LeftSingleQuote => text(top, "‘"),
            Event::RightSingleQuote => text(top, "’"),
            Event::LeftDoubleQuote => text(top, "“"),
            Event::RightDoubleQuote => text(top, "”"),
            Event::Ellipsis => text(top, "…"),
            Event::EnDash => text(top, "–"),
            Event::EmDash => text(top, "—"),
            Event::NonBreakingSpace => text(top, "\u{a0}"),
            Event::Softbreak => push(top, Node::Soft),
            Event::Hardbreak => push(top, Node::Hard),
            Event::ThematicBreak(a) => push(top, Node::Hr { a: attrs(&a) }),
            Event::Escape | Event::Blankline | Event::Attributes(_) => {}
        }
    }
    let mut doc = stack.into_iter().next().unwrap();
    if let Some(c) = doc.kids_mut() {
        c.extend(notes);
        *c = merge_str(std::mem::take(c));
    }
    doc
}
