// Plugins, keymaps and Word-style autoformat (smart quotes, "1. " lists, "# " headings …).
import { commands, dropcursor, gapcursor, history, inputrules, keymap, schemaList, state, tables } from "../vendor/pm.js";
import type { model as M, state as S, view as V } from "../vendor/pm.js";
import { domAttrs, schema } from "./schema.ts";
import { ask } from "../ui/dialog.ts";

const { wrappingInputRule, textblockTypeInputRule, InputRule, smartQuotes, ellipsis, emDash } = inputrules;
const N = schema.nodes;
const Mk = schema.marks;

/** "**bold**" / "*italic*" / "`code`" typed → marks (like Word autoformat); only the delimiters go, what is between them stays as it is. */
function markRule(re: RegExp, mark: typeof Mk.strong) {
  return new InputRule(re, (st, m, start, end) => {
    const d = (m[0].length - m[1].length) / 2, close = start + d + m[1].length;
    const tr = st.tr.delete(close, end).delete(start, start + d);
    return tr.addMark(start, start + m[1].length, mark.create()).removeStoredMark(mark);
  }, { inCodeMark: false });
}

/** A typed web address becomes a link when the space after it is typed (Word); trailing punctuation stays text. */
const autolink = new InputRule(/(?:^|[\s(])((?:https?:\/\/|www\.)[^\s]*[^\s.,;:!?)\]'"])([.,;:!?)\]'"]*)(\s)$/, (st, m, _start, end) => {
  const from = end - m[2].length - m[1].length, to = from + m[1].length;
  if (st.doc.resolve(from).parent.type.spec.code || st.doc.rangeHasMark(from, to, Mk.link)) return null;
  const href = m[1].startsWith("www.") ? `https://${m[1]}` : m[1];
  return st.tr.addMark(from, to, Mk.link.create({ href })).insertText(m[3], end).removeStoredMark(Mk.link);
});

/** "[ ] " / "[x] " at the start of a paragraph → a checklist item. */
const taskRule = new InputRule(/^\s*\[( |x)\]\s$/, (st, m, start, end) => {
  const tr = st.tr.delete(start, end);
  const range = tr.doc.resolve(start).blockRange();
  if (!range?.parent.canReplaceWith(range.startIndex, range.endIndex, N.bullet_list)) return null;
  tr.wrap(range, [{ type: N.bullet_list, attrs: { task: true } }, { type: N.list_item, attrs: { checked: m[1] === "x" } }]);
  const before = tr.doc.resolve(range.start).nodeBefore;
  return before?.type === N.bullet_list && before.attrs.task ? tr.join(range.start) : tr;
});

export function rules() {
  return inputrules.inputRules({
    rules: [
      ...smartQuotes,
      ellipsis,
      emDash,
      new InputRule(/--$/, "–"),
      new InputRule(/\(c\)$/, "©"),
      new InputRule(/->$/, "→"),
      wrappingInputRule(/^\s*>\s$/, N.blockquote),
      wrappingInputRule(/^(\d+)\.\s$/, N.ordered_list, (m) => ({ start: +m[1] }), (m, n) => n.childCount + n.attrs.start === +m[1]),
      wrappingInputRule(/^\s*([-+*])\s$/, N.bullet_list),
      taskRule,
      textblockTypeInputRule(/^```([\w+#.-]*)\s$/, N.code_block, (m) => ({ lang: m[1] ?? "" })), // ```js + space
      textblockTypeInputRule(/^(#{1,6})\s$/, N.heading, (m) => ({ level: m[1].length })),
      markRule(/\*\*([^*]+)\*\*$/, Mk.strong),
      markRule(/(?<!\*)\*([^*\s][^*]*)\*$/, Mk.em),
      markRule(/`([^`]+)`$/, Mk.code),
      autolink,
    ],
  });
}

const { toggleMark, setBlockType, chainCommands, exitCode, joinUp, joinDown, baseKeymap } = commands;
const { wrapInList, liftListItem, sinkListItem } = schemaList;

export type Cmd = S.Command;

/**
 * Put block `node` at the selection. After a page break, a line or a contents list the caret goes on behind it (typing would
 * replace a block that is selected); there is always a paragraph to go on in.
 */
export function placeBlock(tr: S.Transaction, node: M.Node): S.Transaction {
  tr.replaceSelectionWith(node);
  if (!node.isBlock || !(node.isAtom || node.isLeaf)) return tr;
  let at = -1;
  tr.doc.descendants((n, pos) => (at < 0 && n === node && (at = pos), at < 0)); // persistent nodes: the same one is in the new document
  if (at < 0) return tr;
  const end = at + node.nodeSize, next = tr.doc.resolve(end).nodeAfter;
  if (!next || next.isAtom || next.isLeaf) tr.insert(end, N.paragraph.create());
  return GOES_ON.has(node.type) ? tr.setSelection(state.Selection.near(tr.doc.resolve(end))) : tr.setSelection(state.NodeSelection.create(tr.doc, at));
}
const GOES_ON = new Set([N.page_break, N.horizontal_rule, N.toc]);

/** Enter in an empty list item ends the list (Word behaviour). */
const exitEmptyItem: Cmd = (st, dispatch) => {
  const { $from, empty } = st.selection;
  if (!empty || $from.parent.content.size || $from.depth < 2 || $from.node(-1).type !== N.list_item) return false;
  return liftListItem(N.list_item)(st, dispatch);
};

/** Enter after "```js" on its own line → a JavaScript code block (like Markdown). */
const fenceOnEnter: Cmd = (st, dispatch) => {
  const { $from, empty } = st.selection;
  const m = /^```([\w+#.-]*)$/.exec($from.parent.textContent);
  if (!empty || !m || $from.parent.type !== N.paragraph || $from.parentOffset !== $from.parent.content.size) return false;
  if (dispatch) {
    const tr = st.tr.delete($from.start(), $from.end());
    dispatch(tr.setBlockType($from.start(), $from.start(), N.code_block, { lang: m[1] }).scrollIntoView());
  }
  return true;
};

const inCode = (st: S.EditorState) => st.selection.$from.parent.type === N.code_block;

/** Enter in code keeps the line's indentation; a third Enter on blank lines at the end leaves the block. */
const codeEnter: Cmd = (st, dispatch) => {
  if (!inCode(st)) return false;
  const { $from } = st.selection;
  const before = $from.parent.textBetween(0, $from.parentOffset);
  const atEnd = $from.parentOffset === $from.parent.content.size;
  const blank = /\n[ \t]*\n[ \t]*$/.exec(before); // two blank (or indent-only) lines
  if (atEnd && st.selection.empty && blank) {
    if (dispatch) {
      const end = $from.end();
      const tr = st.tr.delete(end - blank[0].length, end);
      const after = tr.mapping.map($from.after());
      tr.insert(after, N.paragraph.create());
      dispatch(tr.setSelection(state.TextSelection.create(tr.doc, after + 1)).scrollIntoView());
    }
    return true;
  }
  const indent = /^[ \t]*/.exec(before.slice(before.lastIndexOf("\n") + 1))![0];
  dispatch?.(st.tr.insertText("\n" + indent).scrollIntoView());
  return true;
};

/** Tab / Shift+Tab in code: indent / outdent the selected lines by two spaces. */
const codeIndent = (out: boolean): Cmd => (st, dispatch) => {
  if (!inCode(st)) return false;
  const { $from, $to } = st.selection;
  const start = $from.start(), text = $from.parent.textContent;
  if (!out && st.selection.empty) return (dispatch?.(st.tr.insertText("  ")), true);
  const tr = st.tr;
  let i = text.lastIndexOf("\n", $from.parentOffset - 1) + 1;
  const lines: number[] = [];
  while (i <= $to.parentOffset && i <= text.length) {
    lines.push(i);
    const n = text.indexOf("\n", i);
    if (n < 0) break;
    i = n + 1;
  }
  for (const l of lines.reverse()) {
    if (!out) tr.insertText("  ", start + l);
    else {
      const sp = /^ {1,2}|^\t/.exec(text.slice(l))?.[0].length ?? 0;
      if (sp) tr.delete(start + l, start + l + sp);
    }
  }
  if (tr.docChanged) dispatch?.(tr);
  return true;
};

/** Every node in the selection; a cell selection is one range per cell. `from` / `to` = the node's part inside the selection. */
export function eachSelected(st: S.EditorState, f: (n: M.Node, pos: number, from: number, to: number) => boolean | void): void {
  for (const { $from, $to } of st.selection.ranges) {
    st.doc.nodesBetween($from.pos, $to.pos, (n, pos) => f(n, pos, Math.max(pos, $from.pos), Math.min(pos + n.nodeSize, $to.pos)));
  }
}

/** Set (or clear) a Djot attribute on every textblock in the selection. */
export const setBlockAttr = (key: string, value: string): Cmd => (st, dispatch) => {
  const tr = st.tr;
  eachSelected(st, (n, pos) => {
    if (!n.isTextblock || !("a" in n.attrs)) return true;
    const a: Record<string, string> = { ...n.attrs.a };
    if (value) a[key] = value;
    else delete a[key];
    tr.setNodeMarkup(pos, null, { ...n.attrs, a });
    return false;
  });
  dispatch?.(tr);
  return true;
};

/** Paragraph indent in 12.7 mm (½ inch) steps, like Word; lists use sink/lift instead. */
const STEP = 12.7;
export const paraIndent = (dir: 1 | -1): Cmd => (st, dispatch) => {
  const { from, to, $from } = st.selection;
  for (let d = $from.depth; d > 0; d--) {
    if ($from.node(d).type === N.list_item || $from.node(d).type === N.table_cell || $from.node(d).type === N.table_header) return false;
  }
  const tr = st.tr;
  let any = false;
  st.doc.nodesBetween(from, to, (n, pos) => {
    if (!n.isTextblock || !("a" in n.attrs) || n.type === N.code_block) return true;
    const now = parseFloat(n.attrs.a?.indent ?? "0") || 0;
    const next = Math.max(0, Math.round((now + dir * STEP) * 10) / 10);
    if (next === now) return false;
    const a: Record<string, string> = { ...n.attrs.a };
    if (next) a.indent = `${next}mm`;
    else delete a.indent;
    tr.setNodeMarkup(pos, null, { ...n.attrs, a });
    any = true;
    return false;
  });
  if (!any) return dir < 0 ? false : true; // never let Tab leave the document
  dispatch?.(tr);
  return true;
};

/** Tick / untick the checklist item with the caret. */
export const toggleTask: Cmd = (st, dispatch) => {
  const { $from } = st.selection;
  for (let d = $from.depth; d > 0; d--) {
    const n = $from.node(d);
    if (n.type === N.list_item && n.attrs.checked !== null) {
      dispatch?.(st.tr.setNodeMarkup($from.before(d), null, { ...n.attrs, checked: !n.attrs.checked }));
      return true;
    }
  }
  return false;
};

/** What a new paragraph takes over from the one before it: its look, not its name or class. */
const carried = (n: M.Node): Record<string, string> =>
  Object.fromEntries(Object.entries((n.attrs.a ?? {}) as Record<string, string>).filter(([k]) => k !== "id" && k !== "class"));
/** Marks typing goes on with after Enter: how the text looks — no link, comment, code or tracked change. */
const look = (m: M.Mark): boolean => m.type !== Mk.link && m.type !== Mk.code && !m.attrs.a?.comment && !m.attrs.a?.by;

/** Enter: the next paragraph looks like this one (Word); after a heading comes normal text. */
const newParagraph: Cmd = (st, dispatch) => {
  const { $from, $to } = st.selection;
  const same = $from.parent.type === N.paragraph;
  const marks = same && $from.parentOffset ? (st.storedMarks ?? $to.marks()).filter(look) : null;
  return commands.splitBlockAs((n, atEnd) => (atEnd && n.type === N.paragraph ? { type: N.paragraph, attrs: { a: carried(n) } } : null))(
    st,
    dispatch && ((tr) => dispatch(marks ? tr.ensureMarks(marks) : tr)),
  );
};

/** Enter in a list: the next item, not ticked yet. */
const newItem: Cmd = (st, dispatch) => {
  const { $from } = st.selection;
  const item = $from.depth > 1 ? $from.node(-1) : null;
  const attrs = item?.type === N.list_item && item.attrs.checked !== null ? { checked: false } : undefined;
  return schemaList.splitListItemKeepMarks(N.list_item, attrs)(st, dispatch);
};

/** Backspace right after a table, Delete right before one: the caret goes into it (twice would have emptied the table). */
const intoTable = (dir: 1 | -1): Cmd => (st, dispatch) => {
  const { $from, empty } = st.selection;
  if (!empty || !$from.parent.isTextblock || $from.parentOffset !== (dir < 0 ? 0 : $from.parent.content.size) || !$from.depth) return false;
  const at = dir < 0 ? $from.before() : $from.after(), $at = st.doc.resolve(at);
  if ((dir < 0 ? $at.nodeBefore : $at.nodeAfter)?.type !== N.table) return false;
  dispatch?.(st.tr.setSelection(state.TextSelection.near($at, dir)).scrollIntoView());
  return true;
};

/** Backspace / Delete on a selection that ends inside a table (or starts in one): its cells are emptied, the table stays whole. */
const acrossTable: Cmd = (st, dispatch) => {
  const { $from, $to, empty } = st.selection;
  if (empty || !(st.selection instanceof state.TextSelection)) return false;
  const shared = $from.sharedDepth($to.pos);
  const cut = ($p: M.ResolvedPos) => {
    for (let d = shared + 1; d <= $p.depth; d++) if ($p.node(d).type === N.table) return { from: $p.before(d), to: $p.after(d) };
    return null;
  };
  const a = cut($from), b = cut($to);
  if (!a && !b) return false;
  if (!dispatch) return true;
  const tr = st.tr;
  const clear = (from: number, to: number) => {
    const at: [number, number][] = [];
    st.doc.nodesBetween(from, to, (n, pos) => void (n.isTextblock && at.push([Math.max(from, pos + 1), Math.min(to, pos + n.nodeSize - 1)])));
    for (const [x, y] of at.reverse()) if (y > x) tr.delete(x, y);
  };
  if (b) clear(b.from, $to.pos);
  const start = a ? a.to : $from.pos, end = b ? state.Selection.near(st.doc.resolve(b.from), -1).to : $to.pos;
  if (end > start) tr.delete(start, end);
  if (a) clear($from.pos, a.to);
  dispatch(tr.setSelection(state.TextSelection.near(tr.doc.resolve($from.pos))).scrollIntoView());
  return true;
};

const hardBreak: Cmd = chainCommands(exitCode, (st, dispatch) => {
  dispatch?.(st.tr.replaceSelectionWith(N.hard_break.create()).scrollIntoView());
  return true;
});

/** A plain (not tracked) instance of `ins` / `del` — underline / strikethrough. */
export const isPlain = (m: M.Mark, type: M.MarkType): boolean => m.type === type && !m.attrs.a?.by;

/** Underline / strikethrough on or off, never touching tracked insertions and deletions of the same mark type. */
export const togglePlain = (type: M.MarkType): Cmd => (st, dispatch) => {
  const { empty, ranges, $from } = st.selection;
  if (empty) {
    const cur = (st.storedMarks ?? $from.marks()).find((m) => isPlain(m, type));
    dispatch?.(cur ? st.tr.removeStoredMark(cur) : st.tr.addStoredMark(type.create()));
    return true;
  }
  let all = true;
  eachSelected(st, (n) => void (n.isText && !n.marks.some((m) => isPlain(m, type)) && (all = false)));
  const tr = st.tr;
  if (!all) ranges.forEach((r) => tr.addMark(r.$from.pos, r.$to.pos, type.create()));
  else {
    eachSelected(st, (n, _pos, from, to) => {
      if (n.isText) { for (const m of n.marks.filter((m) => isPlain(m, type))) tr.removeMark(from, to, m); }
    });
  }
  dispatch?.(tr.scrollIntoView());
  return true;
};

/** Tab in a table's last cell adds a row and moves into it (Word). */
const tabNewRow: Cmd = (st, dispatch, view) => {
  if (!tables.isInTable(st) || tables.goToNextCell(1)(st)) return false;
  if (!dispatch || !view) return true;
  tables.addRowAfter(st, dispatch);
  tables.goToNextCell(1)(view.state, view.dispatch);
  return true;
};

/** Backspace at the very start of a list item: the bullet goes, the text stays (Word); a second Backspace joins upward. */
const unbullet: Cmd = (st, dispatch) => {
  const { $from, empty } = st.selection;
  if (!empty || $from.parentOffset > 0 || $from.depth < 2) return false;
  const item = $from.node(-1);
  if (item.type !== N.list_item || $from.index(-1) !== 0) return false;
  return liftListItem(N.list_item)(st, dispatch);
};

export function keys(extra: Record<string, Cmd> = {}) {
  const mac = typeof navigator !== "undefined" && /Mac/.test(navigator.platform);
  const k: Record<string, Cmd> = {
    "Mod-z": chainCommands(inputrules.undoInputRule, history.undo), // first only what autoformat did
    "Shift-Mod-z": history.redo,
    "Mod-y": history.redo,
    "Mod-b": toggleMark(Mk.strong),
    "Mod-i": toggleMark(Mk.em),
    "Mod-u": togglePlain(Mk.ins),
    "Mod-`": toggleMark(Mk.code),
    "Mod-l": setBlockAttr("align", ""),
    "Mod-e": setBlockAttr("align", "center"),
    "Mod-r": setBlockAttr("align", "right"), // the desktop window may keep Ctrl+R for itself
    "Mod-j": setBlockAttr("align", "justify"),
    "Mod-Shift-Enter": toggleTask,
    "Shift-Mod-e": () => true, // Ctrl+Shift+E = track changes (global shortcut), never inline code
    "Mod-.": toggleMark(Mk.sup),
    "Mod-,": toggleMark(Mk.sub),
    "Mod-Shift-x": togglePlain(Mk.del),
    "Mod-Shift-h": toggleMark(Mk.mark),
    "Alt-ArrowUp": joinUp,
    "Alt-ArrowDown": joinDown,
    "Shift-Enter": hardBreak,
    "Mod-Enter": (st, dispatch) => (dispatch?.(placeBlock(st.tr, N.page_break.create()).scrollIntoView()), true),
    "Mod-Shift-8": wrapInList(N.bullet_list),
    "Mod-Shift-7": wrapInList(N.ordered_list),
    "Mod-Alt-0": setBlockType(N.paragraph),
    Enter: chainCommands(
      codeEnter,
      fenceOnEnter,
      exitEmptyItem,
      newItem,
      commands.newlineInCode,
      commands.createParagraphNear,
      commands.liftEmptyBlock,
      newParagraph,
    ),
    Backspace: chainCommands(acrossTable, unbullet, intoTable(-1)),
    Delete: chainCommands(acrossTable, intoTable(1)),
    Tab: chainCommands(codeIndent(false), tables.goToNextCell(1), tabNewRow, sinkListItem(N.list_item), paraIndent(1), () => true), // Tab never leaves the page
    "Shift-Tab": chainCommands(codeIndent(true), tables.goToNextCell(-1), liftListItem(N.list_item), paraIndent(-1), () => true),
    ...extra,
  };
  for (let i = 1; i <= 6; i++) k[`Mod-Alt-${i}`] = setBlockType(N.heading, { level: i });
  if (mac) k["Ctrl-Enter"] = hardBreak;
  return [keymap.keymap(k), keymap.keymap(baseKeymap)];
}

/** The resizable table view, plus the table's style class (Table ▸ Style: banded rows, no borders …) and caption. */
class StyledTable extends tables.TableView {
  private cap = document.createElement("caption");
  constructor(node: M.Node, cellMinWidth: number, private view?: V.EditorView) {
    super(node, cellMinWidth);
    this.cap.contentEditable = "false";
    this.cap.title = "Double-click to edit the caption";
    this.cap.ondblclick = () => void this.editCaption();
    this.look(node);
  }
  override ignoreMutation(r: V.ViewMutationRecord): boolean {
    return super.ignoreMutation(r) || this.cap.contains(r.target) || (r.type === "childList" && r.target === this.table); // the caption is ours
  }
  private async editCaption() {
    const v = this.view;
    const t = await ask("Table caption", String(this.node.attrs.caption ?? ""));
    if (t === null || !v) return;
    let at = -1;
    v.state.doc.descendants((n, pos) => (at < 0 && n === this.node && v.nodeDOM(pos) === this.dom && (at = pos), at < 0));
    if (at >= 0) v.dispatch(v.state.tr.setNodeAttribute(at, "caption", t.trim()));
  }
  override update(node: M.Node): boolean {
    if (!super.update(node)) return false;
    this.look(node);
    return true;
  }
  private look(node: M.Node) {
    this.table.className = domAttrs(node.attrs.a).class ?? ""; // the class only: the view owns the table's inline width
    this.cap.textContent = String(node.attrs.caption ?? "");
    if (!this.cap.textContent) this.cap.remove();
    else if (this.cap.parentNode !== this.table) this.colgroup.after(this.cap); // column resizing wants the colgroup first
    // `{width=60%}` and `widths="30%,70%"`: what the file asks for (as in the saved file); columns resized here (px) win
    if (!this.table.style.width && node.attrs.a?.width) this.table.style.width = String(node.attrs.a.width);
    const ws = String(node.attrs.a?.widths ?? "").split(",").map((w) => w.trim());
    [...this.colgroup.children].forEach((c, i) => {
      const col = c as HTMLElement;
      if (!col.style.width && /%$/.test(ws[i] ?? "")) col.style.width = ws[i];
    });
  }
}

export function plugins(extra: S.Plugin[] = [], extraKeys: Record<string, Cmd> = {}): S.Plugin[] {
  return [
    ...extra, // first: track changes must see Backspace / Delete before the keymaps delete for real
    rules(),
    ...keys(extraKeys),
    history.history(),
    dropcursor.dropCursor({ color: "#1a5fb4", width: 2 }),
    gapcursor.gapCursor(),
    tables.columnResizing({ View: StyledTable, defaultCellMinWidth: 0 }), // unsized columns: no 100px floor that pushes wide tables off the page
    tables.tableEditing(),
  ];
}

export { state };
