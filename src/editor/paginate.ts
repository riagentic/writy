// Print-layout pagination: the editor is one flow, so blocks that would cross a page edge get an extra top margin
// (a node decoration) that moves them onto the next sheet; a paragraph breaks between its lines, a long table between
// rows. View-only — never touches the document or the file.
import { state, view as pmView } from "../vendor/pm.js";
import type { model as M } from "../vendor/pm.js";

/** Page box in CSS px: sheet height, gap between sheets, top/bottom margin. */
export type Box = { page: number; gap: number; top: number; bottom: number };

const key = new state.PluginKey<pmView.DecorationSet>("pages");
/** Containers we look inside, so a long list or quote can break between its items. */
const OPEN = new Set(["bullet_list", "ordered_list", "list_item", "blockquote", "div", "dl", "dd", "footnote"]);
/** Overlays that take no room in the flow. */
const SKIP = new Set(["shape"]);

let relayout = () => {};
/** Who re-paginates after a document change (the page view registers itself). */
export const onRelayout = (f: () => void): void => void (relayout = f);

export const pagesPlugin = new state.Plugin<pmView.DecorationSet>({
  key,
  view: () => {
    relayout(); // another document was loaded: its pages are not laid out yet, also when it is as tall as the last one
    return { update: (v, prev) => void (prev.doc !== v.state.doc && relayout()) };
  },
  state: {
    init: () => pmView.DecorationSet.empty,
    apply: (tr, set) => tr.getMeta(key) ?? set.map(tr.mapping, tr.doc),
  },
  props: { decorations: (st) => key.getState(st) },
});

/**
 * Where a block whose natural top is `y` (px from the top of the first sheet) and height `h` should start.
 * Pure: moves it to the next sheet's content top when it would cross the bottom margin (unless it already starts a
 * page or is taller than a page), or out of a top margin it fell into; `force` = right after a page break.
 */
export function place(y: number, h: number, b: Box, force = false): number {
  const step = b.page + b.gap;
  const k = Math.max(0, Math.floor(y / step));
  const inPage = y - k * step;
  const head = k * step + b.top;
  const next = (k + 1) * step + b.top;
  if (inPage < b.top - 0.5) return head;
  const atHead = inPage <= b.top + 1;
  if (force) return atHead ? y : next;
  if (atHead || inPage + h <= b.page - b.bottom + 0.5 || h > b.page - b.top - b.bottom) return y;
  return next;
}

/** Lines of a paragraph that stay together at a page edge (the print rules say the same: orphans and widows 2). */
const TOGETHER = 2;

/**
 * Where a text of height `h` starts and which of its lines start a new sheet, each after a gap. `lines` = the tops of its
 * lines from its own top (the first is 0); `whole` = text that only breaks when it is taller than a page (code). Pure.
 */
export function flow(y: number, h: number, lines: number[], b: Box, whole = false, force = false): { y: number; cuts: { line: number; gap: number }[] } {
  const room = b.page - b.top - b.bottom;
  if (lines.length < 2 * TOGETHER || (whole && h <= room)) return { y: place(y, h, b, force), cuts: [] };
  const step = b.page + b.gap;
  const first = place(y, lines[TOGETHER], b, force); // its first lines must fit
  const cuts: { line: number; gap: number }[] = [];
  let top = first, from = 0; // where line 0 would be if everything before were on this sheet; the sheet's first line
  for (;;) {
    const sheet = Math.floor((top + lines[from]) / step + 1e-6);
    const end = sheet * step + b.page - b.bottom + 0.5;
    if (top + h <= end) return { y: first, cuts };
    let i = from + 1;
    while (i < lines.length && top + (lines[i + 1] ?? h) <= end) i++; // line i is the first that does not fit
    i = Math.min(i, lines.length - TOGETHER);
    if (i < from + TOGETHER) {
      if (!from && !cuts.length) {
        const next = place(y, room, b, force); // too few lines would stay: all of it on the next sheet
        if (next > first + 0.5) {
          const rest = flow(next, h, lines, b, whole);
          return { y: next, cuts: rest.cuts };
        }
      }
      return { y: first, cuts };
    }
    const gap = (sheet + 1) * step + b.top - top - lines[i];
    cuts.push({ line: i, gap });
    top += gap;
    from = i;
  }
}

/** Number of sheets needed for content ending at `end` px. */
export const sheetsFor = (end: number, b: Box): number => Math.max(1, Math.floor(Math.max(0, end - 0.5) / (b.page + b.gap)) + 1);

type Cell = { th: boolean; colspan: number; rowspan: number };

/**
 * Where a table may move to the next sheet: before the rows in `at`. Never inside the header rows (`head`, repeated on
 * each sheet), before the first body row (the header never stands alone) or across a row-spanning cell. `lead` = the
 * row that ends the part that must start together with the table. `cols` = the table's width in columns.
 */
export function tableBreaks(rows: Cell[][]): { head: number; lead: number; at: number[]; cols: number } {
  let head = 0;
  while (head < rows.length && rows[head].length && rows[head].every((c) => c.th)) head++;
  const at: number[] = [];
  let cover = 0; // last row a rowspan so far reaches into
  rows.forEach((r, i) => {
    if (i > head && i > cover) at.push(i);
    for (const c of r) cover = Math.max(cover, i + c.rowspan - 1);
  });
  return { head, lead: Math.min(head, rows.length - 1), at, cols: Math.max(1, ...rows.map((r) => r.reduce((n, c) => n + c.colspan, 0))) };
}

/** A row the table may break before: the table's width in columns and its header rows (repeated after the break). */
type Break = { cols: number; head: number[] };
/** A table taller than a sheet starts with this row: only up to its end must fit. */
type Lead = { table: HTMLElement; row: Node | null };
type Unit = { pos: number; node: M.Node; dom: Node | null; force: boolean; brk?: Break; lead?: Lead };
/** prosemirror-view's internal view tree: one desc per rendered node, in document order (stable across 1.x). */
type Desc = { node: M.Node | null; dom: Node; children: Desc[] };
type Kid = { node: M.Node; pos: number; dom: Node | null; kids: () => Kid[] };

/**
 * The blocks to place, with their DOM; a table also gives its rows, so a long one can break between them. Walks the
 * view tree once in step with the document: linear. (`view.nodeDOM` per block re-scans siblings each time —
 * quadratic, ~1 s per keystroke on a 300-page document.)
 */
function units(v: pmView.EditorView): Unit[] {
  const out: Unit[] = [];
  let force = false;
  const take = (k: Kid) => {
    const n = k.node;
    if (SKIP.has(n.type.name)) return;
    if (OPEN.has(n.type.name) && n.childCount && n.attrs.class !== "figure") return k.kids().forEach(take);
    const unit: Unit = { pos: k.pos, node: n, dom: k.dom, force };
    out.push(unit);
    force = n.type.name === "page_break";
    if (n.type.name !== "table" || !(k.dom instanceof HTMLElement)) return;
    const rows = k.kids();
    const cells = rows.map((r) => {
      const o: Cell[] = [];
      r.node.forEach((c) => o.push({ th: c.type.name === "table_header", colspan: c.attrs.colspan ?? 1, rowspan: c.attrs.rowspan ?? 1 }));
      return o;
    });
    const t = tableBreaks(cells);
    unit.lead = { table: k.dom, row: rows[t.lead]?.dom ?? null };
    const brk: Break = { cols: t.cols, head: rows.slice(0, t.head).map((r) => r.pos) };
    for (const i of t.at) out.push({ pos: rows[i].pos, node: rows[i].node, dom: rows[i].dom, force: false, brk });
  };
  const tree = (v as unknown as { docView?: Desc }).docView;
  if (tree?.children) {
    const kids = (d: Desc, base: number): Kid[] => {
      const o: Kid[] = [];
      let pos = base;
      for (const c of d.children) {
        if (!c.node) continue; // widgets take no document space
        const at = pos;
        o.push({ node: c.node, pos: at, dom: c.dom, kids: () => kids(c, at + 1) });
        pos += c.node.nodeSize;
      }
      return o;
    };
    kids(tree, 0).forEach(take);
  } else {
    const kids = (n: M.Node, base: number): Kid[] => {
      const o: Kid[] = [];
      n.forEach((c, off) => o.push({ node: c, pos: base + off, dom: v.nodeDOM(base + off), kids: () => kids(c, base + off + 1) }));
      return o;
    };
    kids(v.state.doc, 0).forEach(take);
  }
  return out;
}

/**
 * A pushed block's decoration: the margin-top it was given (m) and the move that margin really produced (d). A pushed
 * table row cannot take a margin: it gets a gap row of m − hh px and copies of the header rows (hh px tall) before it.
 */
type Spec = { m: number; d: number; hh: number; hd?: string };

/** One line of a text: its top from the text's own top, and where it starts in the DOM. */
type Line = { top: number; at: () => { node: Node; offset: number } };

/** The lines of a rendered text, by the places of its letters and pictures (a floating picture is not a line). */
function linesOf(el: HTMLElement, ratio: number): Line[] {
  const box = el.getBoundingClientRect();
  type Bit = { top: number; bottom: number; at: Line["at"] };
  const bits: Bit[] = [];
  const walk = document.createTreeWalker(el, NodeFilter.SHOW_TEXT | NodeFilter.SHOW_ELEMENT, (n) => {
    if (n instanceof HTMLElement && (n.matches(".jw-fm, .jw-pg-l") || getComputedStyle(n).float !== "none")) return NodeFilter.FILTER_REJECT;
    return n.nodeType === Node.TEXT_NODE || (n as Element).matches("img, video, math, [contenteditable=false]")
      ? NodeFilter.FILTER_ACCEPT
      : NodeFilter.FILTER_SKIP;
  });
  const r = document.createRange();
  for (let n = walk.nextNode(); n; n = walk.nextNode()) {
    const node = n;
    if (node instanceof Element) {
      const b = node.getBoundingClientRect(), up = node.parentNode!;
      if (b.height) bits.push({ top: b.top, bottom: b.bottom, at: () => ({ node: up, offset: [...up.childNodes].indexOf(node as ChildNode) }) });
      continue;
    }
    r.selectNodeContents(node);
    for (const b of r.getClientRects()) {
      if (!b.width && !b.height) continue;
      const mid = (b.top + b.bottom) / 2;
      bits.push({
        top: b.top,
        bottom: b.bottom,
        at: () => { // the first letter on or below this line
          let lo = 0, hi = (node as Text).length - 1;
          while (lo < hi) {
            const m = (lo + hi) >> 1;
            r.setStart(node, m), r.setEnd(node, m + 1);
            const c = r.getClientRects(), last = c[c.length - 1];
            if (last && last.bottom > mid) hi = m;
            else lo = m + 1;
          }
          return { node, offset: lo };
        },
      });
    }
  }
  const out: Line[] = [];
  let bottom = -Infinity;
  for (const b of bits) {
    if (b.top + (b.bottom - b.top) * 0.4 >= bottom) {
      out.push({ top: out.length ? ((b.top + bottom) / 2 - box.top) / ratio : 0, at: b.at });
      bottom = b.bottom;
    } else bottom = Math.max(bottom, b.bottom);
  }
  return out;
}

/** The gap in the middle of a text that moves its next line onto the next sheet. */
const lineGap = (pos: number, gap: number): pmView.Decoration =>
  pmView.Decoration.widget(pos, () => {
    const el = document.createElement("span");
    el.className = "jw-pg-l";
    el.style.height = `${gap}px`;
    return el;
  }, { side: -1, key: `jw-l:${pos}:${gap}`, ignoreSelection: true, line: gap });

/** Short FNV-1a hash: tells whether the header rows a gap copies have changed. */
const hash = (s: string) => {
  let h = 0x811c9dc5;
  for (let i = 0; i < s.length; i++) h = Math.imul(h ^ s.charCodeAt(i), 0x1000193);
  return (h >>> 0).toString(36);
};

/** The widgets that move table row `pos` onto the next sheet: a gap row, then the repeated header rows. */
function rowGap(pos: number, spec: Spec, brk: Break): pmView.Decoration[] {
  const key = `jw-pg:${pos}:${spec.m}:${spec.hh}:${spec.hd}`;
  // the spec object itself (not a copy): the real move is written back into it after measuring
  const gap = pmView.Decoration.widget(pos, () => {
    const tr = document.createElement("tr"), td = document.createElement("td");
    tr.className = "jw-pg";
    td.colSpan = brk.cols;
    td.style.height = `${Math.max(0, spec.m - spec.hh)}px`;
    tr.append(td);
    return tr;
  }, Object.assign(spec, { side: -100, key, ignoreSelection: true }));
  const heads = brk.head.map((hp, i) =>
    pmView.Decoration.widget(pos, (view) => {
      const src = view.nodeDOM(hp);
      const tr = src instanceof HTMLTableRowElement ? src.cloneNode(true) as HTMLElement : document.createElement("tr");
      tr.className = "jw-pg-head";
      tr.removeAttribute("style");
      tr.setAttribute("aria-hidden", "true");
      tr.querySelectorAll(".column-resize-handle").forEach((e) => e.remove());
      return tr;
    }, { side: -99 + i, key: `${key}:${i}`, ignoreSelection: true })
  );
  return [gap, ...heads];
}

/**
 * Lay the document out on sheets of box `b` (null = web layout: no breaks). Returns the sheet count.
 *
 * Natural top of a block = measured top − the real moves (d) of all pushed blocks up to and including it. Margins
 * collapse, so a margin m moves a block by m − c for some unknown c; after applying, the real move is measured
 * back into d, which gives c = m − d and the exact margin next time. Settles in one or two passes.
 */
export function paginate(v: pmView.EditorView, b: Box | null): number {
  const clear = () => key.getState(v.state)!.find().length && v.dispatch(v.state.tr.setMeta(key, pmView.DecorationSet.empty));
  if (!b) return (clear(), 1);
  const root = v.dom as HTMLElement;
  const room = b.page - b.top - b.bottom;
  const measure = () => {
    const rect = root.getBoundingClientRect();
    const ratio = rect.height / (root.offsetHeight || 1) || 1; // CSS zoom
    const list = units(v).filter((u) => u.dom instanceof HTMLElement);
    const boxes = list.map((u) => (u.dom as HTMLElement).getBoundingClientRect());
    const tall = (el: Node | null) => (el instanceof HTMLElement ? el.getBoundingClientRect().height / ratio : 0);
    // a table taller than a sheet only needs its start (header + first body row) to fit; a row brings its header copies
    const lead = (l: Lead, i: number) => l.row instanceof HTMLElement ? (l.row.getBoundingClientRect().bottom - boxes[i].top) / ratio : boxes[i].height / ratio;
    const fits = boxes.map((r, i) => {
      const h = r.height / ratio, u = list[i];
      return u.lead && h > room ? lead(u.lead, i) : h;
    });
    const hh = list.map((u) => u.brk ? u.brk.head.reduce((s, p) => s + tall(v.nodeDOM(p)), 0) : 0);
    return { list, ratio, tops: boxes.map((r) => (r.top - rect.top) / ratio), hs: boxes.map((r) => r.height / ratio), fits, hh };
  };
  let end = 0;
  // natural places: the gaps inside texts are left out while measuring (nothing is painted in between)
  const plain = <T>(f: () => T): T => {
    root.classList.add("jw-plain");
    try {
      return f();
    } finally {
      root.classList.remove("jw-plain");
    }
  };
  const pass = (): boolean => {
    const old = new Map(key.getState(v.state)!.find().filter((d) => "m" in d.spec).map((d) => [d.from, d.spec as Spec]));
    const oldLines = new Map(key.getState(v.state)!.find().filter((d) => "line" in d.spec).map((d) => [d.from, d.spec.line as number]));
    const { list, tops, hs, fits, hh, ratio } = measure();
    let lineCount = 0;
    let kept = 0; // line gaps that stay as they are
    const decos: pmView.Decoration[] = [];
    const pushed: { pos: number; natural: number; spec: Spec }[] = [];
    let moved = 0; // Σ real moves so far (current layout)
    let shift = 0; // Σ wanted moves so far (new layout)
    let changed = false;
    let used = 0; // old decorations still matched to a block (the rest are leftovers: redraw without them)
    end = 0;
    list.forEach((u, i) => {
      const was = old.get(u.pos);
      if (was) used++;
      const natural = tops[i] - moved - (was?.d ?? 0);
      moved += was?.d ?? 0;
      const y = natural + shift;
      const brk = u.node.type.name === "page_break";
      const keep = u.node.type.name === "heading" && i + 1 < list.length ? Math.min(fits[i + 1], opens(list[i + 1])) + 12 : 0; // heading stays with (the first lines of) what follows
      // a page break never moves: its marker (and the gap above it) may sit in the bottom margin (pushing it left an empty page, unlike print)
      const h = brk ? -b.bottom - b.gap : fits[i] + keep <= room ? fits[i] + keep : fits[i];
      const text = u.node.type.name === "paragraph" || u.node.type.name === "code_block" ? u.dom as HTMLElement : null;
      let target = place(y, h, b, u.force);
      let inner = 0; // Σ gaps inside this text
      if (text && target !== y || text && hs[i] > room) {
        const lines = linesOf(text!, ratio);
        const f = flow(y, hs[i], lines.map((l) => l.top), b, u.node.type.name === "code_block", u.force);
        target = f.y;
        for (const c of f.cuts) {
          const { node, offset } = lines[c.line].at();
          const pos = v.posAtDOM(node, offset), gap = Math.round(c.gap * 10) / 10;
          if (Math.abs((oldLines.get(pos) ?? -1) - gap) <= 0.5) kept++;
          decos.push(lineGap(pos, gap));
          inner += c.gap;
        }
        lineCount += f.cuts.length;
      }
      const D = target > y + 0.5 ? target - y + hh[i] : 0; // a moved row starts below its repeated header
      shift += D;
      shift += inner;
      end = Math.max(end, y + D + inner + (brk ? 0 : hs[i]));
      if (D <= 0.5) return void (was && (changed = true));
      const c = was ? was.m - was.d : u.brk ? 0 : Math.max(parseFloat(getComputedStyle(u.dom as HTMLElement).marginTop) || 0, prevGap(u.dom as HTMLElement));
      const spec: Spec = { m: Math.round((c + D) * 10) / 10, d: was?.d ?? D, hh: Math.round(hh[i] * 10) / 10 };
      if (u.brk) spec.hd = hash(u.brk.head.map((p) => JSON.stringify(v.state.doc.nodeAt(p)?.toJSON())).join() + u.brk.head.join("."));
      if (!was || Math.abs(spec.m - was.m) > 0.5 || Math.abs(spec.hh - (was.hh ?? 0)) > 0.5 || spec.hd !== was.hd) changed = true;
      decos.push(...(u.brk ? rowGap(u.pos, spec, u.brk) : [pmView.Decoration.node(u.pos, u.pos + u.node.nodeSize, { style: `margin-top:${spec.m}px` }, spec)]));
      pushed.push({ pos: u.pos, natural, spec });
    });
    if (!changed && used === old.size && kept === lineCount && lineCount === oldLines.size) return false;
    next = pmView.DecorationSet.create(v.state.doc, decos);
    moves = pushed;
    return true;
  };
  let next = pmView.DecorationSet.empty, moves: { pos: number; natural: number; spec: Spec }[] = [];
  for (let n = 0; n < 4 && plain(pass); n++) {
    v.dispatch(v.state.tr.setMeta(key, next).setMeta("addToHistory", false));
    // read back the real moves
    const after = plain(measure);
    const at = new Map(after.list.map((u, i) => [u.pos, after.tops[i]]));
    let sum = 0;
    for (const p of moves) {
      p.spec.d = Math.max(0, (at.get(p.pos) ?? p.natural) - p.natural - sum);
      sum += p.spec.d;
    }
  }
  return sheetsFor(end + b.bottom, b);
}

/** How much of a block must be on the same sheet as the heading above it: a text's first lines, else all of it. */
const opens = (u: Unit): number => {
  if (u.node.type.name !== "paragraph" || !(u.dom instanceof HTMLElement)) return Infinity;
  const c = getComputedStyle(u.dom);
  return (parseFloat(c.lineHeight) || parseFloat(c.fontSize) * 1.5) * TOGETHER;
};

/** The collapsed gap a block already has above it from its previous sibling's bottom margin. */
const prevGap = (el: HTMLElement) => {
  const p = el.previousElementSibling;
  return p ? parseFloat(getComputedStyle(p).marginBottom) || 0 : 0;
};
