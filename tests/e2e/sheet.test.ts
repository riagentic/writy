// Sheets as people use them: each step is a bug that was met (IMPROVEMENTS.md, 7b).
import { assert, assertEquals, assertStringIncludes } from "@std/assert";
import { launch, type Page } from "./cdp.ts";

const URL_ = Deno.env.get("JW_URL");
const CTRL = 2, SHIFT = 8, ALT = 1;
const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));
const q = JSON.stringify;
const src = (p: Page) => p.eval<string>("jw.source()");
const load = async (p: Page, s: string) => (await p.eval(`jw.load(${q(s)})`), await wait(250));
const sheet = (id: string, ...rows: string[]) => `{#${id}}\n\`\`\` =sheet\n${rows.join("\n")}\n\`\`\`\n`;
const td = (r: number, c: number, n = 0) => `document.querySelectorAll(".jw-sheet-grid")[${n}].querySelector('td[data-r="${r}"][data-c="${c}"]')`;
const text = (p: Page, r: number, c: number, n = 0) => p.eval<string>(`${td(r, c, n)}.textContent`);
const sel = (r: number, c: number) => `.jw-sheet-grid td[data-r="${r}"][data-c="${c}"]`;
const btn = (label: string) => `.jw-ribbon [aria-label^=${q(label)}]`;
const ref = (p: Page) => p.eval<string>(`document.querySelector(".jw-sheet-ref").textContent`);
const clip = (p: Page, kind: "copy" | "cut" | "paste", data = "") =>
  p.eval(`(() => { const dt = new DataTransfer(); if (${q(kind)} === "paste") dt.setData("text/plain", ${data ? q(data) : "window.__clip"});
    document.querySelector(".jw-sheet-grid").dispatchEvent(new ClipboardEvent(${q(kind)}, { clipboardData: dt, bubbles: true }));
    if (${q(kind)} !== "paste") window.__clip = dt.getData("text/plain"); })()`);

Deno.test({ name: "sheets in daily use", ignore: !URL_, sanitizeResources: false, sanitizeOps: false }, async (t) => {
  const p = await launch(URL_!, { width: 1400, height: 900 });
  try {
    await t.step("one Ctrl+Z takes back one cell", async () => {
      await load(p, sheet("U", "| a |", "|---|", "| 1 |", "| 2 |", "| 3 |"));
      await p.click(sel(1, 0));
      for (const d of "789") (await p.press(d), await p.key("Enter"));
      await p.key("z", CTRL);
      await wait(250);
      assertEquals([await text(p, 1, 0), await text(p, 2, 0), await text(p, 3, 0)], ["7", "8", "3"]);
    });

    await t.step("arrow onto a sheet, then type: it goes into a cell", async () => {
      await load(p, "Above\n\n" + sheet("T", "| a | b |", "|---|---|", "| 1 | 2 |"));
      await p.eval(`jw.caretAfter("Above")`);
      await p.key("ArrowDown");
      await p.press("5");
      await p.key("Enter");
      await wait(250);
      assertEquals(await text(p, 0, 0), "5");
      assertEquals(await text(p, 1, 1), "2", "the sheet is still there");
    });

    await t.step("the Sheet tab comes with the cell cursor and goes with it", async () => {
      await load(p, "Text\n\n" + sheet("T", "| a |", "|---|", "| 1 |"));
      await p.click('[aria-label="Insert tab"]');
      await p.click(sel(1, 0));
      await wait(120);
      const on = () => p.eval<string>(`document.querySelector(".jw-tab.on").textContent`);
      assertEquals(await on(), "Sheet");
      await p.click(".ProseMirror > p");
      await wait(120);
      assertEquals(await on(), "Insert");
      assert(!(await p.eval<boolean>(`!!document.querySelector('[aria-label="Sheet tab"]')`)));
    });

    await t.step("Ctrl+S while a cell is typed: saved with that cell", async () => {
      const dir = await Deno.makeTempDir({ prefix: "jw-sheet-" });
      try {
        await load(p, sheet("K", "| a |", "|---|", "| 1 |"));
        await p.eval(`jw.saveTo(${q(`${dir}/k.html`)})`);
        await p.click(sel(1, 0));
        await p.press("77");
        await p.key("s", CTRL);
        await wait(600);
        assertStringIncludes(await Deno.readTextFile(`${dir}/k.html`), "| 77 ");
      } finally {
        await Deno.remove(dir, { recursive: true });
      }
    });

    await t.step("a pasted copy of a sheet has its own name and values", async () => {
      await load(p, sheet("S", "| 1 | =A1*2 |"));
      await p.eval(`(() => { const v = jw.view(), n = v.state.doc.firstChild; v.focus();
        const s = v.serializeForClipboard(v.state.doc.slice(0, n.nodeSize)); v.dispatch(v.state.tr.insertText("x", v.state.doc.content.size - 0)); v.pasteHTML(s.dom.innerHTML); })()`);
      await wait(300);
      assertStringIncludes(await src(p), "{#S_2");
    });

    await t.step("sort: rows with their own sums; a total stays last, also with $", async () => {
      await load(p, sheet("O", "| N | x | y | s |", "|---|---|---|---|", "| b | 1 | 2 | =SUM(B2:C2) |", "| a | 3 | 4 | =SUM(B3:C3) |"));
      await p.click(sel(1, 0));
      await p.click(btn("Sort rows by this column, smallest"));
      await wait(250);
      assertEquals([await text(p, 1, 0), await text(p, 1, 3), await text(p, 2, 3)], ["a", "7", "3"]);
      await load(p, sheet("O", "| N | x |", "|---|---|", "| a | 1 |", "| b | 2 |", "| z | =SUM(B$2:B$3) |"));
      await p.click(sel(1, 0));
      await p.click(btn("Sort rows by this column, largest"));
      await wait(250);
      assertEquals([await text(p, 1, 0), await text(p, 3, 1)], ["b", "3"]);
    });

    await t.step("AutoSum above an old total leaves that total alone, and is one undo step", async () => {
      await load(p, sheet("A", "| n |", "|---|", "| 1 |", "| 2 |", "| =SUM(A2:A3) |"));
      await p.click(sel(1, 0));
      await p.key("ArrowDown", SHIFT);
      await p.click(btn("AutoSum"));
      await wait(250);
      assertEquals([await text(p, 3, 0), await text(p, 4, 0)], ["3", "3"]);
      await p.key("z", CTRL);
      await wait(250);
      assertEquals(await p.eval<number>(`document.querySelectorAll('.jw-sheet-grid td[data-c="0"]').length`), 4);
    });

    await t.step("cut and paste keeps the formula; the cursor stays at the top left", async () => {
      await load(p, sheet("C", "| 2 | =A1*10 |  |", "|  |  |  |", "|  |  |  |"));
      await p.click(sel(0, 1));
      await clip(p, "cut");
      await p.click(sel(2, 2));
      await clip(p, "paste");
      await wait(250);
      assertEquals(await text(p, 2, 2), "20");
      await p.click(sel(1, 0));
      await clip(p, "paste", "1\t2\n3\t4");
      await wait(150);
      await p.press("9");
      await p.key("Enter");
      await wait(250);
      assertEquals([await text(p, 1, 0), await text(p, 2, 1)], ["9", "4"]);
    });

    await t.step("a click while a formula is typed in the bar adds that cell", async () => {
      await load(p, sheet("B", "| 2 | 3 |", "|  |  |"));
      await p.click(sel(1, 0));
      await p.click(".jw-sheet-bar");
      await p.press("=A1+");
      await p.click(sel(0, 1));
      await p.key("Enter");
      await wait(250);
      assertEquals(await text(p, 1, 0), "5");
    });

    await t.step("deleting the header row leaves no header; Alt+Enter breaks the line in a new cell", async () => {
      await load(p, sheet("H", "| a |", "|---|", "| 1 |", "| 2 |"));
      await p.click(sel(0, 0));
      await p.click(btn("Delete the selected rows"));
      await wait(200);
      assert(await p.eval<boolean>(`!document.querySelector(".jw-sheet-grid td.head")`));
      await p.press("one");
      await p.key("Enter", ALT);
      await p.press("two");
      await p.key("Enter");
      await wait(200);
      assertEquals(await text(p, 0, 0), "one\ntwo");
    });

    await t.step("Shift+click on headers selects several; a double-click on an edge fits the column", async () => {
      await load(p, sheet("W", "| a | b | c |", "|---|---|---|", "| a much longer text than the column | 2 | 3 |"));
      const at = (s: string) =>
        p.eval<{ x: number; y: number }>(
          `(() => { const r = document.querySelector(${q(s)}).getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2 }; })()`,
        );
      await p.click('.jw-sheet-grid th[data-c="0"]');
      const c = await at('.jw-sheet-grid th[data-c="2"]');
      for (const type of ["mousePressed", "mouseReleased"]) {
        await p.cdp("Input.dispatchMouseEvent", { type, ...c, button: "left", clickCount: 1, modifiers: SHIFT });
      }
      assertEquals(await ref(p), "W!A1:C2");
      const g = await at('.jw-col-grip[data-c="0"]');
      await p.mouse(g.x, g.y, 2);
      await wait(200);
      assert(await p.eval<boolean>(`(() => { const e = ${td(1, 0)}; return e.scrollWidth <= e.clientWidth; })()`), "the whole text shows");
    });

    await t.step("5,000 rows: bold a column, move and type without a freeze", async () => {
      await load(p, "Text\n\n" + sheet("L", "| n | m |", "|---|---|", ...Array.from({ length: 5000 }, (_, i) => `| ${i} | =A${i + 2}*2 |`)));
      await wait(1500);
      await p.click(sel(1, 0));
      await p.key("End", CTRL | SHIFT);
      const t0 = Date.now();
      await p.click(btn("Bold"));
      assertEquals(await p.eval<string>(`${td(4990, 1)}.style.fontWeight`), "700");
      assert(Date.now() - t0 < 3000, `bold took ${Date.now() - t0} ms`);
      assertStringIncludes((await src(p)).slice(0, 100), "cells=");
      await p.eval(
        `window.__lt = []; new PerformanceObserver((l) => l.getEntries().forEach((e) => __lt.push(Math.round(e.duration)))).observe({ type: "longtask" }); jw.caretAfter("Text")`,
      );
      await wait(800);
      await p.eval("__lt.length = 0");
      await p.type(" and more");
      await wait(500);
      const slow = await p.eval<number[]>("__lt");
      assert(Math.max(0, ...slow) < 200, `long tasks: ${slow}`);
    });

    await t.step("a sheet of 20,000 rows: only the rows in view are drawn; scrolling, jumping, editing and Find reach all", async () => {
      const N = 20000;
      const rows = Array.from({ length: N }, (_, i) => `| ${i + 1} | name${i + 1} |`).join("\n");
      await p.eval(`(jw.load(${JSON.stringify("{#Big}\n``` =sheet\n| n | name |\n|---|---|\n" + rows + "\n```\n")}), 1)`);
      await wait(800);
      const drawn = () =>
        p.eval<string>(
          `(() => { const r = [...document.querySelectorAll(".jw-sheet-grid th[data-r]")]; return r.length + ":" + r[0].textContent + "-" + r.at(-1).textContent; })()`,
        );
      const inView = (text: string) =>
        p.eval<boolean>(
          `(() => { const b = document.querySelector(".jw-sheet-scroll").getBoundingClientRect(), td = [...document.querySelectorAll(".jw-sheet-grid td[data-r]")].find((x) => x.textContent === ${
            JSON.stringify(text)
          });
          const r = td?.getBoundingClientRect(); return !!r && r.top >= b.top - 1 && r.bottom <= b.bottom + 1; })()`,
        );
      assertEquals(await drawn(), "160:1-160");
      await p.eval(`document.querySelector(".jw-sheet-scroll").scrollTop = 1e9`);
      await wait(200);
      assert(await inView(`name${N}`), "scrolled to the end: " + await drawn());
      await p.eval(`document.querySelector(".jw-sheet-scroll").scrollTop = 0`);
      await wait(200);
      await p.click('.jw-sheet-grid td[data-r="1"][data-c="0"]');
      await p.key("End", 2);
      await wait(200);
      assert(await inView(`name${N}`), "Ctrl+End");
      await p.press("last");
      const t0 = performance.now();
      await p.key("Enter", 8);
      await p.eval(`new Promise((r) => requestAnimationFrame(() => setTimeout(r)))`);
      const ms = performance.now() - t0;
      assert(ms < 1500, `one edit took ${ms} ms`);
      assertEquals(
        await p.eval<string>(
          `(() => { let x; jw.view().state.doc.descendants((n) => { if (n.type.name === "sheet") x = n.attrs.rows[${N}][1]; }); return x; })()`,
        ),
        "last",
      );
      await p.key("Home", 2);
      await wait(200);
      assert(await inView("name1"), "Ctrl+Home");
      await p.key("f", 2);
      await p.type("name12345");
      await wait(400);
      await p.key("Enter");
      await wait(400);
      assert(await inView("name12345"), "Find: " + await drawn());
      await p.key("Escape");
    });
  } finally {
    await p.close();
  }
});
