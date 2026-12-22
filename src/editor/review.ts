// Reviewing pane model: comments + tracked changes as ranges (pure), and per-item actions.
import { state } from "../vendor/pm.js";
import type { model as M, state as S, view as V } from "../vendor/pm.js";
import { schema } from "./schema.ts";

export type Note = { kind: "comment" | "ins" | "del"; from: number; to: number; text: string; quote: string; by: string; at: string; mark: M.Mark };

const K = schema.marks;

/** What a mark means for the review, if anything. */
const kindOf = (m: M.Mark): Note["kind"] | null =>
  m.type === K.span
    ? (m.attrs.a?.comment ? "comment" : null)
    : (m.type === K.ins || m.type === K.del) && m.attrs.a?.by !== undefined
    ? m.type.name as "ins"
    : null;

/** All comments and tracked changes in document order. Neighbouring text with the same mark is one note; a comment also goes on in the next paragraph. */
export function notes(d: M.Node): Note[] {
  const out: Note[] = [];
  let open: { n: Note; end: number }[] = []; // notes on the text just before
  let last = 0; // where that text ended
  d.descendants((n, pos) => {
    if (!n.isInline) return true;
    const next: typeof open = [];
    for (const m of n.marks) {
      const kind = kindOf(m);
      if (!kind) continue;
      const cur = open.find((o) => o.n.mark.eq(m) && (o.end === pos || (kind === "comment" && o.end === last)));
      const end = pos + n.nodeSize;
      if (cur) {
        cur.n.to = cur.end = end;
        next.push(cur);
        continue;
      }
      const a = m.attrs.a as Record<string, string>;
      const note: Note = { kind, from: pos, to: end, text: kind === "comment" ? a.comment : "", quote: "", by: a.by ?? "", at: a.at ?? "", mark: m };
      out.push(note);
      next.push({ n: note, end });
    }
    open = next;
    last = pos + n.nodeSize;
    return false;
  });
  for (const n of out) n.quote = d.textBetween(n.from, n.to, " ", "￼");
  return out.sort((a, b) => a.from - b.from);
}

/** Delete `ranges` of text (in document order); a paragraph that loses all its text that way goes too, unless it is the only one there. */
export function dropText(tr: S.Transaction, ranges: [number, number][]): void {
  const gone = new Map<number, number>(); // paragraph → deleted size
  for (const [a, b] of ranges) {
    const $a = tr.doc.resolve(a);
    if ($a.depth) gone.set($a.before(), (gone.get($a.before()) ?? 0) + b - a);
  }
  const whole = [...gone].filter(([pos, size]) => {
    const n = tr.doc.nodeAt(pos)!, $p = tr.doc.resolve(pos);
    return n.type === schema.nodes.paragraph && n.content.size === size && $p.parent.canReplace($p.index(), $p.index() + 1);
  }).map(([pos]) => pos);
  const from = tr.steps.length;
  const at = (p: number, side: 1 | -1) => tr.mapping.slice(from).map(p, side);
  for (const [a, b] of ranges) tr.delete(at(a, 1), at(b, -1));
  for (const pos of whole) {
    const p = at(pos, 1), n = tr.doc.nodeAt(p), $p = tr.doc.resolve(p);
    if (n && !n.content.size && $p.parent.canReplace($p.index(), $p.index() + 1)) tr.delete(p, p + n.nodeSize);
  }
}

/** The next item after `pos` (dir 1) or the previous one before it (dir -1), wrapping around. */
export function neighbor(list: Note[], pos: number, dir: 1 | -1): Note | undefined {
  if (!list.length) return undefined;
  return dir > 0 ? list.find((n) => n.from > pos) ?? list[0] : [...list].reverse().find((n) => n.from < pos) ?? list.at(-1);
}

export function jump(v: V.EditorView, n: Note): void {
  v.dispatch(v.state.tr.setSelection(state.TextSelection.create(v.state.doc, n.from, n.to)).scrollIntoView());
  v.focus();
}

/** Resolve a comment, or accept/reject one tracked change. */
export function settle(v: V.EditorView, n: Note, accept: boolean): void {
  const tr = v.state.tr;
  if (n.kind === "comment" || (n.kind === "ins") === accept) tr.removeMark(n.from, n.to, n.mark);
  else dropText(tr, [[n.from, n.to]]);
  v.dispatch(tr);
}
