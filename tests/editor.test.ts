// Editor commands on a real EditorView (happy-dom): the regressions a pure-function test cannot see.
// deno-lint-ignore-file no-explicit-any
import { assert, assertEquals, assertStringIncludes } from "@std/assert";
import { Window } from "happy-dom";

const win: any = new Window({ url: "http://localhost/" });
const g: any = globalThis;
g.window = win;
for (
  const k of [
    "document",
    "Node",
    "Element",
    "HTMLElement",
    "HTMLTableRowElement",
    "HTMLMediaElement",
    "MutationObserver",
    "DOMParser",
    "XMLSerializer",
    "Event",
  ]
) g[k] = win[k];
for (const k of ["getSelection", "getComputedStyle", "requestAnimationFrame", "addEventListener", "removeEventListener"]) g[k] = win[k].bind(win);

const core = await import("../src/core/index.ts");
await core.ready();
const { state, tables, view } = await import("../src/vendor/pm.js");
const { schema } = await import("../src/editor/schema.ts");
const { fromPM, toPM } = await import("../src/editor/convert.ts");
const { plugins, toggleTask, togglePlain } = await import("../src/editor/setup.ts");
const C = await import("../src/editor/commands.ts");
const F = await import("../src/editor/find.ts");
const { setTracking, trackPlugin } = await import("../src/editor/track.ts");
const { nodeViews } = await import("../src/editor/views.ts");
const { recompute } = await import("../src/editor/store.ts");
const { activeSheet } = await import("../src/editor/sheetview.ts");

const parse = (s: string) => toPM(core.djotParse(s));
const src = (v: any): string => core.djotWrite(fromPM(v.state.doc)).trim();

function mk(doc: any): any {
  const el = win.document.createElement("div");
  win.document.body.append(el);
  const ps = plugins([trackPlugin, F.findPlugin]);
  // like the app: the view exists before the document is loaded
  const v: any = new view.EditorView(el, { state: state.EditorState.create({ doc: parse(""), plugins: ps }), nodeViews });
  v.updateState(state.EditorState.create({ doc: typeof doc === "string" ? parse(doc) : doc, plugins: ps }));
  recompute(v.state.doc);
  return v;
}
/** `f` with a fresh view on `doc`; `track` = the tracking author. */
const on = (name: string, doc: any, f: (v: any) => void, track = "") =>
  Deno.test({
    name: `editor: ${name}`,
    sanitizeOps: false,
    sanitizeResources: false,
    fn() {
      const v = mk(doc);
      setTracking(!!track, track);
      try {
        f(v);
      } finally {
        setTracking(false, "");
        v.destroy();
      }
    },
  });

const select = (v: any, a: number, b = a) => v.dispatch(v.state.tr.setSelection(state.TextSelection.create(v.state.doc, a, b)));
const end = (v: any) => select(v, v.state.doc.content.size - 1);
const type = (v: any, text: string) => {
  for (const ch of text.match(/./gsu) ?? []) {
    const { from, to } = v.state.selection;
    if (!v.someProp("handleTextInput", (f: any) => f(v, from, to, ch))) v.dispatch(v.state.tr.insertText(ch));
  }
};
const key = (v: any, k: string, o = {}) => v.someProp("handleKeyDown", (f: any) => f(v, new win.KeyboardEvent("keydown", { key: k, ...o })));
const cells = (v: any) => {
  const out: number[] = [];
  v.state.doc.descendants((n: any, p: number) => void (/^table_(cell|header)$/.test(n.type.name) && out.push(p)));
  return out;
};
const cellSel = (v: any, a: number, b: number) =>
  v.dispatch(v.state.tr.setSelection(tables.CellSelection.create(v.state.doc, cells(v)[a], cells(v)[b]) as any));
const para = (...c: any[]) => schema.node("doc", null, [schema.node("paragraph", null, c)]);
const img = () => schema.nodes.image.create({ src: "x.png" });

// ── autoformat ──
on(
  "autoformat keeps the character before *italic*",
  "",
  (v) => (select(v, 1), type(v, "hello *world* x **b** `c`"), assertEquals(src(v), "hello _world_ x *b* `c`")),
);
on(
  "autoformat keeps pictures and marks between the delimiters",
  para(schema.text("**see "), img(), schema.text(" it", [schema.marks.em.create()]), schema.text("*")),
  (v) => {
    end(v);
    type(v, "*");
    const kids = v.state.doc.firstChild.content.content;
    assertEquals(kids.map((n: any) => [n.text ?? n.type.name, n.marks.map((m: any) => m.type.name).join()]), [["see ", "strong"], ["image", "strong"], [
      " it",
      "em,strong",
    ]]);
  },
);
on("autoformat leaves inline code alone", "`a**b*`", (v) => (end(v), type(v, "*"), assertEquals(src(v), "`a**b**`")));
on("[x] makes a ticked item that can be unticked", "", (v) => {
  select(v, 1);
  type(v, "[x] done");
  assertEquals(src(v), "- [x] done");
  assert(toggleTask(v.state, v.dispatch));
  assertEquals(src(v), "- [ ] done");
});
on("Ctrl+Shift+E never centres (also with Caps Lock)", "abc", (v) => {
  for (const k of ["E", "e"]) assert(key(v, k, { keyCode: 69, ctrlKey: true, shiftKey: true }), "handled");
  for (const [k, keyCode] of [["S", 83], ["s", 83], ["V", 86], ["v", 86], ["H", 72], ["h", 72]]) {
    key(v, k as string, { keyCode, ctrlKey: true, shiftKey: true });
  }
  assertEquals(src(v), "abc");
});

// ── cell selections ──
on("colour, align and underline reach every selected cell", "| a | b |\n|---|---|\n| c | d |", (v) => {
  cellSel(v, 0, 3);
  C.spanAttr(v, "color", "red");
  C.blockAttr(v, "align", "center");
  togglePlain(schema.marks.ins)(v.state, v.dispatch);
  assertEquals(src(v).match(/align=center/g)?.length, 4);
  for (const c of "abcd") assertStringIncludes(src(v), `{+[${c}]{color=red}+}`);
  C.clearFormat(v);
  assertEquals(src(v), "| a   | b   |\n|-----|-----|\n| c   | d   |");
});

// ── tables ──
on("merging whole rows survives save and load", "| a | b |\n|---|---|\n| c | d |\n| e | f |", (v) => {
  cellSel(v, 2, 5);
  tables.mergeCells(v.state, v.dispatch);
  const once = src(v);
  assertEquals(once, "{head=1}\n::: table\n- - a\n  - b\n- - []{colspan=2} c\n\n    d\n\n    e\n\n    f\n:::");
  assertEquals(core.djotWrite(fromPM(parse(once))).trim(), once);
});
on("a captioned table: the colgroup stays first (column resizing)", "| a |\n|---|\n| c |\n\n^ Cap", (v) => {
  const t = v.dom.querySelector("table");
  assertEquals([t.firstChild.nodeName, t.children[1].textContent], ["COLGROUP", "Cap"]);
  tables.updateColumnsOnResize(v.state.doc.firstChild, t.firstChild, t, 0, 0, 100);
  assertEquals(t.querySelector("caption").textContent, "Cap");
});

// ── track changes ──
on("tracked Backspace takes the whole emoji", "hi 😀", (v) => (end(v), key(v, "Backspace"), assertStringIncludes(src(v), "hi {-😀-}")), "A");
on("tracked: a typed emoji is removed whole", "x", (v) => (end(v), type(v, "😀"), key(v, "Backspace"), assertEquals(src(v), "x")), "A");
on("tracked: inline code and pictures get the del mark", "a `code` ![](y.png)", (v) => {
  end(v);
  key(v, "Backspace");
  select(v, 3, 7);
  key(v, "Delete");
  assert(/a \{-`code`-\}\{[^}]*by=A\} \{-!\[\]\(y\.png\)-\}\{/.test(src(v)), src(v));
  C.settleChanges(v, false);
  assertEquals(src(v), "a `code` ![](y.png)");
}, "A");
on("tracked: code blocks cannot carry marks, so edits there are plain", "```\nabc\n```", (v) => {
  select(v, 2, 3);
  type(v, "X");
  key(v, "Backspace");
  assertEquals(src(v), "```\nac\n```");
}, "A");
on("tracked: another author's insertion is marked, not removed", 'a {+xyz+}{at="2026-01-01" by=A} b', (v) => {
  select(v, 3, 6);
  key(v, "Delete");
  assertStringIncludes(src(v), "xyz");
  C.settleChanges(v, true);
  assertEquals(src(v), "a  b");
}, "B");
on("tracked: typing in another's insertion does not nest; accept all leaves nothing", 'a {+xyz+}{at="2026-01-01" by=A} b', (v) => {
  select(v, 5);
  type(v, "Q");
  v.state.doc.descendants((n: any) => void (n.isText && assert(n.marks.length < 2)));
  C.settleChanges(v, true);
  assertEquals(src(v), "a xyQz b");
}, "B");
on("accept all settles marks of two authors on the same text", "a {+{+x+}{by=A}+}{by=B}", (v) => (C.settleChanges(v, true), assertEquals(src(v), "a x")));
on("tracked: a selected sheet is deleted plainly", "a\n\n``` =sheet\n| a |\n|---|\n| b |\n```\n\nb", (v) => {
  v.dispatch(v.state.tr.setSelection(state.NodeSelection.create(v.state.doc, 3)));
  key(v, "Delete");
  assertEquals(src(v), "a\n\nb");
}, "A");
on("tracked: Delete on a cell selection marks every cell", "| a | b |\n|---|---|\n| c | d |", (v) => {
  cellSel(v, 0, 3);
  key(v, "Delete");
  assertEquals(src(v).match(/\{-[abcd]-\}/g)?.length, 4);
}, "A");
on("Resolve with everything selected", '[a]{comment="c"}', (v) => {
  v.dispatch(v.state.tr.setSelection(new state.AllSelection(v.state.doc)));
  C.resolveComment(v);
  assertEquals(src(v), "a");
});

// ── footnotes ──
on("a new footnote never shares the number of a note whose reference is gone", "a[^1] b\n\n[^1]: old", (v) => {
  select(v, 2, 3);
  v.dispatch(v.state.tr.deleteSelection());
  select(v, 3);
  C.footnote(v, "NEW");
  assertEquals(src(v), "a [^1]b\n\n[^1]: NEW\n\n[^2]: old");
});
on(
  "references inside notes are numbered too",
  "a[^1]\n\n[^1]: N",
  (v) => (select(v, v.state.doc.content.size - 2), C.footnote(v, "M"), assertEquals(src(v), "a[^1]\n\n[^1]: N[^2]\n\n[^2]: M")),
);

// ── find & replace ──
const all = (v: any, text: string, rep: string, regex = true) => (F.setQuery(v, { text, regex, caseSensitive: false, word: false }), F.replaceAll(v, rep));
on("replace: look-ahead", "foobar foo", (v) => (assertEquals(all(v, "foo(?=bar)", "X"), 1), assertEquals(src(v), "Xbar foo")));
on("replace: .* once", "foobar", (v) => (all(v, ".*", "X"), assertEquals(src(v), "X")));
on("replace: groups", "ab cd", (v) => (all(v, "(\\w)(\\w)", "$2$1"), assertEquals(src(v), "ba dc")));
on("replace: a picture inside the match stays", "a![](y.png)b c", (v) => (all(v, "a.b", "X"), assertEquals(src(v), "X![](y.png) c")));
on("replace: $& keeps it in place", "a![](y.png)b c", (v) => (all(v, "a.b", "<$&>"), assertEquals(v.state.doc.textBetween(0, 6, "", "@"), "<a@b>")));
on(
  "replace: cells, with look-ahead",
  "``` =sheet\n| ab ac |\n|---|\n| ab |\n```",
  (v) => (all(v, "a(?=b)", "X"), assertStringIncludes(src(v), "| Xb ac |"), assertStringIncludes(src(v), "| Xb    |")),
);
on("replace one moves past the replacement", "cat cat", (v) => {
  F.setQuery(v, { text: "cat", regex: false, caseSensitive: false, word: false });
  F.replaceOne(v, "cats");
  F.replaceOne(v, "cats");
  assertEquals(src(v), "cats cats");
});
on("replace one in a cell moves past the replacement", "``` =sheet\n| cat cat |\n|---|\n| cat |\n```", (v) => {
  F.setQuery(v, { text: "cat", regex: false, caseSensitive: false, word: false });
  for (let i = 0; i < 3; i++) F.replaceOne(v, "cats");
  assertStringIncludes(src(v), "| cats cats |");
  assertStringIncludes(src(v), "| cats      |");
});

// ── pictures ──
on("a click on the picture grip changes nothing", "![](y.png)", (v) => {
  v.dom.querySelector(".jw-grip").onmousedown(new win.MouseEvent("mousedown"));
  win.dispatchEvent(new win.MouseEvent("mouseup"));
  assertEquals(src(v), "![](y.png)");
});

// ── sheets ──
const SHEET = "{#S}\n``` =sheet\n| a | b     |\n|---|-------|\n| 3 | =A2*2 |\n| 1 |       |\n| 2 |       |\n```";
const rows = (v: any) => v.state.doc.firstChild.attrs.rows;
const grid = (v: any) => {
  const t = v.dom.querySelector(".jw-sheet-grid");
  const td = (r: number, c: number) => t.querySelector(`td[data-r="${r}"][data-c="${c}"]`);
  const fire = (ty: string, el: any) => el.dispatchEvent(new win.MouseEvent(ty, { bubbles: true, cancelable: true, button: 0 }));
  const click = (r: number, c: number) => (fire("mousedown", td(r, c)), fire("mouseup", td(r, c)));
  const press = (k: string) => (t.querySelector("textarea") ?? t).onkeydown(new win.KeyboardEvent("keydown", { key: k }));
  const clip: Record<string, string> = {};
  const clipboard = (ty: string) =>
    t["on" + ty](
      Object.assign(new win.Event(ty), { clipboardData: { setData: (k: string, x: string) => (clip[k] = x), getData: (k: string) => clip[k] ?? "" } }),
    );
  return { t, td, fire, click, press, clipboard };
};
/** The ribbon's tools for the sheet of `v` (what is being typed is saved first). */
const tools = (v: any): any => {
  v.dom.querySelector(".jw-sheet-grid").dispatchEvent(new win.FocusEvent("focusin", { bubbles: true }));
  const { sheet } = activeSheet.peek()!;
  sheet.act(() => {});
  return sheet;
};
on("sheet: a click on another cell saves the edit", SHEET, (v) => {
  const s = grid(v);
  s.click(1, 0);
  s.press("9");
  s.click(2, 1);
  assertEquals([rows(v)[1][0], s.t.querySelectorAll("textarea").length], ["9", 0]);
  s.press("5");
  s.press("Enter");
  assertEquals(rows(v)[2][1], "5", "the clicked cell has the cursor");
});
on("sheet: a double click in the editor keeps the edit", SHEET, (v) => {
  const s = grid(v);
  s.click(1, 0);
  s.press("9");
  const inp = s.t.querySelector("textarea");
  inp.value = "hello world";
  s.fire("dblclick", inp);
  assert(s.t.querySelector("textarea") === inp);
  s.press("Enter");
  assertEquals(rows(v)[1][0], "hello world");
});
on("sheet: Escape puts the cell back", SHEET, (v) => {
  const s = grid(v);
  s.click(1, 0);
  s.press("9");
  s.press("Escape");
  assertEquals([s.td(1, 0).textContent, s.t.querySelectorAll("textarea").length], ["3", 0]);
});
on("sheet: sorting while typing saves first", SHEET, (v) => {
  const s = grid(v);
  s.click(1, 0);
  s.press("9");
  tools(v).sort(1);
  assertEquals(rows(v).map((r: string[]) => r[0]), ["a", "1", "2", "9"]);
  assertEquals(s.t.querySelectorAll("textarea").length, 0);
});
on("sheet: clicking a cell while typing a formula still types its reference", SHEET, (v) => {
  const s = grid(v);
  s.click(2, 1);
  s.press("=");
  s.click(1, 0);
  assertEquals(s.t.querySelector("textarea").value, "=A2");
});
on("sheet: a formula pasted into a range moves per cell", SHEET, (v) => {
  const s = grid(v);
  s.click(1, 1);
  s.clipboard("copy");
  s.fire("mousedown", s.td(2, 1));
  s.fire("mouseover", s.td(3, 1));
  s.fire("mouseup", s.td(3, 1));
  s.clipboard("paste");
  assertEquals(rows(v).map((r: string[]) => r[1]), ["b", "=A2*2", "=A3*2", "=A4*2"]);
});
on("sheet: formatted numbers sort as numbers", '{#S fmt="A:#,##0.00 \\"€\\""}\n``` =sheet\n| a    |\n|------|\n| 1500 |\n| 900  |\n| -5   |\n```', (v) => {
  tools(v).sort(1);
  assertEquals(rows(v).flat(), ["a", "-5", "900", "1500"]);
});

const bar = (v: any) => v.dom.querySelector(".jw-sheet-bar");
const typeBar = (v: any, text: string) => {
  bar(v).focus();
  bar(v).value = text;
  bar(v).dispatchEvent(new win.Event("input"));
};
const barKey = (v: any, k: string) => bar(v).onkeydown(new win.KeyboardEvent("keydown", { key: k }));
on("sheet: a click saves what was typed in the formula bar, in its own cell", SHEET, (v) => {
  const s = grid(v);
  s.click(1, 0);
  typeBar(v, "9");
  s.click(2, 1);
  assertEquals([rows(v)[1][0], bar(v).value], ["9", ""], "saved; the bar shows the clicked cell");
  bar(v).focus();
  barKey(v, "Enter");
  assertEquals(rows(v)[2][1], "", "nothing typed, nothing written");
});
on("sheet: Enter in the formula bar moves on and shows the next cell; leaving the bar saves", SHEET, (v) => {
  const s = grid(v);
  s.click(1, 0);
  typeBar(v, "9");
  barKey(v, "Enter");
  assertEquals([rows(v)[1][0], bar(v).value], ["9", "1"]);
  bar(v).focus();
  barKey(v, "Enter");
  assertEquals(rows(v).map((r: string[]) => r[0]), ["a", "9", "1", "2"]);
  typeBar(v, "7");
  bar(v).blur();
  assertEquals(rows(v)[3][0], "7");
});
on("sheet: Escape in the formula bar brings the old value back", SHEET, (v) => {
  grid(v).click(1, 0);
  typeBar(v, "9");
  barKey(v, "Escape");
  assertEquals([rows(v)[1][0], bar(v).value], ["3", "3"]);
});
on("sheet: a cell with a line break keeps it, and Alt+Enter adds one", "{#S}\n``` =sheet\n| a b | y |\n```", (v) => {
  const s = grid(v);
  s.click(0, 0);
  assert(bar(v).readOnly, "the one-line bar cannot edit it");
  s.press("F2");
  const box = () => s.t.querySelector("textarea");
  box().onkeydown(new win.KeyboardEvent("keydown", { key: "Enter" }));
  assertEquals(rows(v)[0][0], "a\nb");
  s.click(0, 0);
  s.press("F2");
  box().onkeydown(new win.KeyboardEvent("keydown", { key: "Enter", altKey: true }));
  box().setRangeText("c", 4, 4, "end");
  box().onkeydown(new win.KeyboardEvent("keydown", { key: "Enter" }));
  assertEquals(rows(v)[0][0], "a\nb\nc");
  s.click(0, 1);
  assert(!bar(v).readOnly);
});
const stats = (v: any) => {
  const s = grid(v);
  s.t.onkeydown(new win.KeyboardEvent("keydown", { key: "a", ctrlKey: true }));
  return v.dom.querySelector(".jw-sheet-stats").textContent;
};
const sheetOf = (attrs: string, ...cells: string[]) => `{#S ${attrs}}\n\`\`\` =sheet\n${cells.map((c) => `| ${c} |\n`).join("")}\`\`\``;
for (const fmt of ['A:#,##0.00 \\"€\\"', "A:0%", 'A2:#,##0.00 \\"€\\"', "A:0"]) {
  on(
    `sheet: totals add up the values, not their look (${fmt})`,
    sheetOf(`fmt="${fmt}"`, "1.4", "1.4", "1.4"),
    (v) => assertStringIncludes(stats(v), `Sum ${(4.2).toLocaleString()} · Average ${(1.4).toLocaleString()} · Count 3`),
  );
}
on(
  "sheet: totals include typed percents and the header row",
  sheetOf("", "1", "12%", "x"),
  (v) => assertStringIncludes(stats(v), `Sum ${(1.12).toLocaleString()}`),
);
on(
  "sheet: one cell can leave its column's format, fill and wrap",
  '{#S fmt="A:0.00" cells="A:bg=#fff3a3 wr"}\n``` =sheet\n| P  |\n|----|\n| 80 |\n| 15 |\n```',
  (v) => {
    const s = grid(v);
    s.click(1, 0);
    tools(v).setFormat("");
    tools(v).restyle({ bg: null });
    assertEquals([activeSheet.peek()?.format, activeSheet.peek()?.style.bg], ["", undefined], "the Sheet tab shows it");
    tools(v).toggle("wr");
    const { fmt, a } = v.state.doc.firstChild.attrs;
    assertEquals([fmt, a.cells], ["A:0.00;A2:General", "A:bg=#fff3a3 wr;A2:bg=none wr=0"]);
    recompute(v.state.doc);
    assertEquals([s.td(1, 0).textContent, s.td(1, 0).style.background, s.td(2, 0).textContent], ["80", "", "15.00"]);
    assertEquals(src(v).includes("A2:General"), true, "saved");
    tools(v).setFormat("");
    assertEquals(v.state.doc.firstChild.attrs.fmt, "A:0.00;A2:General");
  },
);
on("sheet: a copied range that ends in an empty row pastes its formulas", "{#S}\n``` =sheet\n| 2 | =A1*2 | |\n| 3 |       | |\n```", (v) => {
  const s = grid(v);
  s.fire("mousedown", s.td(0, 1));
  s.fire("mouseover", s.td(1, 1));
  s.fire("mouseup", s.td(1, 1));
  s.clipboard("copy");
  s.click(0, 2);
  s.clipboard("paste");
  assertEquals(rows(v)[0][2], "=B1*2");
});
on("sheet: pasted text with commas stays one cell", SHEET, (v) => {
  const s = grid(v);
  s.click(1, 0);
  s.t.onpaste(Object.assign(new win.Event("paste"), { clipboardData: { getData: () => "Dear Sir, hello" } }));
  assertEquals(rows(v)[1], ["Dear Sir, hello", "=A2*2"]);
});
