// Writing text: each step is something that went wrong once (IMPROVEMENTS.md, 7c).
import { assert, assertEquals, assertStringIncludes } from "@std/assert";
import { launch, type Page } from "./cdp.ts";

const URL_ = Deno.env.get("JW_URL");
const CTRL = 2, SHIFT = 8;
const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));
const q = JSON.stringify;
const src = (p: Page) => p.eval<string>("jw.source()");
const load = async (p: Page, s: string) => (await p.eval(`(jw.load(${q(s)}), jw.view().focus(), 1)`), await wait(200));
const after = (p: Page, s: string) => p.eval(`jw.caretAfter(${q(s)})`);
const select = (p: Page, s: string) => p.eval(`(jw.select(${q(s)}), jw.view().focus(), 1)`);
const paste = (p: Page, html: string) => p.eval(`(jw.view().pasteHTML(${q(html)}), 1)`);
const track = (p: Page) => p.key("e", CTRL | SHIFT);
/** What a copy of the selection puts on the clipboard. */
const copy = (p: Page) =>
  p.eval<{ html: string; text: string }>(
    `(() => { const v = jw.view(), r = v.serializeForClipboard(v.state.selection.content()); return { html: r.dom.innerHTML, text: r.text }; })()`,
  );

Deno.test({ name: "writing text", ignore: !URL_, sanitizeResources: false, sanitizeOps: false }, async (t) => {
  const p = await launch(URL_!, { width: 1300, height: 900 });
  try {
    await t.step("typing goes on after a page break put at the end", async () => {
      await load(p, "One");
      await after(p, "One");
      await p.key("Enter", CTRL);
      await p.type("two");
      const s = await src(p);
      assertStringIncludes(s, "page-break");
      assert(s.trimEnd().endsWith("two"), s);
    });

    await t.step("Enter: same look in the next paragraph, normal text after a heading, an open box after a ticked one", async () => {
      await load(p, "{align=center spacing=2}\n*bold*\n\n# Head\n\n- [x] done\n");
      await after(p, "bold");
      await p.key("Enter");
      await p.type("next");
      assertStringIncludes(await src(p), "*next*");
      assertEquals((await src(p)).split("align=center").length, 3);
      await after(p, "Head");
      await p.key("Enter");
      await p.type("plain");
      assertEquals(await p.eval(`jw.view().state.selection.$from.parent.type.name`), "paragraph");
      await after(p, "done");
      await p.key("Enter");
      await p.type("todo");
      assertStringIncludes(await src(p), "[ ] todo");
    });

    await t.step("Escape leaves the caret; undo takes back autoformat before the typing; Backspace after a table keeps the table", async () => {
      await load(p, "Text\n\n| a | b |\n|---|---|\n| c | d |\n\nEnd\n");
      await after(p, "Text");
      await p.key("Escape");
      await p.type("s (c)");
      assertStringIncludes(await src(p), "Texts ©");
      await p.key("z", CTRL);
      assertStringIncludes(await src(p), "Texts (c)");
      await p.eval(`(() => { const v = jw.view(); let at = 0; v.state.doc.descendants((n, pos) => { if (n.isText && n.text === "End") at = pos; });
        v.dispatch(v.state.tr.setSelection(v.state.selection.constructor.near(v.state.doc.resolve(at)))); })()`);
      await p.key("Backspace");
      await p.key("Backspace");
      const s = await src(p);
      for (const x of ["| a", "| c", "End"]) assertStringIncludes(s, x);
      assertEquals(await p.eval(`jw.view().state.selection.$from.node(1).type.name`), "table");
    });

    await t.step("track changes: words, paste and replace are tracked; off means off; Clear formatting keeps them", async () => {
      await load(p, "one two three");
      await track(p);
      await after(p, "one two");
      await p.key("Backspace", CTRL);
      assertStringIncludes(await src(p), "{-two-}");
      await after(p, "three");
      await paste(p, "<p>pasted</p>");
      assertStringIncludes(await src(p), "{+pasted+}");
      await track(p);
      await after(p, "pasted");
      await p.type("free");
      const s = await src(p);
      assertStringIncludes(s, "{+pasted+}");
      assert(!s.includes("{+free") && !s.includes("pastedfree"), s);
      await p.key("a", CTRL);
      await p.key(" ", CTRL);
      assertStringIncludes(await src(p), "{+pasted+}");
    });

    await t.step("track changes: a word composed by an input method is one insertion", async () => {
      await load(p, "caf end");
      await track(p);
      await after(p, "caf");
      await p.cdp("Input.imeSetComposition", { text: "´", selectionStart: 1, selectionEnd: 1 });
      await wait(80);
      await p.cdp("Input.insertText", { text: "é" });
      await wait(250);
      assertEquals((await src(p)).trim().replace(/\{at=[^}]*\}/g, ""), "caf{+é+} end");
      await track(p);
    });

    await t.step("deleting from above into a table leaves a whole table", async () => {
      await load(p, "Above\n\n| a | b |\n|---|---|\n| c | d |\n\nEnd\n");
      await p.eval(`(() => { const v = jw.view(), at = {}; v.state.doc.descendants((n, pos) => { if (n.isText) at[n.text] = pos; });
        const T = v.state.selection.constructor; v.dispatch(v.state.tr.setSelection(T.create(v.state.doc, at.Above + 2, at.c + 1))); v.focus(); })()`);
      await p.key("Delete");
      const s = await src(p);
      assert(s.includes("Ab") && s.includes("| d") && s.includes("End") && !s.includes("Above"), s);
      assertEquals(await p.eval(`(() => { try { jw.view().state.doc.check(); return "ok"; } catch (e) { return e.message; } })()`), "ok");
      assertEquals(await p.eval(`[...document.querySelectorAll(".ProseMirror tr:not(.jw-pg)")].map((r) => r.cells.length).join()`), "2,2");
    });

    await t.step("footnotes: behind the selected word, gone with their number, counted again", async () => {
      await load(p, "First[^1] and second[^2].\n\n[^1]: Note A\n\n[^2]: Note B\n");
      await after(p, "First");
      await p.key("Delete");
      await wait(100);
      const s = await src(p);
      assert(!s.includes("Note A") && s.includes("second[^1]") && s.includes("[^1]: Note B"), s);
      await p.key("z", CTRL);
      assertStringIncludes(await src(p), "Note A");
    });

    await t.step("find: straight quotes find curly ones, a space finds a hard space", async () => {
      await load(p, "It’s “so” 10\\ km");
      await p.key("f", CTRL);
      const hits = async (s: string) => {
        await p.eval(`(() => { const i = document.querySelector(".jw-findbar input"); i.focus(); i.select(); })()`);
        await p.type(s);
        await wait(300);
        return p.eval<number>(`document.querySelectorAll(".ProseMirror .jw-find").length`);
      };
      for (const s of ["it's", '"so"', "10 km"]) assertEquals(await hits(s), 1, s);
      await p.key("Escape");
    });

    await t.step("paste from Word: lists, title, underline; from Google Docs: strike, raised text, links stay clean", async () => {
      await load(p, "");
      const li = (l: number, sign: string, s: string) =>
        `<p class=MsoListParagraph style='mso-list:l0 level${l} lfo1'><![if !supportLists]><span style='mso-list:Ignore'>${sign}<span>&nbsp;&nbsp;</span></span><![endif]>${s}</p>`;
      await paste(
        p,
        `<p class=MsoTitle>My title</p>${li(1, "·", "top")}${li(2, "o", "inner")}${li(1, "·", "last")}<p>x <u>under</u></p>${li(1, "3.", "third")}`,
      );
      const s = await src(p);
      assert(/\.title[\s\S]*My title/.test(s), s);
      assertEquals(
        await p.eval(`[...document.querySelectorAll(".ProseMirror li > p")].map((e) => e.textContent + e.closest("ul,ol").parentElement.tagName).join()`),
        "topDIV,innerLI,lastDIV,thirdDIV",
      );
      assertStringIncludes(s, "{+under+}");
      assertStringIncludes(s, "3. third");
      await load(p, "");
      await paste(
        p,
        `<b style="font-weight:normal"><p><span style="text-decoration:line-through">gone</span> m<span style="vertical-align:super">2</span> <a href="https://example.com" style="text-decoration:none"><span style="color:#1155cc;text-decoration:underline">link</span></a></p></b>`,
      );
      assertEquals((await src(p)).trim(), "{-gone-} m^2^ [link](https://example.com)");
    });

    await t.step("copy out: readable text; a comment stays here, and comes back when pasted here", async () => {
      await load(p, 'A [word]{comment="secret plan" by=Ann} here\n\n1. one\n2. two\n\n| a | b |\n|---|---|\n| c | d |\n');
      await p.key("a", CTRL);
      const c = await copy(p);
      assertEquals(c.text.trim(), "A word here\n1. one\n2. two\na\tb\nc\td");
      assert(!c.html.includes("secret") && !c.html.includes("Ann"), c.html);
      await load(p, "");
      await paste(p, c.html);
      assertStringIncludes(await src(p), "secret plan");
    });

    await t.step("paragraph settings, title styles, change case, date, symbol; a list numbered anew stays so in the file", async () => {
      const run = async (name: string) => {
        await p.key("q", 1);
        await wait(100);
        await p.type(name);
        await wait(100);
        await p.key("Enter");
        await wait(200);
      };
      const fill = (label: string, v: string) =>
        p.eval(
          `(() => { const i = [...document.querySelectorAll(".jw-modal [aria-label]")].find((e) => e.getAttribute("aria-label").startsWith(${
            q(label)
          })); i.value = ${q(v)}; i.dispatchEvent(new Event("input", { bubbles: true })); })()`,
        );
      const ok = () => p.eval(`document.querySelector(".jw-modal .primary").click()`);
      await load(p, "Name\n\nhello *big* world\n\n1. one\n2. two\n3. three\n");
      await after(p, "Name");
      await p.click('[aria-label="Style Title"]');
      assertStringIncludes(await src(p), "{.title}");
      assert((await p.eval<string>("jw.html()")).includes("<title>Name</title>"), "the title names the document");
      await select(p, "hello");
      await run("paragraph");
      await fill("Space above", "12");
      await fill("First line", "1,5cm");
      await fill("Left indent", "wide");
      await ok();
      await wait(100);
      assert(/before=12pt/.test(await src(p)) && /first="1\.5cm"/.test(await src(p)) && !(await src(p)).includes("wide"), await src(p));
      await p.eval(
        `(() => { const v = jw.view(), T = v.state.selection.constructor; let a = 0; v.state.doc.descendants((n, pos) => { if (n.isText && n.text.startsWith("hello")) a = pos; });
        v.dispatch(v.state.tr.setSelection(T.create(v.state.doc, a, a + 15))); v.focus(); })()`,
      );
      for (const want of ["HELLO *BIG* WORLD", "Hello *Big* World", "hello *big* world"]) {
        await p.key("F3", SHIFT);
        assertStringIncludes(await src(p), want);
      }
      await after(p, "two");
      await run("paragraph");
      await fill("Numbers", "a)");
      await fill("This item", "5");
      await ok();
      await wait(100);
      const kept = await src(p);
      await load(p, kept);
      assertEquals(await p.eval(`[...document.querySelectorAll(".ProseMirror ol")].map((l) => l.start + l.type + l.children.length).join()`), "111,5a2", kept);
      await after(p, "three");
      await run("symbol");
      await p.eval(`[...document.querySelectorAll(".jw-pick button")].find((b) => b.textContent === "Ω").click()`);
      await run("date");
      await p.eval(`[...document.querySelectorAll(".jw-pick button")].at(-1).click()`);
      assert(/threeΩ\d{4}-\d\d-\d\d/.test(await src(p)), await src(p));
    });

    await t.step("slides: layouts, and numbers in the editor, the file and the show", async () => {
      await load(p, "::: slide\n## One\n:::\n");
      await after(p, "One");
      await p.click('[aria-label="Insert tab"]');
      await p.click('[aria-label="Slide with a layout"]');
      await p.eval(`[...document.querySelectorAll(".jw-pick button")].find((b) => b.textContent === "Two columns").click()`);
      await wait(200);
      assertEquals(await p.eval(`getComputedStyle(document.querySelectorAll(".ProseMirror .jw-slide")[1].querySelector(".jw-div")).columnCount`), "2");
      await p.click('[aria-label="Document tab"]');
      await p.click('[aria-label="Slide numbers"]');
      await wait(300);
      assertStringIncludes(await src(p), "slide-numbers: on");
      assertStringIncludes(await p.eval<string>(`getComputedStyle(document.querySelector(".ProseMirror .jw-slide"), "::before").content`), "counter(slide)");
      assertStringIncludes(await p.eval<string>("jw.html()"), "content:counter(slide)");
      await p.click('[aria-label="Home tab"]');
    });

    await t.step("a long paragraph goes on on the next page; the saved file breaks it at the same line", async () => {
      const words = (n: number) => Array.from({ length: n }, (_, i) => `word${i}`).join(" ");
      await load(p, `${words(60)}\n\n${words(2600)}\n\nEnd.\n`);
      await wait(600);
      const at = `((root) => [...root.querySelectorAll(".jw-pg-l")].map((g) => {
        const r = document.createRange(); r.setStartAfter(g); r.setEndAfter(g.parentNode.lastChild); return r.toString().trim().split(" ")[0]; }))`;
      const here = await p.eval<string[]>(`${at}(document.querySelector(".ProseMirror"))`);
      assert(here.length >= 3, `breaks: ${here}`);
      // no line stands in a margin or between two sheets
      const bad = await p.eval<number>(`(() => {
        const s = [...document.querySelectorAll(".jw-sheet")].map((e) => e.getBoundingClientRect()), r = document.createRange();
        r.selectNodeContents(document.querySelector(".ProseMirror"));
        return [...r.getClientRects()].filter((b) => b.height > 5 && b.height < 40 && !s.some((x) => b.top > x.top + 60 && b.bottom < x.bottom - 60)).length; })()`);
      assertEquals(bad, 0);
      const file = await p.eval<string[]>(`new Promise((done) => {
        const f = document.createElement("iframe"); f.style.cssText = "width:1200px;height:900px;position:fixed;left:0;top:0";
        f.onload = () => setTimeout(() => { const o = ${at}(f.contentDocument); f.remove(); done(o); }, 500);
        f.srcdoc = jw.html(); document.body.append(f); })`);
      assertEquals(file, here);
      await after(p, "word1000");
      await p.eval(`(jw.view().focus(), 1)`);
      await p.type(" more");
      await wait(500);
      assertStringIncludes((await src(p)).replace(/\s+/g, " "), "word1000 more word1001");
    });
  } finally {
    await p.close();
  }
});
