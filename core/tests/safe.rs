//! What a document can do to the page it is saved as, and to itself on a save and reopen.
use std::fmt::Write;
use xcore::{
    ast::{Attrs, Node},
    file,
    html::{Att, math},
    md,
    parse::parse,
    write::{normalize, write},
};

fn body(src: &str) -> String {
    file::render_body(&parse(src), &[])
}
fn node(json: &str) -> Node {
    serde_json::from_str(json).unwrap()
}
/// write → parse gives the same tree back
fn keeps(n: Node) -> String {
    let a = normalize(Node::Doc { a: Attrs::new(), c: vec![n] });
    let out = write(&a);
    assert_eq!(normalize(parse(&out)), a, "{out}");
    out
}

// ── nothing in a file runs ──

#[test]
fn math_is_text() {
    for tex in [r"\text{<img src=x onerror=a()>}", "</annotation></semantics></math><img src=x>", r"\operatorname{<img src=x>}", r"\bad{<img src=x>"] {
        let m = math(tex, false);
        assert!(!m.contains("<img"), "{m}");
        assert!(m.starts_with("<math") && m.ends_with("</math>"), "{m}");
    }
    assert!(math("a^2", true).contains(r#"<annotation encoding="application/x-tex">a^2</annotation>"#));
    assert!(math(r"\operatorname{rank} A", false).contains("<mi>rank</mi>"));
}

#[test]
fn shape_attributes_are_escaped() {
    for k in ["fill", "stroke", "sw"] {
        for kind in ["rect", "roundrect", "ellipse", "line", "arrow"] {
            let h = body(&format!("{{kind={kind} {k}=\"\\\"><img src=x>\"}}\n::: shape\nt\n:::\n\np\n"));
            assert!(!h.contains("<img"), "{h}");
        }
    }
}

#[test]
fn style_cannot_be_closed() {
    let src = "``` =meta\ntitle: C:\\\nheader: {title}\nfooter: </style><script>1</script>\nfont: x;}</style><script>2</script>\n```\n\n``` =css\n</STYLE><script>3</script>\n.a::before { content: \"a < b\" }\n```\n\nhi\n";
    let h = file::build(parse(src), &[]);
    let head = &h[..h.find("</head>").unwrap()];
    assert_eq!(head.to_lowercase().matches("</style").count(), 1, "{head}");
    assert!(h.contains(r#"@top-center{content:"C:\\";"#), "a backslash does not swallow the quote");
    assert!(h.contains("content: \"a < b\""), "CSS is kept");
    assert_eq!(parse(&file::read(&h).src), parse(src), "the source is found again");
    let title = "``` =meta\ntitle: The <script> tag\nheader: {title}\n```\n\nhi\n";
    assert_eq!(parse(&file::read(&file::build(parse(title), &[])).src), parse(title));
}

#[test]
fn links_and_pictures_use_known_schemes() {
    for u in ["javascript:a`1`", "JAVASCRIPT:a%281%29", "vbscript:x", "data:text/html,x"] {
        assert!(body(&format!("[x]({u})")).contains("<a>x</a>"), "{u}");
        assert!(body(&format!("![x]({u})")).contains("src=\"\""), "{u}");
    }
    for u in ["http://a.b/c", "https://a.b", "mailto:a@b.c", "tel:+1", "file:///a", "a/b.html", "#x", "?q=a:b", "/a:b"] {
        assert!(body(&format!("[x]({u})")).contains(&format!("href=\"{u}\"")), "{u}");
    }
    for u in ["data:image/png;base64,AA", "data:video/mp4;base64,AA", "a.png", "https://a.b/c.png"] {
        assert!(body(&format!("![x]({u})")).contains(&format!("src=\"{u}\"")), "{u}");
    }
}

fn raw(h: &str) -> String {
    body(&format!("``` =html\n{h}\n```")).trim().to_string()
}

#[test]
fn raw_html_is_cleaned_when_shown() {
    for (src, want) in [
        ("<script>a()</script>b", "b"),
        ("<SCRIPT src=x></SCRIPT >b", "b"),
        ("<img src=x onerror=a()>", "<img src=\"x\">"),
        ("<img/src=x/onerror=a() alt='a>b'>", "<img src=\"x/onerror=a()\" alt=\"a&gt;b\">"),
        ("<a href=\" java&Tab;script&colon;a()\">x</a>", "<a>x</a>"),
        ("<a href='&#106;&#x61vascript:a()'>x</a>", "<a>x</a>"),
        ("<a href=\"data:text/html,x\">x</a>", "<a>x</a>"),
        ("<svg><animate attributeName=href values=\"x;javascript:a()\"/></svg>", "<svg><animate attributeName=\"href\"/></svg>"),
        ("<iframe srcdoc='<b>'>x</iframe><object data=x></object><embed src=x><base href=x><meta http-equiv=refresh>", ""),
        ("<form action=x><input><button>go</button></form>", "go"),
        ("<style><img src=x onerror=a()></style>", "<style>\\3c img src=x onerror=a()></style>"),
        ("<svg><style><![CDATA[.a{fill:red}]]></style></svg>", "<svg><style>.a{fill:red}</style></svg>"),
        ("<title><b title=\"</title><img src=x onerror=a()>\"></title>", "<title><b title=\"&lt;/title&gt;&lt;img src=x onerror=a()&gt;\"></title>"),
        ("a <!-- <img src=x onerror=a()> --> b", "a  b"),
        ("<img src=x onerror=a()", "&lt;img src=x onerror=a()"),
        ("1 < 2 <3", "1 &lt; 2 &lt;3"),
        ("<a<b onclick=a()>", "&lt;a<b>"),
    ] {
        assert_eq!(raw(src), want, "{src}");
    }
    // fragments joined by the reader's browser
    assert!(body("`<img `{=html}`src=x onerror=a()>`{=html}").contains("&lt;img src=x onerror=a()>"));
}

#[test]
fn harmless_raw_html_is_kept_as_is() {
    for h in [
        "<b class=\"x\" style=\"color:red\">a &amp; b</b>",
        "<style>.a > .b { color: red }</style>",
        "<svg viewBox=\"0 0 10 10\" xmlns=\"http://www.w3.org/2000/svg\"><path d=\"M0,0L1,1\" fill=\"none\"/><use xlink:href=\"#a\"/></svg>",
        "<img src=\"data:image/png;base64,AA\" alt=\"\"><br/><video controls src=\"a.mp4\"></video>",
        "<details open><summary>s</summary><a href=\"https://x.y/?a=1&amp;b=2\">é</a></details>",
    ] {
        assert_eq!(raw(h), h);
    }
    // the source is not touched
    let src = "``` =html\n<script>a()</script>\n```\n";
    let h = file::build(parse(src), &[]);
    assert_eq!(file::read(&h).src, src);
    assert!(!h[h.find("<main").unwrap()..h.find("</main>").unwrap()].contains("<script"));
}

#[test]
fn sha256_vectors() {
    let hex = |d: &[u8]| {
        file::sha256(d).iter().fold(String::new(), |mut o, b| {
            write!(o, "{b:02x}").unwrap();
            o
        })
    };
    assert_eq!(hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    assert_eq!(hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    assert_eq!(hex(&[b'a'; 1_000_000]), "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0");
    assert_eq!(hex(&[b'a'; 55]), "9f4390f8d30c2dd92ec9f095b65e2b9ae9b0a925a5258e241c9f1e910f734318");
    assert_eq!(hex(&[b'a'; 56]), "b35439a4ac6f0948b6d6f9e3c6af0f5f590ce20f1bde7090ef7970686ec6738a");
    assert_eq!(hex(&[b'a'; 64]), "ffe054fe7ae0cb6dc65c3af9b61d5209f439851db43d0ba5997337df154668eb");
}

#[test]
fn policy_comes_first_and_names_every_script() {
    for (src, n) in [("hi\n", 2), ("``` =meta\ndisplay: web\n```\n\nhi\n", 1)] {
        let h = file::build(parse(src), &[]);
        assert!(h.contains("<meta charset=\"utf-8\">\n<meta http-equiv=\"Content-Security-Policy\" content=\"script-src 'sha256-"), "{src}");
        let policy = &h[h.find("script-src").unwrap()..][..h[h.find("script-src").unwrap()..].find('"').unwrap()];
        assert_eq!(policy.matches("'sha256-").count(), n);
        assert!(!policy.contains("unsafe") && !policy.contains("default-src"));
        assert_eq!(h.matches("<script>").count(), n, "every script that runs has a hash");
    }
}

/// The real thing, where a browser is installed.
#[test]
fn chromium_runs_only_our_scripts() {
    let dir = std::env::temp_dir().join(format!("writy-safe-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let dom = |name: &str, html: &str| -> Option<String> {
        let f = dir.join(name);
        std::fs::write(&f, html).unwrap();
        let out = std::process::Command::new("chromium")
            .args(["--headless", "--no-sandbox", "--disable-gpu", "--virtual-time-budget=3000", "--dump-dom"])
            .arg(format!("--user-data-dir={}", dir.join("profile").display()))
            .arg(&f)
            .output()
            .ok()?;
        Some(String::from_utf8_lossy(&out.stdout).into_owned())
    };
    let src = "# Hi\n\n``` =html\n<script>document.title='RAN'</script><img src=x onerror=\"document.title='RAN'\"><svg><circle r=\"3\"/></svg>\n```\n\n$`\\text{<img src=x onerror=document.title='RAN'>}`\n";
    let h = file::build(parse(src), &[]);
    // the policy alone must hold too: the same payload put into the page unfiltered
    let unfiltered = h.replace("</main>", "<script>document.title='RAN'</script><img src=x onerror=\"document.title='RAN'\"></main>");
    let edited = h.replacen("# Hi", "# Ho", 1);
    let control = unfiltered.replace("script-src", "x-src");
    let has_browser = std::process::Command::new("chromium").arg("--version").output().is_ok();
    if !has_browser {
        eprintln!("SKIPPED: chromium is not installed");
    }
    if let Some(d) = dom("control.html", &control).filter(|d| !d.is_empty()) {
        assert!(d.contains("<title>RAN</title>"), "the payload does run without the policy");
        for (name, html) in [("plain.html", &h), ("unfiltered.html", &unfiltered)] {
            let d = dom(name, html).unwrap();
            assert!(d.contains("<title>Hi</title>"), "{name}: a payload ran");
            assert!(d.contains("jw-pg-sheet\"") && d.contains("<circle"), "{name}: the pager runs, SVG stays");
            assert!(!d.contains("class=\"jw-stale\""), "{name}");
        }
        assert!(dom("edited.html", &edited).unwrap().contains("class=\"jw-stale\""), "the stale check runs");
    }
    std::fs::remove_dir_all(&dir).ok();
}

// ── reading a file ──

#[test]
fn source_text_is_not_the_page() {
    let att = vec![Att { name: "logo.png".into(), mime: "image/png".into(), b64: "UkVBTA==".into() }];
    let src = "```\n<img data-att=\"logo.png\" src=\"data:image/png;base64,RkFLRQ==\">\n```\n\n``` =html\n<img data-att=\"logo.png\" src=\"data:image/png;base64,RkFLRQ==\">\n```\n\n![x](#att:logo.png)\n";
    let o = file::read(&file::build(parse(src), &att));
    assert_eq!((o.atts.len(), o.atts[0].b64.as_str()), (1, "UkVBTA=="));
    // a second source in an older file (raw HTML was not filtered then)
    let h = file::build(parse("real\n"), &[]).replace("</main>", "<script type=\"text/x-djot\" id=\"jw-src\">\nfake\n</script></main>");
    let o = file::read(&h);
    assert_eq!((o.src.as_str(), o.stale), ("real\n", false));
}

#[test]
fn heading_attributes_survive() {
    assert_eq!(write(&parse("{#intro .x align=center}\n# Title\n\n## Sub\n")), "{#intro .x align=center}\n# Title\n\n## Sub\n");
    assert!(body("{#intro align=center}\n# Title").contains("<h1 id=\"intro\" style=\"text-align:center\">"));
    let toc = body("::: toc\n:::\n\n{#a}\n# Z\n\n# A\n");
    assert!(toc.contains("href=\"#a-2\">A<") && toc.contains("<h1 id=\"a-2\">A<"), "{toc}");
}

#[test]
fn deep_nesting_is_flattened() {
    let deep = |s: &str| {
        let d = parse(s);
        assert!(serde_json::from_str::<Node>(&serde_json::to_string(&d).unwrap()).is_ok(), "fits serde's recursion limit");
        assert!(d.text().ends_with("end"), "{}", d.text());
        let w = write(&d);
        assert_eq!(parse(&w).text(), d.text());
        file::build(d, &[]);
    };
    let run = move || {
        deep(&format!("{}end", "> ".repeat(5000)));
        deep(&format!("{}end", "- ".repeat(5000)));
        deep(&format!("{}end", "- [ ] ".repeat(5000)));
        deep(&format!("{}end", "1. ".repeat(5000)));
        deep(&format!("{}end", ": ".repeat(5000)));
        deep(&format!("{}end", "[^a b]: ".repeat(5000)));
        deep(&format!("{}end", "::: a\n".repeat(5000)));
        deep(&format!("{}end{}", "{_".repeat(3000), "_}".repeat(3000)));
        deep(&format!("{}end", (0..400).map(|i| format!("{}- x\n\n", " ".repeat(i))).collect::<String>() + &" ".repeat(400) + "- "));
    };
    // about what WASM has
    std::thread::Builder::new().stack_size(1 << 20).spawn(run).unwrap().join().unwrap();
    // an ordinary depth, and a long rule, are not touched
    for s in [format!("{}x", "> ".repeat(20)), "* ".repeat(400)] {
        assert!(!write(&parse(&s)).contains('\\'));
    }
}

// ── writing ──

#[test]
fn writer_keeps_what_djot_can_hold() {
    let para = |inl: &str| node(&format!(r#"{{"t":"para","c":[{{"t":"str","s":"a "}},{inl},{{"t":"str","s":" z"}}]}}"#));
    for s in ["`", "a`", "`a", "`a`", "``", "a"] {
        keeps(para(&format!(r#"{{"t":"verb","s":"{s}"}}"#)));
        keeps(para(&format!(r#"{{"t":"math","s":"{s}"}}"#)));
        keeps(para(&format!(r#"{{"t":"raw_i","format":"x","s":"{s}"}}"#)));
    }
    keeps(node(r#"{"t":"para","c":[{"t":"verb","s":""},{"t":"str","s":"x"}]}"#));
    keeps(node(r#"{"t":"heading","level":2,"c":[{"t":"str","s":"a"},{"t":"hard"},{"t":"str","s":"- b"}]}"#));
    let out = keeps(node(
        r#"{"t":"table","c":[{"t":"row","c":[{"t":"cell","c":[{"t":"link","href":"http://x/a|b","c":[{"t":"str","s":"q"}]}]},{"t":"cell","c":[{"t":"span","a":{"comment":"a|b"},"c":[{"t":"str","s":"q"}]}]}]}]}"#,
    ));
    assert_eq!(out, "| [q](http://x/a%7Cb) | [q]{comment=\"a\\|b\"} |\n");
}

#[test]
fn lists_with_empty_items_and_letters() {
    let item = r#"{"t":"item","c":[{"t":"para","c":[{"t":"str","s":"x"}]}]}"#;
    let none = r#"{"t":"item","c":[]}"#;
    let list = |m: &str, start: usize, items: &str| node(&format!(r#"{{"t":"list","marker":"{m}","start":{start},"tight":true,"c":[{items}]}}"#));
    for items in [none.to_string(), format!("{none},{item}"), format!("{item},{none}"), format!("{item},{none},{item}")] {
        keeps(list("-", 1, &items));
        keeps(list("1.", 1, &items));
        keeps(node(&format!(
            r#"{{"t":"div","class":"table","c":[{{"t":"list","marker":"-","tight":true,"c":[{{"t":"item","c":[{{"t":"list","marker":"-","tight":true,"c":[{items}]}}]}}]}}]}}"#
        )));
    }
    for start in 1..=26 {
        for n in [1, 2, 3, 27] {
            for m in ["a.", "A)", "(a)"] {
                keeps(list(m, start, &vec![item; n].join(",")));
            }
        }
    }
    assert!(keeps(list("a.", 9, &[item; 2].join(","))).starts_with("i. x\nj. x"), "letters stay where they can");
}

#[test]
fn footnotes_are_checked_like_blocks() {
    for c in [
        r#"{"t":"str","s":"pay $"},{"t":"math","s":"x"}"#,
        r#"{"t":"emph","c":[{"t":"str","s":"a"},{"t":"emph","c":[{"t":"str","s":"b"}]}]},{"t":"str","s":"x"}"#,
    ] {
        keeps(node(&format!(r#"{{"t":"footnote","label":"1","c":[{{"t":"para","c":[{c}]}}]}}"#)));
    }
}

#[test]
fn links_inside_the_page() {
    let h = body("a[^1] b[^1]\n\n[^1]: see [^2]\n\n[^2]: second [^1]\n");
    assert!(h.contains("<li id=\"fn-2\"><p>second"), "{h}");
    assert_eq!((h.matches("id=\"fnref-1\"").count(), h.matches("id=\"fnref-2\"").count()), (1, 1));
    let h = body("[My Heading][] [k](#Keep)\n\n# My Heading\n");
    assert!(h.contains("href=\"#my-heading\"") && h.contains("href=\"#Keep\""), "{h}");
}

#[test]
fn printing_ignores_the_screen_sheet() {
    assert!(file::build(parse("x"), &[]).contains("@media print{.jw-book{width:auto!important;zoom:1!important}"));
}

#[test]
fn markdown_export_is_read_back() {
    for s in [
        "````\n```\nx\n```\n````\n",
        "1\\. no list",
        "12\\) no",
        "\\- no",
        "\\+ no",
        "a\\\n\\- no",
        "\\=== no",
        "\\-\\-\\- x",
        "a ``b`` c",
        "a `` `b` `` c",
        "-5 and 1.5 and 3) no",
    ] {
        let d = normalize(parse(s));
        let m = md::export(&d);
        assert_eq!(normalize(md::import(&m)).text(), d.text(), "{m}");
        assert!(!matches!(md::import(&m).kids()[0], Node::List { .. }), "{m}");
    }
    assert_eq!(md::export(&parse("-5 and 1.5")), "-5 and 1.5\n");
}

// ── ordinary documents stay as they are ──

#[test]
fn raw_html_keeps_what_is_harmless() {
    let b = body("a `<!--`{=html} secret `-->`{=html} b");
    assert!(b.contains("<!-- secret -->"), "{b}");
    let b = body("``` =html\n<style>@media (width <= 600px){p{color:red}} </style><img alt=\"JavaScript: intro\" src=\"a.png\">\n```\n");
    assert!(b.contains("(width <= 600px)") && b.contains("JavaScript: intro"), "{b}");
    let many = format!("``` =html\n{}\n```\n", "<style>".repeat(20_000));
    let t = std::time::Instant::now();
    body(&many);
    assert!(t.elapsed().as_secs() < 5, "{:?}", t.elapsed());
}

#[test]
fn links_to_other_programs_stay() {
    for u in ["ftp://a.b/c", "sms:1", "webcal://x", "zotero://select/1"] {
        assert!(body(&format!("[x]({u})")).contains(&format!("href=\"{u}\"")), "{u}");
    }
}

#[test]
fn code_is_never_tamed() {
    for line in [format!("{}- x", " ".repeat(300)), "0. ".repeat(250), "> ".repeat(300)] {
        for fence in ["```", "``` rust", "``` =html"] {
            let src = format!("para\n\n{fence}\n{line}\n```\n");
            assert!(
                serde_json::to_string(&parse(&src)).unwrap().contains(&serde_json::to_string(line.trim_end()).unwrap().trim_matches('"').to_string()),
                "{src}"
            );
        }
    }
}

#[test]
fn blank_paragraphs_and_spaces_stay() {
    let n = "\u{a0}";
    for t in [n.to_string(), format!("a{n}"), format!("a{n}{n}"), format!("a {n}"), format!("{n} x"), format!("a{n}b"), format!("a{n} b")] {
        for node in [
            Node::para(vec![Node::str(&t)]),
            Node::Heading { a: Attrs::new(), level: 2, c: vec![Node::str(&t)] },
            Node::Blockquote { a: Attrs::new(), c: vec![Node::para(vec![Node::str(&t)]), Node::para(vec![Node::str("z")])] },
        ] {
            keeps(node);
        }
    }
    // as 0.1.4 wrote them
    let is = |src: &str, out: &str| assert_eq!(write(&parse(src)), out, "{src:?}");
    is("a\n\n\\ \n\nb\n", "a\n\n\u{a0}\n\nb\n");
    is("a\\ \\ \n\nb\n", "a\u{a0}\u{a0}\n\nb\n");
    is("- \\ \n- b\n", "- \u{a0}\n- b\n");
    is("> a\n>\n> \\ \n", "> a\n>\n> \u{a0}\n");
    // a hard break and code are left alone
    assert!(serde_json::to_string(&parse("a\\ \nb\n")).unwrap().contains("hard"));
    assert!(serde_json::to_string(&parse("- x\n\n  ```\n  cmd \\ \n\n  ```\n")).unwrap().contains("cmd \\\\"));
}

// ── kept on a save and reopen ──

fn doc(c: Vec<Node>) -> Node {
    Node::Doc { a: Attrs::new(), c }
}
fn verb(s: &str) -> Node {
    Node::Verb { a: Attrs::new(), s: s.into() }
}
fn span(k: &str, v: &str, s: &str) -> Node {
    Node::Span { a: Attrs::from([(k.into(), v.into())]), c: vec![Node::str(s)] }
}

#[test]
fn what_follows_code_or_math_stays() {
    let math = |s: &str| Node::Math { display: false, s: s.into() };
    for first in [verb("a"), math("a"), Node::RawI { format: "x".into(), s: "a".into() }] {
        for next in [
            Node::Hard,
            verb("b"),
            math("b"),
            Node::str("\" x"),
            Node::str("[0] `x` *y*"),
            Node::str("\\"),
            Node::Mark { a: Attrs::new(), c: vec![Node::str("m")] },
            Node::Ins { a: Attrs::new(), c: vec![Node::str("m")] },
        ] {
            keeps(Node::para(vec![Node::str("\\"), first.clone(), next.clone(), Node::str("z")]));
            keeps(Node::para(vec![Node::Link { a: Attrs::new(), href: "u".into(), c: vec![first.clone(), next, Node::str("z")] }]));
        }
    }
    assert_eq!(write(&parse("`a` b `c`, `d`")), "`a` b `c`, `d`\n");
}

#[test]
fn a_blank_line_in_a_text_does_not_break_its_markup() {
    let alt = "A cat\n\nmade up automatically\r\n";
    let img = Node::Image { a: Attrs::new(), src: "#att:p.png".into(), c: vec![Node::str(alt)] };
    assert_eq!(write(&doc(vec![Node::para(vec![img])])), "![A cat made up automatically ](#att:p.png)\n");
    assert_eq!(write(&doc(vec![Node::para(vec![span("comment", "one\n\ntwo", "x")])])), "[x]{comment=\"one two\"}\n");
}

#[test]
fn a_backtick_in_a_comment_keeps_the_table_row() {
    let cell = |n: Node| Node::Cell { head: false, align: String::new(), c: vec![n] };
    let row = Node::Row { head: false, c: vec![cell(span("comment", "use ` | here", "Pen")), cell(Node::str("keep"))] };
    keeps(Node::Table { a: Attrs::new(), c: vec![row] });
}

#[test]
fn every_definition_of_a_term_stays() {
    let dd = |s: &str| Node::Dd { c: vec![Node::para(vec![Node::str(s)])] };
    let out = keeps(Node::Dl { a: Attrs::new(), c: vec![Node::Term { c: vec![Node::str("T")] }, dd("one"), dd("two"), dd("three")] });
    assert!(out.contains("two") && out.contains("three"), "{out}");
}

#[test]
fn a_picture_in_any_caption_paragraph_stays() {
    let att = Att { name: "p.png".into(), mime: "image/png".into(), b64: "AAAA".into() };
    let html = file::build(parse("::: table\n- - x\n\n![](#att:p.png)\n\ncaption\n:::\n"), &[att]);
    assert_eq!(file::read(&html).atts.len(), 1);
}

#[test]
fn an_attachment_cannot_hold_markup() {
    let att = Att { name: "a.bin".into(), mime: "x".into(), b64: "AA</SCRIPT><h1>é+/=".into() };
    let html = file::build(parse("x"), &[att]);
    assert!(!html.contains("<h1>") && html.contains("\nAA/SCRIPTh1+/=\n"), "{html}");
}

#[test]
fn long_input_takes_no_time() {
    let t = std::time::Instant::now();
    let long = parse(&"lorem ipsum ".repeat(60_000));
    write(&long);
    body(&format!("``` =html\n{}\n```\n", "<!--".repeat(100_000)));
    // built, not parsed: numbering equal headings takes the parser itself long
    let heads = (0..6000).map(|_| Node::Heading { a: Attrs::new(), level: 1, c: vec![Node::str("Notes")] }).collect();
    let h = file::build(doc(heads), &[]);
    assert!(h.contains("id=\"notes-6000\""));
    assert!(t.elapsed().as_secs() < 8, "{:?}", t.elapsed());
}

#[test]
fn a_table_keeps_the_alignment_of_every_cell() {
    let cell = |head: bool, align: &str, s: &str| Node::Cell { head, align: align.into(), c: vec![Node::str(s)] };
    let row = |head: bool, c: Vec<Node>| Node::Row { head, c };
    let table = |c: Vec<Node>| Node::Table { a: Attrs::from([("class".into(), "banded".into())]), c };
    // as the header says: a pipe table
    let plain = table(vec![row(true, vec![cell(true, "right", "Qty")]), row(false, vec![cell(false, "right", "1")])]);
    assert!(keeps(plain).contains("|----:|"));
    for t in [
        table(vec![row(true, vec![cell(true, "", "Qty")]), row(false, vec![cell(false, "right", "1")])]),
        table(vec![row(false, vec![cell(false, "", "a"), cell(false, "center", "b")]), Node::Caption { c: vec![Node::str("Cap")] }]),
    ] {
        let out = keeps(t.clone());
        assert!(out.starts_with("{.banded") && out.contains("::: table\n"), "{out}");
        let (as_is, again) = (file::render_body(&doc(vec![t]), &[]), body(&out));
        for want in ["text-align:", "class=\""] {
            assert_eq!(as_is.matches(want).count(), again.matches(want).count(), "{again}");
        }
    }
}

#[test]
fn markdown_export_says_the_same() {
    let word = doc(vec![Node::para(vec![Node::Strong { a: Attrs::new(), c: vec![Node::str("Bold ")] }, Node::str("next")])]);
    assert_eq!(md::export(&word), "**Bold** next\n");
    for s in ["type &copy; and &amp;", "costs $5 and $6 or $x$", "a ~b~ c~~d~~", "x^2^ y", "R&D; 5 & 6"] {
        let n = doc(vec![Node::para(vec![Node::str(s)])]);
        let m = md::export(&n);
        assert_eq!(md::import(&m).text(), s, "{m}");
    }
    assert_eq!(md::export(&doc(vec![Node::para(vec![Node::str("$5 & a ~ b")])])), "$5 & a ~ b\n");
    let t = "{head=1}\n::: table\n- - Item\n  - Price\n- - []{rowspan=2} a|b\n  - []{align=right} 1\\\n    2\n- - []{align=right} 3\n- - []{colspan=2} all\n\nCap\n:::\n";
    assert_eq!(md::export(&parse(t)), "| Item | Price |\n| --- | ---: |\n| a\\|b | 1<br>2 |\n|  | 3 |\n| all |  |\n\nCap\n");
}
