// Formatting marks (Word's ¶ button): · for spaces, → for tabs, ↵ for line breaks, ¶ at the end of each paragraph. Editor only;
// decorations are built only while the marks are shown.
import { state, view as pmView } from "../vendor/pm.js";
import type { model as M, state as S } from "../vendor/pm.js";

const key = new state.PluginKey<pmView.DecorationSet | null>("marks");

const widget = (ch: string, cls: string) => () => Object.assign(document.createElement("span"), { className: `jw-fm ${cls}`, textContent: ch });

/** The marks of the blocks between from and to. */
function marksIn(doc: M.Node, from = 0, to = doc.content.size): pmView.Decoration[] {
  const out: pmView.Decoration[] = [];
  doc.nodesBetween(from, to, (n, pos) => {
    if (n.type.spec.code) return false; // code keeps its own whitespace look
    if (n.isText) {
      for (const m of n.text!.matchAll(/[ \t ]/g)) {
        const at = pos + m.index!;
        out.push(pmView.Decoration.inline(at, at + 1, { class: m[0] === "\t" ? "jw-fm-tab" : "jw-fm-sp" }));
      }
    } else if (n.type.name === "hard_break") out.push(pmView.Decoration.widget(pos, widget("↵", "br"), { side: -1 }));
    else if (n.isTextblock) out.push(pmView.Decoration.widget(pos + n.nodeSize - 1, widget("¶", "para"), { side: 1, ignoreSelection: true }));
    return true;
  });
  return out;
}

/** After an edit: only the paragraphs it touched are looked at again (a long document has 100,000 spaces). */
function update(set: pmView.DecorationSet, tr: S.Transaction): pmView.DecorationSet {
  let from = Infinity, to = -1;
  tr.mapping.maps.forEach((m, i) =>
    m.forEach((_a, _b, a, b) => {
      const rest = tr.mapping.slice(i + 1);
      (from = Math.min(from, rest.map(a, -1))), (to = Math.max(to, rest.map(b, 1)));
    })
  );
  const next = set.map(tr.mapping, tr.doc);
  if (to < 0) return next;
  const $a = tr.doc.resolve(from), $b = tr.doc.resolve(to);
  const [a, b] = [$a.depth ? $a.before(1) : from, $b.depth ? $b.after(1) : to];
  return next.remove(next.find(a, b)).add(tr.doc, marksIn(tr.doc, a, b));
}

export const marksPlugin = new state.Plugin<pmView.DecorationSet | null>({
  key,
  state: {
    init: () => null,
    apply(tr, cur, _old, st) {
      const on = tr.getMeta(key);
      if (on !== undefined) return on ? pmView.DecorationSet.create(st.doc, marksIn(st.doc)) : null;
      return cur && tr.docChanged ? update(cur, tr) : cur;
    },
  },
  props: { decorations: (st) => key.getState(st) ?? null },
});

/** Show or hide the formatting marks. */
export const setFormattingMarks = (v: pmView.EditorView, on: boolean): void => v.dispatch(v.state.tr.setMeta(key, on));
export const formattingMarks = (st: state.EditorState): boolean => !!key.getState(st);
