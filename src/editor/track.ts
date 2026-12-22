// Track changes: while on, typing is marked {+ins+}{by=… at=…} and deleting marks {-del-} instead of removing.
import { signal } from "aio/air";
import { state } from "../vendor/pm.js";
import type { model as M, state as S, view as V } from "../vendor/pm.js";
import { schema } from "./schema.ts";

const K = schema.marks;
const on = signal(false); // a signal, so the ribbon and status bar redraw when it flips
let author = "";

export const tracking = (): boolean => on.value;
export function setTracking(v: boolean, by: string): void {
  author = by;
  on.set(v);
}

const by = () => author || "author";
const stamp = () => {
  const a: Record<string, string> = { by: by(), at: new Date().toLocaleDateString("sv-SE") }; // local yyyy-mm-dd
  return a;
};

/** Nothing but the author's own tracked insertions (or nothing inline at all) between from and to. */
function ownInsert(d: M.Node, from: number, to: number): boolean {
  let own = true;
  d.nodesBetween(from, to, (n) => void (n.isInline && !n.marks.some((m) => m.type === K.ins && m.attrs.a?.by === by()) && (own = false)));
  return own;
}

/** Mark from–to deleted; text that cannot carry marks (a code block's) really goes. */
function strike(tr: S.Transaction, from: number, to: number) {
  const plain: [number, number][] = [];
  tr.doc.nodesBetween(from, to, (n, pos, parent) => {
    if (n.isInline && !parent!.type.allowsMarkType(K.del)) plain.push([Math.max(pos, from), Math.min(pos + n.nodeSize, to)]);
  });
  tr.addMark(from, to, K.del.create({ a: stamp() }));
  for (const [a, b] of plain.reverse()) tr.delete(a, b);
}

function markDeleted(v: V.EditorView, ranges: { from: number; to: number }[], cursor: number) {
  const tr = v.state.tr;
  for (const r of ranges) {
    const from = tr.mapping.map(r.from), to = tr.mapping.map(r.to);
    if (ownInsert(tr.doc, from, to)) tr.delete(from, to); // deleting your own tracked insert really deletes
    else strike(tr, from, to);
  }
  tr.setSelection(state.Selection.near(tr.doc.resolve(tr.mapping.map(cursor))));
  v.dispatch(tr);
}

/** Replace from–to by `text`, tracked: the old text struck, the new one after it as an insertion. Returns the length of both. */
export function trackReplace(tr: S.Transaction, from: number, to: number, text: string, marks: readonly M.Mark[]): number {
  if (text) {
    const own = marks.filter((m) => !isTracked(m));
    tr.insert(to, schema.text(text, K.ins.create({ a: stamp() }).addToSet(own)));
  }
  strike(tr, from, to);
  return to - from + text.length;
}
const isTracked = (m: M.Mark): boolean => (m.type === K.ins || m.type === K.del) && !!m.attrs.a?.by;

/** How much Backspace (-1) or Delete (1) takes at the caret: a character — never half an emoji — or, with Ctrl, a word. */
function reach($p: M.ResolvedPos, dir: 1 | -1, word: boolean): number {
  const n = $p.parent.inlineContent ? (dir < 0 ? $p.nodeBefore : $p.nodeAfter) : null;
  if (!n?.isText) return n?.nodeSize ?? 0;
  const parts = [...new Intl.Segmenter(undefined, { granularity: word ? "word" : "grapheme" }).segment(n.text!)].map((x) => x.segment);
  if (dir < 0) parts.reverse();
  // a word goes together with the spaces the caret meets first
  return word && /^\s+$/.test(parts[0]) ? parts[0].length + (parts[1]?.length ?? 0) : parts[0].length;
}

/** Mark everything new between from and to (typed by an input method, or pasted) as inserted. */
function markInserted(tr: S.Transaction, from: number, to: number) {
  tr.doc.nodesBetween(from, to, (n, pos) => {
    if (n.isInline) { for (const m of n.marks.filter(isTracked)) tr.removeMark(Math.max(from, pos), Math.min(to, pos + n.nodeSize), m); }
  });
  tr.addMark(from, to, K.ins.create({ a: stamp() }));
}

/** An input method or a dead key at work: where its text starts and ends (null = none). */
type Composing = { from: number; to: number } | null;
const key = new state.PluginKey<Composing>("track");

export const trackPlugin = new state.Plugin<Composing>({
  key,
  state: {
    init: () => null,
    apply: (tr, c) => {
      const set = tr.getMeta(key) as Composing | undefined;
      return set !== undefined ? set : c && { from: tr.mapping.map(c.from, -1), to: tr.mapping.map(c.to, 1) };
    },
  },
  props: {
    handleTextInput(v, from, to, text) {
      if (key.getState(v.state)) return false; // marked as a whole when the word is done
      if (!on.peek()) {
        // beside a tracked change: what is typed now is not part of it
        const marks = v.state.storedMarks ?? v.state.doc.resolve(from).marks();
        if (marks.some(isTracked)) v.dispatch(v.state.tr.setStoredMarks(marks.filter((m) => !isTracked(m))));
        return false;
      }
      const tr = v.state.tr;
      let at = from;
      if (to > from) {
        strike(tr, from, to);
        at = tr.mapping.map(to);
      }
      tr.insertText(text, at);
      markInserted(tr, at, at + text.length);
      tr.setSelection(state.TextSelection.create(tr.doc, at + text.length));
      v.dispatch(tr);
      return true;
    },
    handleKeyDown(v, e) {
      if (!on.peek() || (e.key !== "Backspace" && e.key !== "Delete")) return false;
      const { from, to, empty, ranges, $from } = v.state.selection;
      const back = e.key === "Backspace";
      if (!empty) return markDeleted(v, ranges.map((r) => ({ from: r.$from.pos, to: r.$to.pos })), back ? from : to), true;
      const len = reach($from, back ? -1 : 1, e.ctrlKey || e.metaKey || e.altKey);
      if (len) return markDeleted(v, [back ? { from: from - len, to: from } : { from, to: from + len }], back ? from - len : from + len), true;
      return $from.parent.content.size > 0; // never join two texts while tracking; an empty paragraph may go
    },
    /** Pasted text is an insertion, and what it replaces stays, struck. */
    handlePaste(v, _e, slice) {
      if (!on.peek() || v.state.selection.$from.parent.type.spec.code) return false;
      const { from, to } = v.state.selection;
      const tr = v.state.tr;
      if (to > from) strike(tr, from, to);
      const at = tr.mapping.map(to), before = tr.doc.content.size;
      tr.replaceRange(at, at, slice);
      const end = at + tr.doc.content.size - before;
      markInserted(tr, at, end);
      v.dispatch(tr.setSelection(state.Selection.near(tr.doc.resolve(end), -1)).scrollIntoView().setMeta("paste", true));
      return true;
    },
    handleDOMEvents: {
      compositionstart(v) {
        if (!on.peek()) return false;
        const { from, to } = v.state.selection;
        const tr = v.state.tr;
        if (to > from) strike(tr, from, to);
        const at = tr.mapping.map(to);
        v.dispatch(tr.setSelection(state.TextSelection.near(tr.doc.resolve(at))).setMeta(key, { from: at, to: at }));
        return false;
      },
      compositionend(v) {
        setTimeout(() => { // the editor reads the finished word a moment later
          const c = v.isDestroyed ? null : key.getState(v.state);
          if (!c) return;
          const tr = v.state.tr.setMeta(key, null);
          if (c.to > c.from) markInserted(tr, c.from, c.to);
          v.dispatch(tr);
        }, 60);
        return false;
      },
    },
  },
});

/** Cut while tracking: the text is on the clipboard and stays here, struck. */
export function trackedCut(tr: S.Transaction, st: S.EditorState): S.Transaction {
  if (!on.peek() || tr.getMeta("uiEvent") !== "cut") return tr;
  const out = st.tr;
  const { ranges, to } = st.selection;
  for (const r of ranges) {
    const [a, b] = [out.mapping.map(r.$from.pos), out.mapping.map(r.$to.pos)];
    if (ownInsert(out.doc, a, b)) out.delete(a, b);
    else strike(out, a, b);
  }
  return out.setSelection(state.Selection.near(out.doc.resolve(out.mapping.map(to))));
}
