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

/** Length of the character before (-1) or after (1) the caret: never half an emoji. */
function charLen($p: M.ResolvedPos, dir: 1 | -1): number {
  const n = $p.parent.inlineContent ? (dir < 0 ? $p.nodeBefore : $p.nodeAfter) : null;
  return n?.isText ? [...new Intl.Segmenter().segment(n.text!)].at(dir < 0 ? -1 : 0)!.segment.length : n?.nodeSize ?? 0;
}

export const trackPlugin = new state.Plugin({
  props: {
    handleTextInput(v, from, to, text) {
      if (!on.peek()) return false;
      const tr = v.state.tr;
      let at = from;
      if (to > from) {
        strike(tr, from, to);
        at = tr.mapping.map(to);
      }
      tr.insertText(text, at);
      for (const m of tr.doc.nodeAt(at)?.marks ?? []) if (m.type === K.ins && m.attrs.a?.by !== undefined) tr.removeMark(at, at + text.length, m); // not part of another's insertion
      tr.addMark(at, at + text.length, K.ins.create({ a: stamp() }));
      tr.removeMark(at, at + text.length, K.del);
      tr.setSelection(state.TextSelection.create(tr.doc, at + text.length));
      v.dispatch(tr);
      return true;
    },
    handleKeyDown(v, e) {
      if (!on.peek() || (e.key !== "Backspace" && e.key !== "Delete")) return false;
      const { from, to, empty, ranges, $from } = v.state.selection;
      const back = e.key === "Backspace";
      if (!empty) return markDeleted(v, ranges.map((r) => ({ from: r.$from.pos, to: r.$to.pos })), back ? from : to), true;
      const len = charLen($from, back ? -1 : 1);
      if (len) return markDeleted(v, [back ? { from: from - len, to: from } : { from, to: from + len }], back ? from - len : from + len), true;
      return true; // never join blocks while tracking
    },
  },
});
