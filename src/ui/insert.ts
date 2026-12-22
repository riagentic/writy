// What Insert and Document do when they ask something first (used by the ribbon and by the command search).
import { prefs } from "../cell/prefs.ts";
import * as C from "../editor/commands.ts";
import { io } from "../editor/io.ts";
import { colLetters } from "../editor/refs.ts";
import { getView, insertMediaFromPath, metaGet, metaSet } from "../editor/session.ts";
import { enterSheet, lastRange } from "../editor/sheetview.ts";
import { addAtt } from "../editor/store.ts";
import { chartForm } from "../editor/views.ts";
import { ask, form, toast } from "./dialog.ts";

const v = () => getView();

export async function insertTable() {
  const r = await form("Custom table size", [{ key: "rows", label: "Rows", value: "3" }, { key: "cols", label: "Columns", value: "3" }]);
  const view = v();
  if (!r || !view) return;
  C.insertTable(view, Math.max(1, Math.min(200, +r.rows || 3)), Math.max(1, Math.min(30, +r.cols || 3)));
}

export async function insertMedia(kind: "picture" | "video") {
  try {
    const path = await prefs.pick(kind);
    if (path) await insertMediaFromPath(path);
  } catch (e) {
    toast((e as Error).message, "error");
  }
}

export async function attachFile() {
  const path = await prefs.pick("any");
  const view = v();
  if (!path || !view) return;
  const m = await io.readMedia(path);
  const src = addAtt(m.name, m.mime, m.b64);
  C.insert(view, C.N.paragraph.create(null, view.state.schema.text(`📎 ${m.name}`, [C.K.link.create({ href: src })])));
}

function sheetId(): string {
  const ids = new Set<string>();
  v()?.state.doc.descendants((n) => {
    if (n.type.name === "sheet") ids.add(n.attrs.id);
    return true;
  });
  let i = 1;
  while (ids.has(`Sheet${i}`)) i++;
  return `Sheet${i}`;
}

export async function insertChart() {
  const view = v();
  if (!view) return;
  // the range last selected in a sheet that still exists, else the whole first sheet
  const ids = new Set<string>();
  view.state.doc.descendants((n) => void (n.type.name === "sheet" && ids.add(n.attrs.id)));
  let first = ids.has(lastRange.split("!")[0]) ? lastRange : "";
  view.state.doc.descendants((n) => {
    if (!first && n.type.name === "sheet") {
      first = `${n.attrs.id}!A1:${colLetters((n.attrs.rows[0]?.length ?? 2) - 1)}${n.attrs.rows.length}`;
    }
    return true;
  });
  const r = await chartForm("Insert chart", first || "Sheet1!A1:B4", "bar", "");
  if (r) C.insert(view, C.node("chart", r));
}

export async function insertCalc() {
  const view = v();
  if (!view) return;
  const ref = await ask("Show the value of cell (e.g. Sheet1!D4) — it updates when the sheet changes", "Sheet1!A1");
  if (ref) C.insert(view, C.node("calc", { ref }));
}

export async function insertEquation() {
  const view = v();
  if (!view) return;
  const tex = await ask("Equation (LaTeX), e.g. E = mc^2", "");
  if (tex) C.insert(view, C.node("math", { tex }));
}

export async function insertRaw() {
  const view = v();
  if (!view) return;
  const html = await ask("Raw HTML block (shown as-is in the saved document)", "<div></div>", true);
  if (html) C.insert(view, C.node("raw_block", { format: "html", text: html }));
}

export async function insertFootnote() {
  const view = v();
  if (!view) return;
  const t = await ask("Footnote text", "");
  if (t !== null) C.footnote(view, t);
}

export async function pageSetup() {
  const m = metaGet();
  const r = await form("Page setup", [
    { key: "page", label: "Paper size", value: m.page || "A4", options: ["A4", "A5", "A3", "Letter", "Legal"] },
    { key: "orientation", label: "Orientation", value: m.orientation || "portrait", options: ["portrait", "landscape"] },
    { key: "margin", label: "Margins (e.g. 20mm or 25mm 20mm)", value: m.margin || "20mm" },
  ]);
  if (r) metaSet({ ...r, orientation: r.orientation === "portrait" ? "" : r.orientation });
}

export async function docProps() {
  const m = metaGet();
  const r = await form("Document properties", [
    { key: "title", label: "Title", value: m.title || "" },
    { key: "author", label: "Author", value: m.author || prefs.author },
    { key: "description", label: "Description", value: m.description || "" },
    { key: "lang", label: "Language (en, de, cs …)", value: m.lang || "" },
  ]);
  if (r) metaSet(r);
}

export async function setAuthor() {
  const name = await ask("Your name (used for comments and tracked changes)", prefs.author);
  if (name !== null) prefs.setAuthor(name);
}

export function insertSheet(): void {
  const view = v();
  if (!view) return;
  C.insertSheet(view, sheetId());
  enterSheet(view);
}

/** An arrow or line from the top left; other shapes take their default size. */
export function insertShape(kind: string): void {
  const view = v();
  if (!view) return;
  const attrs = kind === "arrow" || kind === "line"
    ? { kind, w: "50mm", h: "0mm", a: { from: "tl" } }
    : kind === "textbox"
    ? { kind: "rect", fill: "#fffbe6", stroke: "#d4b02c", text: "Text box" }
    : { kind };
  C.insert(view, C.node("shape", attrs));
}
