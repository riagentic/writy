// Regressions: one step per bug that once lost or mixed up somebody's work.
// Run: am start --client=server-only, then JW_URL=http://localhost:<port> deno test -A tests/e2e/regress.test.ts
import { assert, assertEquals, assertStringIncludes } from "@std/assert";
import { launch, type Page } from "./cdp.ts";

const URL_ = Deno.env.get("JW_URL");
const CTRL = 2;
const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));
const src = (p: Page) => p.eval<string>("jw.source()");
const q = (v: string) => JSON.stringify(v);
const answer = (p: Page, label: string) => p.eval(`[...document.querySelectorAll(".jw-modal button")].find((b) => b.textContent === ${q(label)}).click()`);
const modals = (p: Page) => p.eval<number>(`document.querySelectorAll(".jw-modal").length`);
/** Make every PUT to /io/file wait, so something else can happen while a save is running. */
const slowSave = (p: Page, ms: number) =>
  p.eval(`(() => { const f = window.__fetch ??= window.fetch; window.fetch = async (u, o) => {
    if (o?.method === "PUT" && String(u).startsWith("/io/file")) await new Promise((r) => setTimeout(r, ${ms}));
    return f(u, o); }; })()`);

const PIC = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

Deno.test({ name: "regressions: files", ignore: !URL_, sanitizeResources: false, sanitizeOps: false }, async (t) => {
  const p = await launch(URL_!, { width: 1300, height: 900 });
  const tmp = await Deno.makeTempDir({ prefix: "jw-reg-" });
  try {
    await t.step("an imported file with an uppercase extension is never overwritten", async () => {
      for (const [name, text] of [["A.MD", "# Head"], ["B.TXT", "plain"], ["C.DJ", "# Head"]]) {
        await Deno.writeTextFile(`${tmp}/${name}`, text);
        await p.eval(`jw.open(${q(`${tmp}/${name}`)})`);
        await wait(500);
        assertEquals(await p.eval<string>("jw.path()"), "", name); // no save target (never press Ctrl+S here: it opens a real dialog)
      }
    });

    await t.step("a failed open keeps the open document's pictures", async () => {
      await Deno.writeTextFile(`${tmp}/broken.docx`, "not a zip");
      await Deno.writeFile(`${tmp}/pic.png`, Uint8Array.from(atob(PIC), (c) => c.charCodeAt(0)));
      await p.eval(`jw.load("Text")`);
      await p.eval(`jw.insertFile(${q(`${tmp}/pic.png`)})`);
      await wait(300);
      assertStringIncludes(await p.eval<string>("jw.html()"), PIC.slice(0, 40));
      await p.eval(`jw.open(${q(`${tmp}/broken.docx`)})`);
      await wait(600);
      assertStringIncludes(await src(p), "#att:pic.png");
      assertStringIncludes(await p.eval<string>("jw.html()"), PIC.slice(0, 40));
    });

    await t.step("a picture deleted before a save comes back whole with undo", async () => {
      await p.eval(`jw.load("Text")`);
      await p.eval(`jw.insertFile(${q(`${tmp}/pic.png`)})`);
      await wait(700);
      await p.eval(`(() => { const v = jw.view(); v.dispatch(v.state.tr.delete(0, v.state.doc.content.size)); })()`);
      assert(await p.eval<boolean>(`jw.saveTo(${q(`${tmp}/pic.html`)})`));
      assert(!(await Deno.readTextFile(`${tmp}/pic.html`)).includes(PIC.slice(0, 40)), "unused picture is not saved");
      await p.eval(`jw.view().focus()`);
      await p.key("z", CTRL);
      await wait(200);
      assert(await p.eval<boolean>(`jw.saveTo(${q(`${tmp}/pic.html`)})`));
      assertStringIncludes(await Deno.readTextFile(`${tmp}/pic.html`), PIC.slice(0, 40));
    });

    await t.step("a save that finishes after Ctrl+N does not name the new document", async () => {
      await p.eval(`jw.load("First")`);
      await slowSave(p, 800);
      await p.eval(`void jw.saveTo(${q(`${tmp}/first.html`)})`);
      await wait(200);
      await p.key("n", CTRL);
      await wait(1400);
      await slowSave(p, 0);
      assertStringIncludes(await Deno.readTextFile(`${tmp}/first.html`), "First");
      assertStringIncludes(await p.eval<string>("document.title"), "Untitled");
    });

    await t.step("text typed while a save runs stays unsaved; the next save has it", async () => {
      await p.eval(`jw.load("Start")`);
      await p.click(".ProseMirror");
      await slowSave(p, 800);
      await p.eval(`void jw.saveTo(${q(`${tmp}/typed.html`)})`);
      await wait(250);
      await p.type("LATE");
      await wait(1400);
      await slowSave(p, 0);
      assertStringIncludes(await p.eval<string>("document.title"), "•");
      assert(await p.eval<boolean>(`jw.saveTo(${q(`${tmp}/typed.html`)})`));
      assertStringIncludes(await Deno.readTextFile(`${tmp}/typed.html`), "LATE");
    });

    await t.step("edits made while a file is being read are asked about, not dropped", async () => {
      await Deno.writeTextFile(`${tmp}/next.dj`, "Next");
      await p.eval(`jw.load("Mine")`);
      await p.click(".ProseMirror");
      await p.eval(`(() => { const f = window.__fetch; window.fetch = async (u, o) => { await new Promise((r) => setTimeout(r, 900)); return f(u, o); }; })()`);
      await p.eval(`void jw.open(${q(`${tmp}/next.dj`)})`);
      await wait(250);
      await p.type("KEEP");
      await wait(1500);
      await slowSave(p, 0);
      assertEquals(await modals(p), 1);
      await answer(p, "Cancel");
      await wait(200);
      assertStringIncludes(await src(p), "KEEP");
    });

    await t.step("source pane: typing not yet applied is saved, and never lands in the next document", async () => {
      await p.eval(`jw.load("One")`);
      const toggle = `[...document.querySelectorAll("button")].find((b) => /source/i.test(b.title + b.ariaLabel) && !b.closest(".jw-source")).click()`;
      if (!(await p.eval<boolean>(`!!document.querySelector(".jw-source")`))) await p.eval(toggle);
      await wait(500);
      await p.click(".jw-source .cm-content");
      await p.type("FRESH ");
      assert(await p.eval<boolean>(`jw.saveTo(${q(`${tmp}/source.html`)})`));
      assertStringIncludes(await Deno.readTextFile(`${tmp}/source.html`), "FRESH");
      await p.type("GONE ");
      await p.eval(`jw.load("Two")`);
      await wait(700);
      assertEquals((await src(p)).trim(), "Two");
      assertEquals((await p.eval<string>(`document.querySelector(".jw-source .cm-content").innerText`)).trim(), "Two");
      await p.eval(toggle);
    });

    await t.step("shortcuts wait while a dialog asks; Escape works after a click on its text", async () => {
      await p.eval(`jw.load("Doc")`);
      await p.click(".ProseMirror");
      await p.type("x");
      await p.key("n", CTRL);
      await wait(150);
      await p.key("n", CTRL);
      await wait(150);
      assertEquals(await modals(p), 1);
      await p.click(".jw-modal-msg");
      await p.key("Escape");
      await wait(150);
      assertEquals(await modals(p), 0);
      assertStringIncludes(await src(p), "x");
    });

    await t.step("saving through a symlink writes its target and keeps the file mode", async () => {
      await Deno.writeTextFile(`${tmp}/real.html`, "old");
      await Deno.chmod(`${tmp}/real.html`, 0o640);
      await Deno.symlink(`${tmp}/real.html`, `${tmp}/link.html`);
      await p.eval(`jw.load("Linked")`);
      assert(await p.eval<boolean>(`jw.saveTo(${q(`${tmp}/link.html`)})`));
      assert((await Deno.lstat(`${tmp}/link.html`)).isSymlink);
      assertStringIncludes(await Deno.readTextFile(`${tmp}/real.html`), "Linked");
      assertEquals((await Deno.stat(`${tmp}/real.html`)).mode! & 0o777, 0o640);
      for await (const e of Deno.readDir(tmp)) assert(!e.name.endsWith(".jw-tmp"), e.name);
    });
  } finally {
    await p.close();
    await Deno.remove(tmp, { recursive: true });
  }
});

Deno.test({ name: "regressions: hostile and odd documents", ignore: !URL_, sanitizeResources: false, sanitizeOps: false }, async (t) => {
  const p = await launch(URL_!, { width: 1300, height: 900 });
  const IMG = `<img src=x onerror="window.__pwn=1;parent.postMessage('pwn','*')">`;
  const HOSTILE =
    `\`\`\` =meta\nfooter: | </style><script>window.__pwn=1</script> |\n\`\`\`\n\n# Hi\n\nm $\`\\text{${IMG}}\` and [link](javascript:window.__pwn=1)\n\n` +
    `{kind=rect w=30mm h=12mm fill="\\">${"<img src=x onerror='window.__pwn=3'>"}"}\n::: shape\nBox\n:::\n\n\`\`\` =html\n${IMG}<script>window.__pwn=1</script><svg width="40" height="20" viewBox="0 0 40 20"><rect class="ok" width="40" height="20"/></svg>\n\`\`\`\n`;
  const pwn = () => p.eval<number | undefined>("window.__pwn");
  try {
    await t.step("nothing in a document runs: editor, slide show, print, preview", async () => {
      await p.eval(`addEventListener("message", (e) => e.data === "pwn" && (window.__pwn = 2))`); // from the preview's sandboxed frame
      await p.eval(`jw.load(${q(HOSTILE)})`);
      await wait(600);
      assertEquals(await pwn(), undefined, "editor");
      await p.eval("jw.preparePrint()");
      await wait(400);
      assertEquals(await pwn(), undefined, "print");
      assert(await p.eval<boolean>(`!!document.querySelector(".jw-print rect.ok")`), "the picture still shows");
      await p.key("F5");
      await wait(500);
      assertEquals(await pwn(), undefined, "slide show");
      await p.key("Escape");
      await wait(300);
      await p.key("F2", CTRL);
      await wait(700);
      assertEquals(await pwn(), undefined, "preview");
      assertStringIncludes(await src(p), "onerror", "the source is kept as it was");
    });

    await t.step("preview: Escape pressed inside its frame closes it", async () => {
      const at = await p.eval<[number, number]>(
        `(() => { const r = document.querySelector(".jw-preview-frame").getBoundingClientRect(); return [r.left + r.width / 2, r.top + 120]; })()`,
      );
      await p.mouse(at[0], at[1]);
      await wait(150);
      await p.key("Escape");
      await wait(300);
      assert(await p.eval<boolean>(`!document.querySelector(".jw-preview")`));
    });

    await t.step("the saved file, opened in a browser: its scripts run, the document's do not", async () => {
      const dir = await Deno.makeTempDir({ prefix: "jw-reg-" });
      const f = await launch("about:blank");
      try {
        await p.eval(`jw.load(${q("``` =meta\nfooter: | {page} |\nview: pages\n```\n\n" + HOSTILE.slice(HOSTILE.indexOf("# Hi")) + "para\n\n".repeat(90))})`);
        assert(await p.eval<boolean>(`jw.saveTo(${q(`${dir}/h.html`)})`));
        await f.cdp("Page.navigate", { url: `file://${dir}/h.html` });
        await wait(1200);
        assertEquals(await f.eval<number | undefined>("window.__pwn"), undefined);
        assert(await f.eval<boolean>(`document.querySelectorAll(".jw-pg-sheets > *").length > 1`), "pager ran");
      } finally {
        await f.close();
        await Deno.remove(dir, { recursive: true });
      }
    });

    await t.step("the editor and the saved file break pages at the same places", async () => {
      const item = (i: number) => `- Item ${i}: ${"some words that fill the line ".repeat(1 + (i % 5))}https://example.com/${"long".repeat(12 + i)}`;
      const rows = Array.from({ length: 40 }, (_, i) => `| ${i} | ${"cell text ".repeat(1 + (i % 4))} |`).join("\n");
      const dj = `\`\`\` =meta\nfooter: | {page} |\nview: pages\n\`\`\`\n\n# Report\n\n::: toc\n:::\n\n` + Array.from(
        { length: 4 },
        (_, k) =>
          `## Part ${k}\n\n${"Lorem ipsum dolor sit amet. ".repeat(30)}\n\n${Array.from({ length: 14 }, (_, i) => item(i)).join("\n")}\n\n` +
          `| A | B |\n|---|---|\n${rows}\n\n^ Table ${k}\n\n::: figure\n\`\`\` =html\n<svg width="100%" viewBox="0 0 600 200" style="display:block"><rect width="600" height="200"/></svg>\n\`\`\`\n\nCaption ${k}\n:::\n\n1. one\n\n   more\n\n2. two\n`,
      ).join("\n");
      const dir = await Deno.makeTempDir({ prefix: "jw-reg-" });
      const f = await launch("about:blank", { width: 1300, height: 900 });
      const tops = (root: string, skip: string) =>
        `(() => { const r = document.querySelector("${root}"), b = r.getBoundingClientRect(), z = b.width / r.offsetWidth; return [...r.children].filter((e) => !e.matches("${skip}")).map((e) => Math.round((e.getBoundingClientRect().top - b.top) / z)); })()`;
      try {
        await p.eval(`jw.load(${q(dj)})`);
        await wait(1500);
        assert(await p.eval<boolean>(`jw.saveTo(${q(`${dir}/p.html`)})`));
        await f.cdp("Page.navigate", { url: `file://${dir}/p.html` });
        await wait(1500);
        const n = await p.eval<number>(`document.querySelectorAll(".jw-sheet").length`);
        assert(n > 5, `${n} sheets`);
        assertEquals(await f.eval<number>(`document.querySelectorAll(".jw-pg-sheets > *").length`), n);
        const [a, b] = [await p.eval<number[]>(tops(".ProseMirror", "x")), await f.eval<number[]>(tops("main", "script,style"))];
        assertEquals(a.length, b.length);
        a.forEach((y, i) => assert(Math.abs(y - b[i]) <= 2, `block ${i}: editor ${y}, file ${b[i]}`));
        // no line of a list leaves its sheet in the saved file
        const bad = await f.eval<number>(
          `(() => { const s = [...document.querySelectorAll(".jw-pg-sheets > *")].map((e) => e.getBoundingClientRect()); return [...document.querySelectorAll("main li")].filter((e) => { const r = e.getBoundingClientRect(); return !s.some((x) => r.top >= x.top - 1 && r.bottom <= x.bottom + 1); }).length; })()`,
        );
        assertEquals(bad, 0);
      } finally {
        await f.close();
        await Deno.remove(dir, { recursive: true });
      }
    });

    await t.step("a document's own picture styles never reach the editor's caret helpers", async () => {
      const dot = "data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7";
      await p.eval(
        `jw.load(${
          q("``` =css\n.jw-page img { display: block; width: 100%; margin: 9px; border: 3px solid red }\n```\n\n::: table\n- - ![dot](" + dot + ")\n:::")
        })`,
      );
      await wait(400);
      const sizes = await p.eval<number[][]>(
        `[...document.querySelectorAll(".ProseMirror-separator")].map((e) => [e.offsetWidth, e.offsetHeight, parseFloat(getComputedStyle(e).marginBottom)])`,
      );
      assert(sizes.length > 0, "the picture has caret helpers");
      sizes.forEach((s) => assertEquals(s, [0, 0, 0]));
    });

    await t.step("a document that differs only in its own styles is shown with them, not with the last document's", async () => {
      for (const c of ["rgb(255, 0, 0)", "rgb(0, 0, 255)", ""]) {
        await p.eval(`jw.load(${q((c && "``` =css\n.jw-page p { color: " + c + " }\n```\n\n") + "Text")})`);
        await wait(150);
        const got = await p.eval<string>(`getComputedStyle(document.querySelector(".ProseMirror p")).color`);
        assert(c ? got === c : got !== "rgb(0, 0, 255)", `${c || "no styles"}: ${got}`);
      }
    });

    await t.step("a floating picture stands beside the text in the editor, as in the saved file", async () => {
      const pic = `data:image/svg+xml;base64,${btoa('<svg xmlns="http://www.w3.org/2000/svg" width="400" height="300"/>')}`;
      // [picture left, right, width] in px from the edges of the text column, 1 = it reaches below the text beside it
      const at = (root: string) =>
        `(() => { const r = document.querySelector(${
          q(root)
        }), i = r.querySelector("img[alt=pic]").getBoundingClientRect(), t = [...r.querySelectorAll("p")].find((e) => e.textContent.includes("Beside")).getBoundingClientRect();
          return [i.left - t.left, t.right - i.right, i.width, i.bottom > t.bottom].map(Math.round); })()`;
      const dir = await Deno.makeTempDir({ prefix: "jw-float-" });
      try {
        for (const a of ["float=right width=30mm", "float=left width=30mm", 'float=right width="50%"', 'width="50%"']) {
          await p.eval(`jw.load(${q("``` =css\n.pic { margin: 0; line-height: 0 }\n```\n\n{.pic}\n![pic](" + pic + "){" + a + "}\n\nBeside the picture.")})`);
          await wait(300);
          const editor = await p.eval<number[]>(at(".ProseMirror"));
          await Deno.writeTextFile(`${dir}/f.html`, await p.eval<string>("jw.html()"));
          const f = await launch(`file://${dir}/f.html`, { width: 1300, height: 900 });
          try {
            await wait(300);
            const saved = await f.eval<number[]>(at("main"));
            editor.forEach((v, i) => assert(Math.abs(v - saved[i]) <= 2, `${a}: editor ${editor}, saved file ${saved}`));
          } finally {
            await f.close();
          }
        }
      } finally {
        await Deno.remove(dir, { recursive: true });
      }
    });

    await t.step("a page break after a full page adds no empty page", async () => {
      await p.eval(`jw.load(${q('``` =meta\npage: A4\nmargin: 20mm\n```\n\n{style="height:965px;margin:0"}\nFull\n\n{.page-break}\n* * *\n\nNext')})`);
      await wait(400);
      assertStringIncludes(await p.eval<string>(`document.querySelector(".jw-status").innerText`), "of 2");
    });

    await t.step("absurd nesting does not kill the core", async () => {
      for (const s of ["> ".repeat(5000) + "deep", "``` =sheet\n| =" + "(".repeat(1000) + "1 |\n```", "::: a\n".repeat(3000) + "deep", "_{".repeat(3000)]) {
        await p.eval(`jw.load(${q(s)})`);
        await wait(150);
        await p.eval(`jw.html().length`);
      }
      await p.eval(`jw.load("Alive")`);
      assertStringIncludes(await p.eval<string>("jw.html()"), "Alive");
    });

    await t.step("a table with a caption: columns still resize", async () => {
      await p.eval(`jw.load("| A | B |\\n|---|---|\\n| 1 | 2 |\\n\\n^ Cap")`);
      await wait(400);
      const r = await p.eval<[number, number]>(
        `(() => { const b = document.querySelector(".ProseMirror td").getBoundingClientRect(); return [b.right, b.top + b.height / 2]; })()`,
      );
      for (const dx of [9, 4, 2]) (await p.cdp("Input.dispatchMouseEvent", { type: "mouseMoved", x: r[0] - dx, y: r[1] }), await wait(60)); // shows the handle
      await p.drag(r[0] - 2, r[1], r[0] - 80, r[1]);
      await wait(300);
      assertStringIncludes(await src(p), "px");
      assertStringIncludes(await src(p), "Cap");
    });

    await t.step("Ctrl+Shift+E tracks changes and leaves the paragraph's alignment alone", async () => {
      await p.eval(`jw.load("Plain")`);
      await p.click(".ProseMirror p");
      await p.key("E", CTRL | 8);
      await wait(150);
      await p.key("E", CTRL | 8);
      await wait(150);
      assertEquals((await src(p)).trim(), "Plain");
    });
  } finally {
    await p.close();
  }
});
