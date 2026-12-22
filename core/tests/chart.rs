//! Charts: numbers as the sheet shows them, axis precision, legends that stay inside the picture. Cells that switch off their column's style.
use xcore::{
    file,
    parse::parse,
    sheet::{self, CellStyles, Sheet},
};

fn chart(kind: &str, rows: &[(&str, &str)]) -> String {
    let grid: String = rows.iter().map(|(a, b)| format!("| {a} | {b} |\n")).collect();
    let src = format!("{{#S}}\n``` =sheet\n| L | V |\n|---|---|\n{grid}```\n\n{{type={kind} data=\"S!A1:B{}\"}}\n::: chart\n:::\n", rows.len() + 1);
    svg(&src)
}
fn svg(src: &str) -> String {
    let html = file::render_body(&parse(src), &[]);
    html[html.find("<svg").unwrap()..html.find("</svg>").unwrap()].to_string()
}
fn has(svg: &str, texts: &[&str]) {
    texts.iter().for_each(|t| assert!(svg.contains(&format!(">{t}<")), "{t}: {svg}"));
}
/// The values of attribute `name` on every `<tag`.
fn attr(svg: &str, tag: &str, name: &str) -> Vec<f64> {
    svg.split(&format!("<{tag} ")).skip(1).filter_map(|t| t.split(&format!("{name}=\"")).nth(1)?.split('"').next()?.parse().ok()).collect()
}

#[test]
fn axis_precision_follows_the_step() {
    for kind in ["bar", "hbar", "line"] {
        has(&chart(kind, &[("a", "5%"), ("b", "10%")]), &["0", "0.025", "0.05", "0.075", "0.1"]);
        has(&chart(kind, &[("a", "0.004"), ("b", "0.002")]), &["0.001", "0.004"]);
        has(&chart(kind, &[("a", "100"), ("b", "40")]), &["0", "25", "50", "100"]);
        has(&chart(kind, &[("a", "10000"), ("b", "40")]), &["2500", "7500", "10k"]);
        has(&chart(kind, &[("a", "3000000"), ("b", "40")]), &["1M", "3M"]);
    }
    has(&chart("bar", &[("a", "12.5%"), ("b", "0.0000001")]), &["a: 0.125", "b: 0.0000001"]);
}

#[test]
fn a_minus_is_a_sign_only_in_front() {
    has(&chart("bar", &[("a", "2026-10-20"), ("b", "5")]), &["a: 0", "b: 5"]);
    has(&chart("bar", &[("a", "-5"), ("b", "(1,234)")]), &["a: -5", "b: -1234"]);
    has(&chart("bar", &[("a", "-5 €"), ("b", "€ -7")]), &["a: -5", "b: -7"]);
    has(&chart("bar", &[("a", "1E-07"), ("b", "5")]), &["a: 0.0000001"]);
}

#[test]
fn legends_stay_inside() {
    let rows: Vec<(String, String)> = (1..=40).map(|i| (format!("item{i}"), i.to_string())).collect();
    for n in [3, 13, 20, 40] {
        let s = chart("pie", &rows[..n].iter().map(|(a, b)| (a.as_str(), b.as_str())).collect::<Vec<_>>());
        assert!(attr(&s, "text", "y").iter().all(|y| *y <= 256.0), "{n}: {s}");
        assert_eq!(s.contains(">+"), n == 40, "{n}");
    }
    let many = |names: &[&str]| {
        let n = names.len();
        let last = (b'A' + n as u8) as char;
        let nums = (1..=n).map(|i| i.to_string()).collect::<Vec<_>>().join(" | ");
        svg(&format!("{{#S}}\n``` =sheet\n| L | {} |\n|---|\n| a | {nums} |\n```\n\n{{type=bar data=\"S!A1:{last}2\"}}\n::: chart\n:::\n", names.join(" | ")))
    };
    let s = many(&["Revenue 2023", "Revenue 2024", "Revenue 2025", "Revenue 2026", "Revenue 2027"]);
    assert!(s.contains("<title>Revenue 2027</title>Revenue…<"), "{s}");
    assert!(attr(&s, "text", "x").iter().all(|x| *x < 440.0), "{s}");
    has(&many(&["Plan", "Actual"]), &["Plan", "Actual"]);
}

#[test]
fn a_cell_switches_off_its_column() {
    let spec = "B:al=c bg=#fff3a3 fg=#c0392b wr bd b;B2:al=none bg=none fg=none wr=0 bd=0 b=0";
    let look = CellStyles::new(spec);
    assert_eq!(look.css(1, 1, 1), "font-weight:400");
    assert!(look.css(2, 1, 1).contains("background:#fff3a3"));
    assert_eq!(CellStyles::new("A1:bg=none wr=0").css(0, 0, 0), "");
}

#[test]
fn a_cell_without_its_columns_number_format() {
    let src = "{#S fmt=\"A:0.00;A2:General\"}\n``` =sheet\n| P |\n|---|\n| 80 |\n| 15 |\n```\n";
    let html = file::render_body(&parse(src), &[]);
    assert!(html.contains(">80<") && html.contains(">15.00<"), "{html}");
}

#[test]
fn chart_of_a_quoted_sheet_and_of_too_many_rows() {
    let html = |data: &str| {
        file::render_body(
            &parse(&format!("{{#2026}}\n``` =sheet\n| L | V |\n|---|---|\n| a | 3 |\n```\n\n{{type=bar data=\"{data}\"}}\n::: chart\n:::\n")),
            &[],
        )
    };
    assert!(html("'2026'!A1:B2").contains("a: 3"));
    assert!(html("2026!A1:B1048576").len() < 10_000, "no further than the sheet goes");
    assert!(html("#REF!").contains("its cells were deleted"));
}

#[test]
fn formats_with_two_parts_and_sheet_names_in_any_case() {
    let s = Sheet { id: "Sales".into(), rows: vec![vec!["-5".into(), "0.5".into()]], head: 0, fmt: "A:0.00;(0.00);B1:0%".into() };
    let r = sheet::evaluate(std::slice::from_ref(&s));
    assert_eq!(r.values["Sales"][0], ["(5.00)", "50%"]);
    assert_eq!(sheet::lookup(&r, &[s], "sales!B1").as_deref(), Some("50%"));
}
