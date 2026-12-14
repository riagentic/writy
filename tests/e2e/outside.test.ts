// The open file, changed by another program: shown by itself, never over unsaved work, never overwritten unasked.
// Run: see README (End-to-end).
import { assert, assertEquals, assertStringIncludes } from "@std/assert";
import { launch, type Page } from "./cdp.ts";

const URL_ = Deno.env.get("JW_URL");
const CTRL = 2;
const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));
const q = (v: string) => JSON.stringify(v);
const src = (p: Page) => p.eval<string>("jw.source()");
const bar = (p: Page) => p.eval<string>(`document.querySelector(".jw-outside")?.innerText ?? ""`);
const modals = (p: Page) => p.eval<number>(`document.querySelectorAll(".jw-modal").length`);
const press = (p: Page, box: string, label: string) =>
  p.eval(`[...document.querySelectorAll(${q(`${box} button`)})].find((b) => b.textContent === ${q(label)}).click()`);
const until = async (what: string, f: () => Promise<boolean>) => {
  for (let i = 0; i < 50; i++) {
    if (await f()) return;
    await wait(100);
  }
  throw new Error(`timed out: ${what}`);
};
const LOOKS = 2600; // long enough for two looks and a reload

Deno.test({ name: "the open file changes outside", ignore: !URL_, sanitizeResources: false, sanitizeOps: false }, async (t) => {
  const p = await launch(URL_!, { width: 1300, height: 900 });
  const tmp = await Deno.makeTempDir({ prefix: "jw-out-" });
  const file = `${tmp}/doc.html`;
  const read = () => Deno.readTextFile(file);
  /** Another program swaps a word in the file. */
  const swap = async (a: string, b: string) => {
    const s = await read();
    assertStringIncludes(s, a);
    await Deno.writeTextFile(file, s.replaceAll(a, b));
  };
  /** A saved file with `text`, freshly open and unedited. */
  const fresh = async (text: string) => {
    await p.eval(`jw.load(${q(text)})`);
    await p.eval(`jw.saveTo(${q(`${tmp}/made.html`)})`);
    await p.eval(`jw.load("Other")`);
    await Deno.copyFile(`${tmp}/made.html`, file);
    await p.eval(`jw.open(${q(file)})`);
    await until("opened", async () => await p.eval<string>("jw.path()") === file);
    await wait(300);
  };
  const edit = async (text: string) => (await p.click(".ProseMirror p"), await p.type(text));
  try {
    await t.step("no edits here: the new version shows by itself, at the same place, still saved", async () => {
      await fresh(Array.from({ length: 200 }, (_, i) => `Line ${i} alpha`).join("\n\n"));
      await p.eval(`document.querySelector(".jw-canvas").scrollTop = 2500`);
      await wait(200);
      await swap("alpha", "beta");
      await until("the new version", async () => (await src(p)).includes("Line 199 beta"));
      await wait(300);
      assertEquals(await p.eval<number>(`document.querySelector(".jw-canvas").scrollTop`), 2500);
      assert(!(await p.eval<string>("document.title")).includes("•"));
      assertEquals(await bar(p), "");
    });

    await t.step("a reloaded window comes back to the same document and place, and still follows the file", async () => {
      await p.eval("window.__old = true");
      await p.cdp("Page.reload");
      await until("the document again", async () => await p.eval<boolean>(`!window.__old && jw.source().includes("Line 199 beta")`).catch(() => false));
      await wait(500);
      assertEquals(await p.eval<string>("jw.path()"), file);
      assertEquals(await p.eval<number>(`document.querySelector(".jw-canvas").scrollTop`), 2500);
      await swap("Line 0 beta", "Line 0 BETA");
      await until("the next version", async () => (await src(p)).includes("Line 0 BETA"));
      await swap("Line 0 BETA", "Line 0 beta");
      await until("the first version", async () => (await src(p)).includes("Line 0 beta"));
    });

    await t.step("a file replaced by another one (how most editors save) is followed too, again and again", async () => {
      for (const [a, b] of [["beta", "gamma"], ["gamma", "delta"]]) {
        await Deno.writeTextFile(`${tmp}/new`, (await read()).replaceAll(a, b));
        await Deno.rename(`${tmp}/new`, file);
        await until(b, async () => (await src(p)).includes(`Line 0 ${b}`));
      }
    });

    await t.step("pages stay in order after an update that keeps the document's height", async () => {
      await fresh("First\n\n{.page-break}\n* * *\n\nSecond alpha");
      const top = () =>
        p.eval<number>(`[...document.querySelectorAll(".ProseMirror p")].at(-1).offsetTop - document.querySelectorAll(".jw-sheet")[1].offsetTop`);
      const before = await top();
      assert(before > 0, "the text after the break starts on the second sheet");
      await swap("alpha", "gamma");
      await until("the new version", async () => (await src(p)).includes("gamma"));
      await wait(500);
      assertEquals(await top(), before);
    });

    await t.step("our own save is not taken for an outside change; a touched file keeps the undo history", async () => {
      await fresh("Start");
      await edit("MINE");
      await p.key("s", CTRL);
      await until("saved", async () => (await read()).includes("MINE"));
      await wait(LOOKS);
      await Deno.utime(file, new Date(), new Date());
      await wait(LOOKS);
      assertEquals(await p.eval<number>(`[...document.querySelectorAll(".jw-toast")].filter((t) => t.textContent.startsWith("Updated")).length`), 0);
      await p.key("z", CTRL);
      await wait(150);
      assert(!(await src(p)).includes("MINE"), "undo still works");
    });

    await t.step("unsaved edits stay; Reload takes the file's version", async () => {
      await fresh("Base alpha");
      await edit("MINE");
      await swap("alpha", "beta");
      await until("the bar", async () => (await bar(p)).includes("changed outside"));
      assertStringIncludes(await src(p), "MINE");
      await press(p, ".jw-outside", "Reload");
      await until("reloaded", async () => (await src(p)).trim() === "Base beta");
      assertEquals(await bar(p), "");
      assert(!(await p.eval<string>("document.title")).includes("•"));
    });

    await t.step("Keep mine: the next save replaces that version without asking, a newer one is asked about", async () => {
      await fresh("Base alpha");
      await edit("MINE");
      await swap("alpha", "beta");
      await until("the bar", async () => !!(await bar(p)));
      await press(p, ".jw-outside", "Keep mine");
      await wait(LOOKS);
      assertEquals(await bar(p), "");
      await swap("beta", "gamma");
      await until("the bar again", async () => !!(await bar(p)));
      await press(p, ".jw-outside", "Keep mine");
      await wait(200);
      await p.key("s", CTRL);
      await until("saved", async () => (await read()).includes("MINE"));
      assertEquals(await modals(p), 0);
    });

    await t.step("Save right after an outside change asks once, and Cancel leaves both versions alone", async () => {
      await fresh("Base alpha");
      await edit("MINE");
      await swap("alpha", "beta");
      await p.key("s", CTRL); // before Writy had a look
      await p.key("s", CTRL);
      await until("the question", async () => await modals(p) > 0);
      await wait(400);
      assertEquals(await modals(p), 1);
      await press(p, ".jw-modal", "Cancel");
      await wait(200);
      assert(!(await read()).includes("MINE"));
      assertStringIncludes(await src(p), "MINE");
      await p.key("s", CTRL);
      await until("the question", async () => await modals(p) > 0);
      await press(p, ".jw-modal", "Replace it");
      await until("saved", async () => (await read()).includes("MINE"));
      await wait(LOOKS);
      assertEquals(await bar(p), "");
    });

    await t.step("half a file is not shown; the rest of it is", async () => {
      await fresh("Base alpha");
      const next = (await read()).replaceAll("alpha", "beta");
      await Deno.writeTextFile(file, next.slice(0, next.length - 40));
      await until("the bar", async () => (await bar(p)).includes("can't be read"));
      assertEquals((await src(p)).trim(), "Base alpha");
      await Deno.writeTextFile(file, next);
      await until("the whole file", async () => (await src(p)).trim() === "Base beta");
      assertEquals(await bar(p), "");
    });

    await t.step("a deleted file changes nothing here, and Save writes it again", async () => {
      await fresh("Base alpha");
      await Deno.remove(file);
      await wait(LOOKS);
      assertEquals((await src(p)).trim(), "Base alpha");
      await edit("MINE");
      await p.key("s", CTRL);
      await until("written again", async () => (await read().catch(() => "")).includes("MINE"));
    });

    await t.step("an open dialog holds the new version back until it closes", async () => {
      await fresh("Base alpha");
      await p.click(".ProseMirror p");
      await p.key("k", CTRL);
      await until("the link dialog", async () => await modals(p) === 1);
      await swap("alpha", "beta");
      await wait(LOOKS);
      assertStringIncludes(await src(p), "alpha");
      await p.key("Escape");
      await until("the new version", async () => (await src(p)).includes("beta"));
    });

    await t.step("unsaved work restored after a crash still knows the file changed meanwhile", async () => {
      await fresh("Base alpha");
      const dir = `${Deno.env.get("XDG_DATA_HOME") ?? `${Deno.env.get("HOME")}/.local/share`}/writy/drafts`;
      await edit("MINE");
      await until("the draft", async () => {
        for await (const e of Deno.readDir(dir)) if (e.name.endsWith(".json")) return true;
        return false;
      });
      const id = [...Deno.readDirSync(dir)].find((e) => e.name.endsWith(".json"))!.name.slice(0, -5);
      const meta = JSON.parse(await Deno.readTextFile(`${dir}/${id}.json`));
      await Deno.copyFile(`${dir}/${id}.html`, `${dir}/old.html`);
      await Deno.writeTextFile(`${dir}/old.json`, JSON.stringify({ ...meta, id: "old", time: Date.now() - 600_000 }));
      await Deno.remove(`${dir}/${id}.html`);
      await Deno.remove(`${dir}/${id}.json`);
      await swap("alpha", "beta");
      const p2 = await launch(URL_!);
      try {
        await until("the recovery question", async () => await modals(p2) === 1);
        await press(p2, ".jw-modal", "Restore");
        await until("the bar", async () => (await bar(p2)).includes("changed outside"));
        assertStringIncludes(await src(p2), "MINE");
        await press(p2, ".jw-outside", "Reload"); // drops the draft
        await until("the file", async () => (await src(p2)).trim() === "Base beta");
        await wait(300);
      } finally {
        await p2.close();
      }
    });
  } finally {
    await p.close();
    await Deno.remove(tmp, { recursive: true });
  }
});
