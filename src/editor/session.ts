// The open document: editor lifecycle, open/save/import/export, source sync, ribbon state.
import { serverFn } from "aio";
import { signal } from "aio/air";
import { commands, history, model as pmModel, state, tables, view as pmView } from "../vendor/pm.js";
import type { model as M, state as S, view as V } from "../vendor/pm.js";
import type { files, FoundDraft } from "../server/files.server.ts";
import { prefs } from "../cell/prefs.ts";
import * as core from "../core/index.ts";
import { type Att, para, str, walk, type X } from "../doc/xast.ts";
import { schema } from "./schema.ts";
import { fromPM, toPM } from "./convert.ts";
import { isPlain, plugins, setBlockAttr } from "./setup.ts";
import { changeCase, clearFormat, list, notesFollow } from "./commands.ts";
import { formattingMarks, marksPlugin } from "./marks.ts";
import { slideFitPlugin } from "./slidefit.ts";
import { nodeViews, shapeKeys } from "./views.ts";
import { defuse } from "../doc/safe.ts";
import { addAtt, allAtts, getAtt, getPending, onPending, recompute, setAtts, setPending, usedAtts } from "./store.ts";
import { trackedCut, trackPlugin } from "./track.ts";
import { fromOutside, hasText, plainText, toOutside } from "./clipboard.ts";
import { pagesPlugin } from "./paginate.ts";
import { highlightPlugin } from "./highlight.ts";
import { parseTable, sheetKeys } from "./sheetview.ts";
import { fromCalc, renameRefs, sheetIdOf } from "./refs.ts";
import { textStats } from "./stats.ts";
import { findPlugin } from "./find.ts";
import { ask, choose, toast } from "../ui/dialog.ts";
import { b64Of, busy, io } from "./io.ts";
import { toCsv, withExt } from "../ui/text.ts";

const api = serverFn<typeof files>("files");

export type Active = {
  marks: Record<string, boolean>;
  /** Formatting marks (¶) shown. */
  pilcrow: boolean;
  /** Something is selected (Cut / Copy). */
  sel: boolean;
  block: string; // p h1..h6 code quote
  align: string;
  spacing: string;
  list: "" | "bullet" | "ordered" | "task";
  table: boolean;
  font: string;
  size: string;
  color: string;
  bg: string;
  node: string;
  undo: boolean;
  redo: boolean; // selected atom type, if any
};
const NO_ACTIVE: Active = {
  marks: {},
  pilcrow: false,
  sel: false,
  block: "p",
  align: "",
  spacing: "",
  list: "",
  table: false,
  font: "",
  size: "",
  color: "",
  bg: "",
  node: "",
  undo: false,
  redo: false,
};

export const doc = {
  path: signal(""),
  name: signal("Untitled"),
  dirty: signal(false),
  words: signal(0),
  chars: signal(0),
  /** Words in the selection (0 = no selection). */
  selWords: signal(0),
  active: signal<Active>(NO_ACTIVE),
  source: signal(""),
  stale: signal(false),
  /** The file was changed by another program and is not shown: "changed" = unsaved edits here, "broken" = it cannot be read. */
  outside: signal<"" | "changed" | "broken">(""),
  meta: signal(""),
  /** The document's own styles (the `=css` block). */
  css: signal(""),
  /** First top-level heading: the {title} fallback, as in the saved file. */
  heading: signal(""),
  ready: signal(false),
};

let view: V.EditorView | null = null;
let sourceOpen = false;
let fromSource = false;
let calcTimer: ReturnType<typeof setTimeout> | undefined;
let srcTimer: ReturnType<typeof setTimeout> | undefined;

export const getView = (): V.EditorView | null => view;

// ── crash recovery: unsaved work is mirrored to a draft file ──

const draftId = crypto.randomUUID();
let draftTimer: ReturnType<typeof setTimeout> | undefined;
/** The document the draft file holds (null = none, or it must be written again). */
let drafted: M.Node | null = null;
/** A draft file may exist on disk (set before its upload starts, so a drop never misses one). */
let hasDraft = false;
/** Draft uploads, touches and drops run one after another: a slow upload can never land after its drop. */
let drafts: Promise<unknown> = Promise.resolve();
const queueDraft = (f: () => Promise<unknown>) => void (drafts = drafts.then(f).catch(() => {}));
/** Bumped on every edit: a save only marks the document clean when nothing changed while it was writing. */
let rev = 0;
/** Bumped when another document is loaded: work started for the old one must not touch the new one. */
let gen = 0;
/** The newest open request; an older one that finishes later is dropped. */
let openJob = 0;
/** The file this document was last read from or written to, and the version (stamp) it had then. */
let disk = { path: "", stamp: "" };
const stampFor = (path: string): string => disk.path === path ? disk.stamp : "";
/** Drafts untouched this long belong to a closed/crashed window, when nothing better tells. */
const ORPHAN_MS = 3 * 60_000;

/** Who this browser is (all windows that can see each other's locks), and a lock this window holds for as long as it lives. */
const browser = (() => {
  try {
    const id = localStorage.getItem("writy:browser") ?? crypto.randomUUID();
    localStorage.setItem("writy:browser", id);
    return "locks" in navigator ? id : "";
  } catch {
    return "";
  }
})();
const lockOf = (id: string) => `writy:draft:${id}`;
if (browser) navigator.locks.request(lockOf(draftId), () => new Promise(() => {})).catch(() => {});

/** Does nobody work on this draft any more? */
async function isLeft(d: FoundDraft): Promise<boolean> {
  if (d.id === draftId) return false;
  const held = browser ? (await navigator.locks.query()).held ?? [] : [];
  if (held.some((l) => l.name === lockOf(d.id))) return false;
  return d.from === "gone" || (d.from === "this" && !!browser && d.browser === browser) || Date.now() - d.time > ORPHAN_MS;
}

/** The document with what is being typed in a cell or a shape. */
const docNow = (): M.Node => getPending()?.tr()?.doc ?? view!.state.doc;
/** Put that typing into the document: before it is saved, closed or replaced. */
const settle = () => getPending()?.commit();
/** Was the document clean when that typing started (`at` = its last edit)? Giving the typing up makes it clean again. */
let cleanAt = -1;
onPending(() => {
  if (getPending()) {
    if (!doc.dirty.peek()) (cleanAt = rev, doc.dirty.set(true));
    draftSoon();
  } else if (cleanAt === rev) (doc.dirty.set(false), dropDraft());
  if (!getPending()) cleanAt = -1;
});

/** Back up after a pause in typing — and in the middle of it when it goes on (rarer when that takes long). */
const PAUSE_MS = 3000, AT_LEAST_MS = 10_000;
let waitingSince = 0, draftCost = 0;
function draftSoon() {
  waitingSince ||= Date.now();
  clearTimeout(draftTimer);
  const left = Math.max(AT_LEAST_MS, draftCost * 50) - (Date.now() - waitingSince);
  draftTimer = setTimeout(saveDraft, Math.max(0, Math.min(PAUSE_MS, left)));
}
let warned = false;

function saveDraft() {
  waitingSince = 0;
  if (!view || !doc.dirty.peek()) return;
  const [path, name, stamp, at] = [doc.path.peek(), doc.name.peek(), stampFor(doc.path.peek()), docNow()];
  if (drafted && drafted.eq(at)) {
    return queueDraft(async () => {
      if (await api.draftTouch(draftId, path, name, stamp, browser) || !drafted) return;
      drafted = null; // someone threw it away while this window works on it
      saveDraft();
    });
  }
  const t0 = performance.now();
  const x = fromPM(at), html = core.fileBuild(x, usedAtts(x));
  draftCost = performance.now() - t0;
  drafted = at;
  hasDraft = true;
  queueDraft(() =>
    io.draftSave(draftId, path, name, stamp, browser, html).then(() => (warned = false), (e) => {
      if (drafted === at) drafted = null;
      if (!warned) toast(`Writy can't keep a backup of your unsaved work (${friendly(e)}). Save soon.`, "error");
      warned = true;
    })
  );
}

function dropDraft() {
  clearTimeout(draftTimer);
  waitingSince = 0;
  drafted = null;
  if (hasDraft) (hasDraft = false, queueDraft(() => api.draftDrop(draftId)));
}

/** Offer to restore drafts left by windows that closed without saving. */
async function recover() {
  for (const d of await api.draftList().catch(() => [])) {
    if (!(await isLeft(d))) continue;
    const when = new Date(d.time).toLocaleString();
    const r = await choose("Document Recovery", `Writy found unsaved changes to "${d.name}" from ${when}. Restore them?`, [
      { label: "Restore", value: "restore", primary: true },
      { label: "Discard", value: "discard" },
      { label: "Later", value: "later" },
    ]);
    if (r === "discard") await api.draftDrop(d.id);
    if (r !== "restore") continue;
    try {
      const o = core.fileRead(await io.draftRead(d.id));
      if (!o.native) throw new Error("the recovery file is damaged.");
      const x = core.djotParse(o.src);
      const stamp = d.stamp || (d.path && await api.stamp(d.path));
      if (!(await confirmDiscard())) return;
      load(x, o.atts, d.path, d.name, false, stamp);
    } catch (e) {
      toast(`Could not restore "${d.name}": ${friendly(e)}`, "error");
      continue;
    }
    doc.dirty.set(true);
    toast(`Restored "${d.name}" — save to keep it.`);
    saveDraft();
    await drafts;
    if (drafted) await api.draftDrop(d.id); // the old draft goes only when the new one is on disk
    return;
  }
}

/** Word keys that need the command layer (setup.ts cannot import it). */
const WORD_KEYS: Record<string, S.Command> = {
  "Mod-Space": (_s, _d, v) => (v && clearFormat(v), true), // Ctrl+Space: plain text again
  "Mod-Shift-n": (s, d) => commands.setBlockType(schema.nodes.paragraph)(s, d) || true,
  "Mod-Shift-l": (_s, _d, v) => (v && list(v, "bullet"), true),
  "Shift-F3": (_s, _d, v) => (v && changeCase(v), true),
  "Mod-1": setBlockAttr("spacing", "1"),
  "Mod-2": setBlockAttr("spacing", "2"),
  "Mod-5": setBlockAttr("spacing", "1.5"),
};

const BLANK: X = { t: "doc", c: [para([])] };

function makeState(d: M.Node): state.EditorState {
  return state.EditorState.create({
    doc: d,
    plugins: plugins([trackPlugin, findPlugin, pagesPlugin, highlightPlugin, marksPlugin, slideFitPlugin, shapeKeys, sheetKeys, notesFollow], WORD_KEYS),
  });
}

export async function mount(el: HTMLElement): Promise<void> {
  await core.ready();
  view = new pmView.EditorView(el, {
    state: makeState(toPM(BLANK)),
    nodeViews,
    attributes: { class: "jw-page jw-editor", spellcheck: "true", "aria-label": "Document" },
    dispatchTransaction(tr0) {
      const v = view!, tr = trackedCut(tr0, v.state);
      v.updateState(v.state.apply(tr));
      if (tr.docChanged) changed();
      if (v.state.doc.attrs.meta !== doc.meta.peek()) doc.meta.set(v.state.doc.attrs.meta); // also after undo/redo of a page setting
      if (v.state.doc.attrs.css !== doc.css.peek()) doc.css.set(v.state.doc.attrs.css);
      if (tr.docChanged) doc.heading.set(firstHeading(v.state.doc));
      if (tr.docChanged || tr.selectionSet) {
        const { from, to, empty } = v.state.selection;
        doc.selWords.set(empty ? 0 : textStats(v.state.doc, from, to).words);
      }
      doc.active.set(activeOf(v.state));
    },
    transformPastedHTML: fromOutside,
    clipboardTextSerializer: plainText,
    clipboardSerializer: toOutside,
    transformPasted: (slice, v) => v.dragging?.move ? slice : ownSheets(embedPasted(ownLook(slice, v.state)), v.state.doc),
    handleDOMEvents: {
      drop: (_v, e) => dropFiles(e as DragEvent),
      mousedown: (v, e) => tickBox(v, e as MouseEvent),
      paste: (_v, e) => pasteFiles(e as ClipboardEvent),
    },
  });
  doc.ready.set(true);
  afterLoad();
  setInterval(saveDraft, ORPHAN_MS / 3); // heartbeat: a live window's draft never looks orphaned
  comeBack().then(recover);
  follow();
}

// ── the window is loaded again (Ctrl+R, aio's reload after a code change): same document, same place ──

/** Kept by the browser for as long as this window lives. */
const SEAT = "writy:open";
const canvas = () => document.querySelector<HTMLElement>(".jw-canvas");

addEventListener("pagehide", () => {
  try {
    sessionStorage.setItem(SEAT, JSON.stringify({ path: doc.path.peek(), top: canvas()?.scrollTop ?? 0 }));
  } catch { /* no storage here: the window starts empty */ }
});

async function comeBack(): Promise<void> {
  try {
    const { path, top } = JSON.parse(sessionStorage.getItem(SEAT) ?? "{}");
    if (!path || !(await api.exists(path))) return;
    await open(path);
    if (doc.path.peek() === path) scrollBack(top);
  } catch { /* nothing to come back to */ }
}

/** Scroll the page to `top`, and hold it there while the pages are laid out (until then the page may be too short), unless the person moves. */
function scrollBack(top: number): void {
  const moves = ["wheel", "pointerdown", "keydown"];
  let left = 20;
  const stop = () => void (left = 0);
  moves.forEach((m) => addEventListener(m, stop, { once: true, capture: true }));
  const go = () => {
    const c = canvas();
    if (c && left > 0) c.scrollTop = top;
    if (left-- > 0) setTimeout(go, 50);
    else moves.forEach((m) => removeEventListener(m, stop, { capture: true }));
  };
  go();
}

let statsTimer: ReturnType<typeof setTimeout> | undefined;
function changed() {
  rev++;
  doc.dirty.set(true);
  clearTimeout(calcTimer);
  calcTimer = setTimeout(() => view && recompute(view.state.doc), 120);
  clearTimeout(statsTimer);
  statsTimer = setTimeout(stats, 250); // a full recount is O(document): wait for a pause in typing
  if (sourceOpen && !fromSource) {
    clearTimeout(srcTimer);
    srcTimer = setTimeout(syncSource, 250);
  }
  draftSoon();
}

function stats() {
  if (!view) return;
  const s = textStats(view.state.doc);
  doc.words.set(s.words);
  doc.chars.set(s.charsNoSpaces);
}

function activeOf(s: state.EditorState): Active {
  const { $from, from, to, empty } = s.selection;
  const marks: Record<string, boolean> = {};
  const set = empty ? (s.storedMarks ?? $from.marks()) : [];
  for (const [name, type] of Object.entries(schema.marks)) {
    // underline / strikethrough buttons light up for the plain marks only, not for tracked changes
    const hit = (m: M.Mark) => m.type === type && (name !== "ins" && name !== "del" || isPlain(m, type));
    let inRange = false;
    if (!empty) s.doc.nodesBetween(from, to, (n) => void (n.marks.some(hit) && (inRange = true)));
    marks[name] = empty ? set.some(hit) : inRange;
  }
  // a selection reports the look of its first character (not of the text just before it)
  const span = (empty ? set : (s.doc.nodeAt(from)?.marks ?? $from.marks())).filter((m) => m.type === schema.marks.span).reduce(
    (a, m) => ({ ...a, ...m.attrs.a }),
    {} as Record<string, string>,
  );
  const p = $from.parent;
  let block = p.type.name === "heading"
    ? `h${p.attrs.level}`
    : p.type.name === "code_block"
    ? "code"
    : /^(sub)?title$/.test(p.attrs.a?.class)
    ? p.attrs.a.class
    : "p";
  let list: Active["list"] = "";
  let table = false;
  for (let d = $from.depth; d > 0; d--) {
    const n = $from.node(d);
    if (!list && n.type.name === "bullet_list") list = n.attrs.task ? "task" : "bullet";
    if (!list && n.type.name === "ordered_list") list = "ordered";
    if (n.type.name === "blockquote" && block === "p") block = "quote";
    if (n.type.name === "table") table = true;
  }
  const node = s.selection instanceof state.NodeSelection ? s.selection.node.type.name : "";
  return {
    marks,
    pilcrow: formattingMarks(s),
    sel: !empty,
    block,
    align: p.attrs.a?.align ?? "",
    spacing: p.attrs.a?.spacing ?? "",
    list,
    table,
    font: span.font ?? "",
    size: span.size ?? "",
    color: span.color ?? "",
    bg: span.bg ?? "",
    node,
    undo: history.undoDepth(s) > 0,
    redo: history.redoDepth(s) > 0,
  };
}

// ── loading ──

function afterLoad() {
  if (!view) return;
  recompute(view.state.doc);
  stats();
  doc.dirty.set(false);
  dropDraft();
  doc.meta.set(view.state.doc.attrs.meta);
  doc.css.set(view.state.doc.attrs.css);
  doc.heading.set(firstHeading(view.state.doc));
  doc.active.set(activeOf(view.state));
  if (sourceOpen) syncSource();
}

export function load(x: X, atts: Att[], path: string, name: string, stale = false, stamp = ""): void {
  const next = makeState(toPM(x)); // first: a document that cannot be shown leaves the open one as it is
  setPending(null);
  gen++;
  openJob++;
  setAtts(atts);
  view?.updateState(next);
  doc.path.set(path);
  doc.name.set(name);
  doc.stale.set(stale);
  onDisk(path, stamp);
  afterLoad();
  sourcePane?.reset();
}

// ── the open file, changed by another program ──

const LOOK_MS = 1000, SETTLE_MS = 200;
/** The last changed version met: it is used only once it stays the same for SETTLE_MS (its writer is done). */
let met = "";
/** Saves under way, from the click to the last answer: the document must not be swapped under them. */
let saving = 0;

/** This document is now the version `stamp` of the file `path`. */
function onDisk(path: string, stamp: string) {
  disk = { path, stamp };
  met = "";
  doc.outside.set("");
}

/** Look at the open file again and again (a look is one `stat`), for as long as the window lives. */
async function follow() {
  const wait = await look().catch(() => LOOK_MS); // an unreachable disk: try again
  setTimeout(follow, wait);
}

/** One look: show the file's new version, or say that there is one. Returns when to look next. */
async function look(): Promise<number> {
  const d = disk;
  if (!d.path || d.path !== doc.path.peek() || saving) return LOOK_MS;
  const now = await api.stamp(d.path);
  if (d !== disk || saving || !now || now === d.stamp) return LOOK_MS;
  if (now !== met) return (met = now, SETTLE_MS);
  sourcePane?.flush();
  if (doc.dirty.peek()) doc.outside.set(broken === now ? "broken" : "changed");
  else if (broken !== now) await reload(now);
  return LOOK_MS;
}

/** The version that could not be read (no need to read it again). */
let broken = "";

/** Something half done in the page that a swap would drop: an open dialog, a cell or label being typed, an IME word. */
const midway = (): boolean => {
  const a = document.activeElement;
  return !!view?.composing || !!document.querySelector(".jw-modal-back > :not(.jw-settings)") ||
    (!!a && a !== view?.dom && !!view?.dom.contains(a) && a.matches("input, textarea, [contenteditable='plaintext-only']"));
};

/** Show the version `now` of the open file, at the same place on the page. `force`: the person gave up their own edits. */
async function reload(now: string, force = false): Promise<void> {
  const d = disk, at = rev;
  const text = await io.readText(d.path).catch((e) => {
    if (e instanceof TypeError) return ""; // not text (any more)
    throw e;
  });
  if (await api.stamp(d.path) !== now) return; // written again meanwhile: the next look sees it
  sourcePane?.flush();
  if (!view || d !== disk || rev !== at || saving || (!force && (doc.dirty.peek() || midway()))) return;
  let x: X, o: core.Opened;
  try {
    o = core.fileRead(text);
    if (!o.native || !/<\/html>\s*$/i.test(text)) throw new Error("not a whole Writy file");
    x = core.djotParse(o.src);
  } catch {
    broken = now;
    doc.outside.set("broken");
    return;
  }
  if (!force && fileHtml() === text) return onDisk(d.path, now); // only its date changed: keep the undo history
  const top = canvas()?.scrollTop ?? 0, caret = view.state.selection.from, job = openJob;
  load(x, o.atts, d.path, doc.name.peek(), o.stale, now);
  openJob = job; // the same document: a file being opened right now still comes next
  const s = view.state;
  view.dispatch(s.tr.setSelection(state.Selection.near(s.doc.resolve(Math.min(caret, s.doc.content.size)))));
  scrollBack(top);
  toast("Updated: the file was changed outside Writy.");
}

/** The bar's Reload: drop the edits made here and show the file. */
export async function takeOutside(): Promise<void> {
  try {
    const now = await api.stamp(disk.path);
    if (now) await reload(now, true);
  } catch (e) {
    toast(`Could not reload: ${friendly(e)}`, "error");
  }
}

/** The bar's Keep mine: the next save replaces the version the person was told about (a newer one is asked about again). */
export const keepMine = (): void => onDisk(disk.path, met || disk.stamp);

/** New document, blank or from template source (Djot). */
export async function newDoc(src = ""): Promise<void> {
  if (!(await confirmDiscard())) return;
  load(src ? core.djotParse(src) : BLANK, [], "", "Untitled");
  view?.focus();
}

async function confirmDiscard(): Promise<boolean> {
  settle();
  sourcePane?.flush();
  if (!doc.dirty.peek()) return true;
  const r = await choose("Writy", `Do you want to save the changes to "${doc.name.peek()}"?`, [
    { label: "Save", value: "save", primary: true },
    { label: "Don't Save", value: "discard" },
    { label: "Cancel", value: "cancel" },
  ]);
  if (r === "save") return (await save()) && await confirmDiscard(); // asks again about edits made while it was writing
  return r === "discard";
}

/** Window close with unsaved work. The desktop window shows no "Leave site?" box (Electron), so a bare veto made the
 *  close button do nothing: veto, ask Save / Don't Save / Cancel ourselves, then close for real. A browser tab asks itself. */
let leaving = false, asking = false;
export function beforeLeave(e: BeforeUnloadEvent): void {
  settle();
  sourcePane?.flush();
  if (leaving || !doc.dirty.peek()) return;
  e.preventDefault();
  if (!("__aioWindow" in globalThis) || asking) return;
  asking = true;
  confirmDiscard().catch(() => false).then((ok) => {
    asking = false;
    if (!ok) return;
    leaving = true;
    dropDraft();
    close();
  });
}

const dirOf = (p: string) => p.replace(/[\\/][^\\/]*$/, "");

/** Embed local images referenced by an imported document (into `atts`). */
async function embedLocal(x: X, dir: string, atts: Map<string, Att>): Promise<void> {
  const imgs: X[] = [];
  walk(x, (n) => {
    if (n.t === "image" && n.src && !/^(#|[a-z]+:)/i.test(n.src)) imgs.push(n);
  });
  for (const n of imgs) {
    try {
      const m = await io.readMedia(decodeURIComponent(n.src!), dir);
      n.src = addAtt(m.name, m.mime, m.b64, atts);
    } catch {
      /* keep the original link if the file is missing */
    }
  }
}

export async function open(path?: string): Promise<void> {
  if (!(await confirmDiscard())) return;
  const at = rev;
  const p = path ?? (await pick("open"));
  if (!p) return;
  const job = ++openJob;
  const stamp = await api.stamp(p).catch(() => "?"); // before reading: a change from here on is seen. "?" = reading says what is wrong
  if (!stamp) {
    const r = await choose("File not found", `“${baseName(p)}” was moved, renamed or deleted.\n${p}`, [
      { label: "Remove from recent", value: "forget" },
      { label: "OK", value: "ok", primary: true },
    ]);
    if (r === "forget") prefs.forget(p);
    return;
  }
  const keepName = baseName(p);
  try {
    await busy(`Opening ${keepName}…`, async (step) => {
      const reading = (done: number) => void step(`Reading ${keepName}…`, done);
      const text = () => io.readText(p, reading);
      const bytes = async () => {
        const b = await io.read(p, reading);
        await step(`Converting ${keepName}…`);
        return b;
      };
      let x: X;
      let atts: Att[] = [];
      let savePath = p; // "" = imported: the original is never overwritten
      let stale = false;
      const embed = async (x: X) => {
        const m = new Map(atts.map((a) => [a.name, a]));
        await embedLocal(x, dirOf(p), m);
        atts = [...m.values()];
      };
      switch ((p.match(/\.([^./\\]+)$/)?.[1] ?? "").toLowerCase()) {
        case "html":
        case "htm": {
          const s = await text();
          const o = core.fileRead(s);
          if (o.native) {
            x = core.djotParse(o.src);
            atts = o.atts;
            stale = o.stale;
            if (o.stale) toast("The source was edited outside Writy — showing the source version.");
          } else {
            const r = core.htmlImport(s);
            x = r.doc;
            atts = r.atts;
            await embed(x);
            savePath = "";
          }
          break;
        }
        case "dj":
        case "djot":
          x = core.djotParse(await text());
          await embed(x);
          savePath = "";
          break;
        case "md":
        case "markdown":
          x = core.mdImport(await text());
          await embed(x);
          savePath = "";
          break;
        case "csv":
        case "tsv": {
          const rows = parseTable((await text()).replace(/\r\n?/g, "\n").replace(/\n+$/, ""));
          const w = rows.reduce((m, r) => Math.max(m, r.length), 1);
          const id = sheetIdOf(baseName(p).replace(/\.[^.]+$/, ""));
          x = { t: "doc", c: [{ t: "raw", format: "sheet", a: { id }, s: core.gridFormat(rows.map((r) => [...r, ...Array(w - r.length).fill("")]), 1) }] };
          savePath = "";
          break;
        }
        case "xlsx":
        case "xlsm":
        case "xls":
        case "ods":
        case "fods":
        case "numbers": {
          await step("Reading the workbook with LibreOffice…");
          const book = await api.bookSheets(p);
          const ids = new Map<string, string>();
          for (const { name } of book) {
            let id = sheetIdOf(name);
            while ([...ids.values()].some((x) => x.toLowerCase() === id.toLowerCase())) id += "_";
            ids.set(name, id);
          }
          // one heading + sheet per workbook sheet; formulas follow the new sheet names
          x = {
            t: "doc",
            c: book.flatMap(({ name, csv }) => {
              const rows = parseTable(csv.replace(/\r\n?/g, "\n").replace(/\n+$/, "")).map((r) => r.map((v) => fromCalc(v, ids)));
              const w = rows.reduce((m, r) => Math.max(m, r.length), 1);
              const grid = core.gridFormat(rows.map((r) => [...r, ...Array(w - r.length).fill("")]), 1);
              const sheet: X = { t: "raw", format: "sheet", a: { id: ids.get(name)! }, s: grid };
              return book.length > 1 ? [{ t: "heading", level: 2, c: [str(name)] } as X, sheet] : [sheet];
            }),
          };
          savePath = "";
          break;
        }
        case "txt":
          x = { t: "doc", c: (await text()).split(/\r?\n\s*\r?\n/).map((b) => para([str(b.replace(/\r?\n/g, " "))])) };
          savePath = "";
          break;
        case "docx": {
          const r = core.docxImport(await bytes());
          [x, atts] = [r.doc, r.atts];
          savePath = "";
          break;
        }
        case "odt": {
          const r = core.odtImport(await bytes());
          [x, atts] = [r.doc, r.atts];
          savePath = "";
          break;
        }
        case "pdf": {
          await step(`Reading ${keepName}…`);
          const { xml, images } = await io.pdfXml(p);
          const r = core.pdfImport(xml, images);
          [x, atts] = [r.doc, r.atts];
          savePath = "";
          break;
        }
        default: {
          await step("Converting with LibreOffice…");
          const r = core.docxImport(await io.toDocx(p));
          [x, atts] = [r.doc, r.atts];
          savePath = "";
        }
      }
      await step(`Laying out ${keepName}…`);
      sourcePane?.flush();
      if (rev !== at && !(await confirmDiscard())) return; // edited while this file was being read
      if (job !== openJob) return; // another document was opened meanwhile
      load(x, atts, savePath, savePath ? keepName : keepName.replace(/\.[^.]+$/, ".html"), stale, savePath && stamp);
      if (!savePath) {
        doc.dirty.set(true);
        toast(`Imported ${keepName} — Save to create a Writy .html file.`);
      }
      prefs.addRecent(p, keepName, Date.now());
    });
  } catch (e) {
    toast(`Could not open “${baseName(p)}”: ${friendly(e)}`, "error");
  }
}

const baseName = (p: string) => p.replace(/^.*[\\/]/, "");

/** OS / tool errors → a sentence a person can act on. */
export function friendly(e: unknown): string {
  const m = (e as Error)?.message ?? String(e);
  if (/permission denied|os error 13|EACCES/i.test(m)) return "Writy isn't allowed to access this file or folder. Check its permissions.";
  if (/no space left|os error 28|ENOSPC/i.test(m)) return "the disk is full.";
  if (/read-only file system|os error 30|EROFS/i.test(m)) return "this location is read-only. Use Save as to pick another folder.";
  if (/no such file|os error 2\b|ENOENT/i.test(m)) return "the file or its folder no longer exists.";
  if (/stream did not contain valid UTF-8|invalid utf-8|not valid for encoding utf-8/i.test(m)) {
    return "the file isn't readable text (wrong format or damaged).";
  }
  return m;
}

// ── saving / export ──

export function currentX(): X {
  return fromPM(view!.state.doc);
}

/** The exact .html that Save writes now (for the browser preview). */
export const fileHtml = (): string => {
  const x = currentX();
  return core.fileBuild(x, usedAtts(x));
};

let saves: Promise<unknown> = Promise.resolve();
let waiting: { p: Promise<boolean>; g: number } | null = null;
let choosing = false;
/** Save (as). Writes run one after another; plain saves still waiting for their turn share one write. */
export async function save(as = false): Promise<boolean> {
  saving++;
  try {
    return await saveNow(as);
  } finally {
    saving--;
  }
}

async function saveNow(as: boolean): Promise<boolean> {
  if (!view) return false;
  const g = gen;
  let to = "";
  if (as || !doc.path.peek()) {
    if (choosing) return false; // already asking where
    choosing = true;
    try {
      to = (await chooseTarget(doc.name.peek().replace(/\.[^.]+$/, "") + ".html", ["html", "htm"])) ?? "";
    } catch (e) {
      toast(`Could not save: ${friendly(e)}`, "error");
    } finally {
      choosing = false;
    }
    if (!to) return false;
  } else if (waiting?.g === g) return await waiting.p;
  const w = saves.then(() => {
    if (waiting?.p === p) waiting = null;
    return write(to, g);
  });
  saves = w.catch(() => {});
  const p: Promise<boolean> = w.then((r) => r ?? newerOnDisk(g)); // asks after its turn: the answer may save again
  if (!to) waiting = { p, g };
  return await p;
}

let question: Promise<boolean> | null = null;
/** Save met a version of the file that this document does not have: never replace it without asking (once, also when Ctrl+S is held). */
const newerOnDisk = (g: number): Promise<boolean> => question ??= askNewer(g).finally(() => (question = null));

async function askNewer(g: number): Promise<boolean> {
  if (g !== gen) return false;
  if (!doc.dirty.peek() && doc.outside.peek() !== "broken") return false; // nothing of ours to save: the next look shows the new version
  const r = await choose("File changed outside Writy", `Another program changed “${doc.name.peek()}” after you opened it. Saving now replaces that version.`, [
    { label: "Replace it", value: "mine" },
    { label: "Save as…", value: "as", primary: true },
    { label: "Cancel", value: "no" },
  ]);
  if (g !== gen || (r !== "mine" && r !== "as")) return false;
  if (r === "as") return await save(true);
  onDisk(disk.path, ""); // no version to expect
  return await save();
}

/** Write the document loaded as `g` (never another one opened in the meantime) to `to`, or to its own file. null = that file
 *  was changed outside, nothing written. */
async function write(to: string, g: number): Promise<boolean | null> {
  const path = to || doc.path.peek();
  if (g !== gen || !path) return false;
  try {
    let at = 0;
    const r = await busy(`Saving ${baseName(path)}…`, async () => {
      if (g !== gen) return false;
      settle();
      sourcePane?.flush();
      const x = currentX();
      at = rev;
      return await io.write(path, core.fileBuild(x, usedAtts(x)), to ? "" : stampFor(path));
    });
    if (!r) return r;
    if (g !== gen) return (prefs.addRecent(r.path, r.name, Date.now()), true); // written, but another document is open now
    doc.path.set(r.path);
    doc.name.set(r.name);
    onDisk(r.path, r.stamp);
    if (rev === at) (doc.dirty.set(false), dropDraft()); // edits made while writing stay unsaved (and drafted)
    doc.stale.set(false);
    prefs.addRecent(r.path, r.name, Date.now());
    toast(`Saved ${r.name}`);
    return true;
  } catch (e) {
    toast(`Could not save: ${friendly(e)}`, "error");
    return false;
  }
}

/** The native dialog; a desktop without one says so instead of failing silently. */
async function pick(kind: "open" | "folder"): Promise<string | null> {
  try {
    return await prefs.pick(kind);
  } catch (e) {
    toast(`Could not show the file dialog: ${friendly(e)}`, "error");
    return null;
  }
}

/** Folder dialog + file name (aio has no native save-as dialog yet). Folder, then file name; the right extension is added when the name has none of the accepted ones. */
async function chooseTarget(suggest: string, exts: string[]): Promise<string | null> {
  const dir = await pick("folder");
  if (!dir) return null;
  const typed = (await ask(`Save in ${dir} as:`, suggest))?.trim().replace(/[\\/]/g, "-");
  if (!typed) return null;
  const name = withExt(typed, exts);
  const path = `${dir}/${name}`;
  if (await api.exists(path)) {
    const ok = await choose("Confirm Save As", `${name} already exists. Do you want to replace it?`, [
      { label: "Replace", value: "yes", primary: true },
      { label: "Cancel", value: "no" },
    ]);
    if (ok !== "yes") return null;
  }
  return path;
}

export async function exportAs(kind: "dj" | "md" | "docx" | "odt", to?: string): Promise<void> {
  if (!view) return;
  settle();
  sourcePane?.flush();
  const x = currentX();
  const path = to ?? (await chooseTarget(doc.name.peek().replace(/\.[^.]+$/, `.${kind}`), kind === "md" ? ["md", "markdown"] : [kind]));
  if (!path) return;
  if (kind === "docx" || kind === "odt") {
    try {
      const r = await busy(kind === "odt" ? "Converting with LibreOffice…" : "Exporting…", () => io.exportTo(core.docxExport(x, usedAtts(x)), path, kind));
      toast(`Exported ${r.name}`);
    } catch (e) {
      toast(`Export failed: ${(e as Error).message}`, "error");
    }
    return;
  }
  const text = kind === "dj" ? core.djotWrite(x) : core.mdExport(x);
  try {
    await io.write(path, text);
  } catch (e) {
    return toast(`Export failed: ${friendly(e)}`, "error");
  }
  if (usedAtts(x).length) toast(`Exported text only — pictures stay in the .html file.`);
  else toast(`Exported ${path.replace(/^.*[\\/]/, "")}`);
}

/** One sheet as a .csv file (the values shown, not the formulas), for Excel / Calc / other tools. */
export async function saveCsv(sheet: string, rows: string[][], to?: string): Promise<void> {
  const path = to ?? (await chooseTarget(`${sheet}.csv`, ["csv"]));
  if (!path) return;
  try {
    await io.write(path, toCsv(rows));
    toast(`Saved ${path.replace(/^.*[\\/]/, "")}`);
  } catch (e) {
    toast(`Could not save: ${friendly(e)}`, "error");
  }
}

/** Print / Save as PDF: renders the exact saved-file view in a hidden frame. */
/**
 * Fill .jw-print with the document exactly as the saved file renders it (its own CSS, @page size, margins,
 * header/footer). The app's print stylesheet hides everything else. Runs on `beforeprint` too, because in the
 * desktop shell Ctrl+P is handled by the main process and never reaches the page.
 */
export function preparePrint(): void {
  if (!view) return;
  settle();
  const x = currentX();
  const file = defuse(new DOMParser().parseFromString(core.fileBuild(x, usedAtts(x)), "text/html"));
  let host = document.querySelector<HTMLElement>(".jw-print");
  if (!host) {
    host = document.createElement("div");
    host.className = "jw-print";
    document.body.append(host);
  }
  const css = [...file.head.querySelectorAll("style")].map((st) => Object.assign(document.importNode(st, true), { media: "print" })); // never restyle the editor on screen
  host.replaceChildren(...css, ...[...file.body.querySelectorAll("main.jw-page")].map((n) => document.importNode(n, true)));
}

export function print(): void {
  preparePrint();
  const ipc = (globalThis as { __aioIPC?: { print?: () => void } }).__aioIPC;
  if (ipc?.print) ipc.print(); // Electron: window.print() is a no-op on Linux, aio prints from the main process
  else globalThis.print();
}

// ── source view ──

/** The open source pane: `flush` applies typing still waiting for its pause, `reset` shows the new document. */
let sourcePane: { flush: () => void; reset: () => void } | null = null;
export const onSourcePane = (p: typeof sourcePane): void => void (sourcePane = p);

export function setSourceOpen(open: boolean): void {
  sourceOpen = open;
  if (open) syncSource();
}

/** The page's last edits, now (the source pane gets the cursor). */
export function syncSourceNow(): void {
  if (srcTimer === undefined) return;
  clearTimeout(srcTimer);
  syncSource();
}

function syncSource() {
  srcTimer = undefined;
  if (view) doc.source.set(core.djotWrite(currentX()));
}

/** Source text edited by the user → replace the document (undoable). */
export function applySource(text: string): string | null {
  if (!view) return null;
  try {
    const next = toPM(core.djotParse(text));
    fromSource = true;
    const tr = view.state.tr.replaceWith(0, view.state.doc.content.size, next.content).setDocAttribute("meta", next.attrs.meta).setDocAttribute(
      "css",
      next.attrs.css,
    );
    view.dispatch(tr);
    return null;
  } catch (e) {
    return (e as Error).message;
  } finally {
    fromSource = false;
  }
}

// ── page setup (the `=meta` block) ──

export function metaGet(): Record<string, string> {
  const m: Record<string, string> = {};
  for (const l of String(view?.state.doc.attrs.meta ?? "").split("\n")) {
    const i = l.indexOf(":");
    if (i > 0) m[l.slice(0, i).trim().toLowerCase()] = l.slice(i + 1).trim();
  }
  return m;
}

export function metaSet(patch: Record<string, string>): void {
  if (!view) return;
  const m = { ...metaGet(), ...patch };
  const text = Object.entries(m).filter(([, v]) => v !== "").map(([k, v]) => `${k}: ${v}`).join("\n");
  view.dispatch(view.state.tr.setDocAttribute("meta", text ? text + "\n" : ""));
}

/** A click on a checklist box (left of the item's text) ticks / unticks it. */
function tickBox(v: V.EditorView, e: MouseEvent): boolean {
  const li = (e.target as Element).closest?.("li.task");
  if (!li || e.button !== 0 || e.clientX >= li.getBoundingClientRect().left) return false;
  const pos = v.posAtDOM(li, 0);
  const $p = v.state.doc.resolve(pos);
  for (let d = $p.depth; d > 0; d--) {
    const n = $p.node(d);
    if (n.type === schema.nodes.list_item && n.attrs.checked !== null) {
      e.preventDefault();
      v.dispatch(v.state.tr.setNodeMarkup($p.before(d), null, { ...n.attrs, checked: !n.attrs.checked }));
      return true;
    }
  }
  return false;
}

function firstHeading(d: M.Node): string {
  for (let i = 0; i < d.childCount; i++) if (d.child(i).type.name === "heading" || d.child(i).attrs.a?.class === "title") return d.child(i).textContent;
  return "";
}

/** How the SAVED FILE shows in a browser: pages (default, not written) or one web page. Not the editor view (prefs.layout). */
/** The `{title}` of headers/footers and the window: meta title, else the first heading (same rule as the saved file). */
export const docTitle = (m: Record<string, string> = metaGet()): string => m.title || doc.heading.peek() || "Untitled";
export const fileDisplay = (): "pages" | "web" => /^display:\s*web\s*$/m.test(doc.meta.value) ? "web" : "pages";
export const setFileDisplay = (d: "pages" | "web"): void => metaSet({ display: d === "web" ? "web" : "" });

// ── media ──

export async function insertMediaFromPath(path: string): Promise<void> {
  if (!view) return;
  const m = await io.readMedia(path);
  const src = addAtt(m.name, m.mime, m.b64);
  view.dispatch(view.state.tr.replaceSelectionWith(schema.nodes.image.create({ src, alt: m.name.replace(/\.[^.]+$/, "") })).scrollIntoView());
  view.focus();
}

function insertFiles(list: File[], at?: number): boolean {
  const media = list.filter((f) => /^(image|video|audio)\//.test(f.type));
  if (!media.length || !view) return false;
  const g = gen;
  (async () => {
    for (const f of media) {
      const b64 = await b64Of(f);
      if (g !== gen || !view) return; // another document is open now
      const node = schema.nodes.image.create({ src: addAtt(f.name, f.type, b64), alt: f.name.replace(/\.[^.]+$/, "") });
      const s = view.state;
      view.dispatch(at !== undefined ? s.tr.insert(Math.min(at, s.doc.content.size), node) : s.tr.replaceSelectionWith(node));
    }
  })().catch((e) => toast(`Could not insert the file: ${friendly(e)}`, "error"));
  return true;
}

/** Pasted pictures with data: URLs become attachments (the file stays self-contained). */
function embedPasted(slice: M.Slice): M.Slice {
  const map = (f: M.Fragment): M.Fragment => {
    const kids: M.Node[] = [];
    f.forEach((n) => {
      const m = /^data:([^;,]+);base64,(.*)$/s.exec(n.type === schema.nodes.image ? n.attrs.src : "");
      if (m) kids.push(n.type.create({ ...n.attrs, src: addAtt(`pasted.${m[1].split("/")[1] ?? "bin"}`, m[1], m[2]) }, n.content, n.marks));
      else kids.push(n.copy(map(n.content)));
    });
    return pmModel.Fragment.fromArray(kids);
  };
  return new pmModel.Slice(map(slice.content), slice.openStart, slice.openEnd);
}

/** Paragraphs pasted into an empty one keep their look, the first too (it would only give its text). */
const ownLook = (slice: M.Slice, st: S.EditorState): M.Slice =>
  slice.openStart === 1 && slice.content.childCount > 1 && !st.selection.$from.parent.content.size &&
    Object.keys(slice.content.firstChild!.attrs.a ?? {}).length
    ? new pmModel.Slice(slice.content, 0, slice.openEnd)
    : slice;

/** A pasted copy of a sheet gets a name of its own; what was copied along with it (formulas, charts, live values) means the copy. */
function ownSheets(slice: M.Slice, into: M.Node): M.Slice {
  const taken = new Set<string>(), names: [from: string, to: string][] = [];
  into.descendants((n) => void (n.type === schema.nodes.sheet && taken.add(n.attrs.id.toLowerCase())));
  slice.content.descendants((n) => {
    if (n.type !== schema.nodes.sheet || !taken.has(n.attrs.id.toLowerCase())) return;
    const base = n.attrs.id.replace(/_\d+$/, "");
    let i = 2;
    while (taken.has(`${base}_${i}`.toLowerCase())) i++;
    taken.add(`${base}_${i}`.toLowerCase());
    names.push([n.attrs.id, `${base}_${i}`]);
  });
  if (!names.length) return slice;
  const say = (f: string) => names.reduce((s, [from, to]) => renameRefs(s, from, to), f);
  const map = (f: M.Fragment): M.Fragment => {
    const kids: M.Node[] = [];
    f.forEach((n) => {
      const a = n.attrs;
      const attrs = n.type === schema.nodes.sheet
        ? { ...a, id: names.find(([from]) => from === a.id)?.[1] ?? a.id, rows: a.rows.map((r: string[]) => r.map(say)) }
        : n.type === schema.nodes.chart && a.data
        ? { ...a, data: say(`=${a.data}`).slice(1) }
        : n.type === schema.nodes.calc && a.ref
        ? { ...a, ref: say(`=${a.ref}`).slice(1) }
        : null;
      kids.push(attrs ? n.type.create(attrs, n.content, n.marks) : n.isText ? n : n.copy(map(n.content)));
    });
    return pmModel.Fragment.fromArray(kids);
  };
  return new pmModel.Slice(map(slice.content), slice.openStart, slice.openEnd);
}

function dropFiles(e: DragEvent): boolean {
  const list = [...(e.dataTransfer?.files ?? [])];
  if (!list.length || !view) return false;
  e.preventDefault();
  const pos = view.posAtCoords({ left: e.clientX, top: e.clientY })?.pos;
  return insertFiles(list, pos);
}

function pasteFiles(e: ClipboardEvent): boolean {
  const list = [...(e.clipboardData?.files ?? [])];
  // cells and text come with a picture of themselves (Excel, Word): what can be read wins
  if (!list.length || hasText(e.clipboardData!.getData("text/html"))) return false;
  e.preventDefault();
  return insertFiles(list);
}

export { getAtt };

// Debug/automation handle (E2E tests, devtools): window.jw
(globalThis as Record<string, unknown>).jw = {
  load: (src: string) => load(core.djotParse(src), [], "", "Test.html"),
  source: () => core.djotWrite(currentX()),
  /** Replace the document as the source pane does (tests). */
  setSource: (text: string) => applySource(text),
  html: () => core.fileBuild(currentX(), allAtts()),
  view: () => view,
  /** Where Save writes ("" = it asks) (tests). */
  path: () => doc.path.peek(),
  /** Cell selection from the a-th to the b-th table cell, in document order (tests). */
  selectCells: (a: number, b: number) => {
    if (!view) return;
    const cells: number[] = [];
    view.state.doc.descendants((n, pos) => (/cell/.test(n.type.spec.tableRole ?? "") && cells.push(pos), true));
    view.dispatch(view.state.tr.setSelection(tables.CellSelection.create(view.state.doc, cells[a], cells[b])));
  },
  preparePrint: () => preparePrint(),
  /** Insert a picture/video/audio file from disk, as Insert ▸ Picture would after the file dialog (tests). */
  insertFile: (path: string) => insertMediaFromPath(path),
  /** Put the caret right after the first occurrence of `text` (tests). */
  caretAfter: (text: string) => {
    const ok = (globalThis as unknown as { jw: { select: (t: string) => boolean } }).jw.select(text);
    if (ok && view) view.dispatch(view.state.tr.setSelection(state.TextSelection.create(view.state.doc, view.state.selection.to)));
    return ok;
  },
  /** Select the first occurrence of `text` (tests). */
  select: (text: string) => {
    if (!view) return false;
    let at = -1;
    view.state.doc.descendants((n, pos) => {
      if (at < 0 && n.isText) {
        const i = n.text!.indexOf(text);
        if (i >= 0) at = pos + i;
      }
      return at < 0;
    });
    if (at < 0) return false;
    view.dispatch(view.state.tr.setSelection(state.TextSelection.create(view.state.doc, at, at + text.length)));
    view.focus();
    return true;
  },
  fileHtml,
  saveTo: (path: string) => (doc.path.set(path), save()),
  open: (path: string) => (doc.dirty.set(false), open(path)),
  exportTo: (path: string, kind: "dj" | "md" | "docx" | "odt") => exportAs(kind, path),
};
