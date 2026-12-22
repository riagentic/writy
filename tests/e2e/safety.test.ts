// Work must not get lost: each step is a way it was (IMPROVEMENTS.md, 7e).
import { assert, assertEquals, assertStringIncludes } from "@std/assert";
import { launch, type Page } from "./cdp.ts";

const URL_ = Deno.env.get("JW_URL");
const CTRL = 2;
const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));
const q = JSON.stringify;
const src = (p: Page) => p.eval<string>("jw.source()");
const load = async (p: Page, s: string) => (await p.eval(`jw.load(${q(s)})`), await wait(200));
const dirty = (p: Page) => p.eval<boolean>(`document.title.startsWith("\u2022")`);
const drafts = `${Deno.env.get("XDG_DATA_HOME")}/writy/drafts`;
const draftText = async () => {
  let all = "";
  try {
    for (const e of Deno.readDirSync(drafts)) if (e.name.endsWith(".html")) all += await Deno.readTextFile(`${drafts}/${e.name}`);
  } catch { /* no folder yet */ }
  return all;
};
const PNG = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
const SHEET = "{#S}\n``` =sheet\n| a |\n|---|\n| 1 |\n```\n";
const CELL = '.jw-sheet-grid td[data-r="1"][data-c="0"]';

Deno.test({ name: "work must not get lost", ignore: !URL_, sanitizeResources: false, sanitizeOps: false }, async (t) => {
  const p = await launch(URL_!, { width: 1300, height: 900 });
  const tmp = await Deno.makeTempDir({ prefix: "jw-safe-" });
  const read = (f: string) => Deno.readTextFile(`${tmp}/${f}`);
  const saveTo = (f: string) => p.eval<boolean>(`jw.saveTo(${q(`${tmp}/${f}`)})`);
  try {
    await t.step("a cell being typed: unsaved mark, backup and save; Escape makes it clean again", async () => {
      await load(p, SHEET);
      await saveTo("cell.html");
      assertEquals(await dirty(p), false);
      await p.click(CELL);
      await p.press("LOST9");
      await wait(100);
      assertEquals(await dirty(p), true);
      await p.key("Escape");
      await wait(100);
      assertEquals(await dirty(p), false, "given up: nothing to save");
      await p.press("KEEP7");
      await wait(4200);
      assertStringIncludes(await draftText(), "KEEP7");
      assert(await p.eval<boolean>(`!!document.querySelector(".jw-cell-edit")`), "the backup does not end the typing");
      assert(await saveTo("cell.html"));
      assertStringIncludes(await read("cell.html"), "KEEP7");
    });

    await t.step("a shape's text being typed is saved by Ctrl+S", async () => {
      await load(p, "Hello\n\n{kind=rect x=0mm y=0mm w=40mm h=20mm}\n::: shape\nold\n:::\n\nAfter\n");
      await saveTo("shape.html");
      const c = await p.eval<{ x: number; y: number }>(
        `(() => { const r = document.querySelector(".jw-shape-box").getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2 }; })()`,
      );
      await p.mouse(c.x, c.y, 2);
      await wait(100);
      await p.type("fresh words");
      await p.key("s", CTRL);
      await wait(600);
      assertStringIncludes(await read("shape.html"), "fresh words");
    });

    await t.step("typing without a pause is backed up", async () => {
      await load(p, "Start\n");
      await p.eval(`jw.caretAfter("Start")`);
      for (let i = 0; i < 26; i++) (await p.type(" w" + i), await wait(450));
      assertStringIncludes(await draftText(), "w10");
      await saveTo("typed.html");
    });

    await t.step("the same window loaded again offers the unsaved work at once", async () => {
      await load(p, "Before the reload\n");
      await p.eval(`jw.caretAfter("reload")`);
      await p.type(" UNSAVED");
      await wait(3600);
      assertStringIncludes(await draftText(), "UNSAVED");
      p.cdp("Page.reload").catch(() => {});
      await wait(400);
      await p.cdp("Page.handleJavaScriptDialog", { accept: true }).catch(() => {});
      const asked = () => p.eval<string>(`document.querySelector(".jw-modal")?.textContent ?? ""`).catch(() => "");
      for (let i = 0; i < 100 && !(await asked()); i++) await wait(150); // the page is being loaded
      assertStringIncludes(await asked(), "unsaved changes");
      await p.eval(`[...document.querySelectorAll(".jw-modal button")].find((b) => b.textContent === "Restore").click()`);
      await wait(600);
      assertStringIncludes(await src(p), "UNSAVED");
      await saveTo("restored.html");
      await wait(300);
      assertEquals(await draftText(), "");
    });

    await t.step("the source pane never undoes what was just typed in the page", async () => {
      await load(p, "alpha\n");
      await p.click('[aria-label="Toggle source view"]');
      await wait(400);
      await p.eval(`jw.caretAfter("alpha")`);
      await p.type("QUICK");
      await p.eval(`document.querySelector(".cm-content").focus()`);
      await p.key("End", CTRL);
      await p.type("z");
      await wait(800);
      assertStringIncludes(await src(p), "alphaQUICK");
      assertStringIncludes(await src(p), "z");
      await p.click('[aria-label="Toggle source view"]');
      await wait(200);
    });

    await t.step("attachments: kept when a link or raw HTML names them, gone when nothing does", async () => {
      await Deno.writeFile(`${tmp}/pic.png`, Uint8Array.from(atob(PNG), (c) => c.charCodeAt(0)));
      await load(p, "x\n");
      await p.eval(`jw.caretAfter("x")`);
      await p.eval(`jw.insertFile(${q(`${tmp}/pic.png`)})`);
      await p.eval(`jw.setSource("[big](#att:pic.png)\\n")`);
      await saveTo("link.html");
      assertStringIncludes(await read("link.html"), PNG.slice(0, 40));
      await p.eval(`jw.setSource("nothing\\n")`);
      await saveTo("gone.html");
      assert(!(await read("gone.html")).includes(PNG.slice(0, 40)));
    });

    await t.step("a picture copied into another document comes along", async () => {
      await load(p, "one\n");
      await p.eval(`jw.caretAfter("one")`);
      await p.eval(`jw.insertFile(${q(`${tmp}/pic.png`)})`);
      await p.eval(`(() => { const v = jw.view(); window.__html = v.serializeForClipboard(v.state.doc.slice(0, v.state.doc.content.size)).dom.innerHTML; })()`);
      await load(p, "two\n");
      await p.eval(`(jw.caretAfter("two"), jw.view().pasteHTML(window.__html))`);
      await saveTo("copy.html");
      assertStringIncludes(await read("copy.html"), PNG.slice(0, 40));
      assertStringIncludes(await src(p), "#att:pic.png");
    });

    await t.step("HTML pasted from a hostile page cannot break saving", async () => {
      await load(p, "safe\n");
      await p.eval(`(jw.caretAfter("safe"), jw.view().pasteHTML('<img data-jw-t="image" data-jw=\\'{"src":5,"a":{"x":[1]}}\\' src="x">'))`);
      assert(await saveTo("hostile.html"));
    });

    await t.step("a read-only file is not replaced", async () => {
      await Deno.writeTextFile(`${tmp}/ro.html`, "mine");
      await Deno.chmod(`${tmp}/ro.html`, 0o444);
      await load(p, "other\n");
      assertEquals(await saveTo("ro.html"), false);
      assertEquals(await read("ro.html"), "mine");
      assertStringIncludes(await p.eval<string>(`document.querySelector(".jw-toast.error").textContent`), "read-only");
    });

    await t.step("after the slideshow the page has the cursor again", async () => {
      await load(p, "# One\n\n# Two\n");
      await saveTo("show.html");
      await p.eval(`jw.caretAfter("Two")`);
      await p.key("F5");
      await wait(400);
      await p.key("Escape");
      await wait(300);
      assertEquals(await p.eval<string>(`(document.querySelector(".jw-show") ? "show " : "") + document.activeElement.className.split(" ")[0]`), "ProseMirror");
    });
  } finally {
    await p.close();
    await Deno.remove(tmp, { recursive: true });
  }
});
