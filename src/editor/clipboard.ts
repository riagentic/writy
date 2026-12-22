// What goes to and comes from other apps: Word and Google Docs content made plain HTML, readable plain text, private comments.
import { model } from "../vendor/pm.js";
import type { model as M } from "../vendor/pm.js";
import { domAttrs, noted, schema } from "./schema.ts";

const own = (cls: string) => ({ "data-jw-t": "paragraph", "data-jw": JSON.stringify({ a: { class: cls } }) });

/** Word's list paragraphs (`mso-list:l0 level2 …`, with the bullet as text) → real, nested lists. */
function wordLists(root: HTMLElement): void {
  const level = (p: Element | null) => p?.tagName === "P" ? +(/mso-list:[^;]*level(\d)/.exec(p.getAttribute("style") ?? "")?.[1] ?? 0) : 0;
  for (const first of root.querySelectorAll("p")) {
    if (!root.contains(first) || !level(first) || level(first.previousElementSibling)) continue;
    const run: HTMLElement[] = [];
    for (let e: Element | null = first; e && level(e); e = e.nextElementSibling) run.push(e as HTMLElement);
    const open: { level: number; list: HTMLElement }[] = [];
    const spot = document.createComment("");
    first.before(spot);
    for (const p of run) {
      const l = level(p), sign = p.querySelector('[style*="mso-list:Ignore" i], [style*="mso-list: Ignore" i]');
      const no = /^\s*\(?([\da-z]{1,5})[.)]/i.exec(sign?.textContent ?? "")?.[1];
      sign?.remove();
      while (open.length && open.at(-1)!.level > l) open.pop();
      let cur = open.at(-1);
      if (!cur || cur.level < l) {
        const list = document.createElement(no ? "ol" : "ul");
        if (no && +no > 1) list.setAttribute("start", no);
        const up = cur?.list.lastElementChild;
        up ? up.append(list) : spot.before(list);
        open.push(cur = { level: l, list });
      }
      const li = document.createElement("li"), text = document.createElement("p");
      text.append(...p.childNodes);
      li.append(text);
      cur.list.append(li);
      p.remove();
    }
    spot.remove();
  }
}

/** HTML from another app, with what it says by its own means said in plain HTML. */
export function fromOutside(html: string): string {
  if (/data-jw-t=|data-pm-slice=/.test(html)) return html; // from an editor like this one
  const root = new DOMParser().parseFromString(html.replace(/<!\[(if|endif)[^>]*>/gi, ""), "text/html").body;
  wordLists(root);
  for (const [sel, cls] of [["p.MsoTitle", "title"], ["p.MsoSubtitle", "subtitle"]]) {
    for (const p of root.querySelectorAll(sel)) for (const [k, v] of Object.entries(own(cls))) p.setAttribute(k, v);
  }
  // a link's own look is not formatting
  for (const e of root.querySelectorAll<HTMLElement>("a[href], a[href] *")) {
    for (const k of ["color", "text-decoration", "text-decoration-line"]) e.style.removeProperty(k);
    if (e.tagName === "U") e.replaceWith(...e.childNodes);
  }
  return root.innerHTML;
}

/** Is there something to read in this HTML — text or a table — or only a picture? */
export const hasText = (html: string): boolean => {
  const b = new DOMParser().parseFromString(html, "text/html").body;
  b.querySelectorAll("style, script").forEach((e) => e.remove());
  return !!b.querySelector("table") || !!b.textContent?.trim();
};

/** Plain text of a copy: a line per paragraph, list signs, cells apart by tabs (a spreadsheet takes them back). */
export function plainText(slice: M.Slice): string {
  const cell = (n: M.Node) => block(n).replace(/\s*\n\s*/g, " ");
  const inline = (n: M.Node): string => {
    let s = "";
    n.forEach((c) =>
      s += c.isText
        ? c.text
        : c.type.name === "hard_break"
        ? "\n"
        : c.type.name === "footnote_ref"
        ? `[${c.attrs.label}]`
        : String(c.attrs.alt ?? c.attrs.tex ?? "")
    );
    return s;
  };
  const kids = (n: M.Node | M.Fragment, sep: string, f: (c: M.Node, i: number) => string): string => {
    const out: string[] = [];
    n.forEach((c, _o, i) => out.push(f(c, i)));
    return out.join(sep);
  };
  const block = (n: M.Node): string => {
    const t = n.type.name;
    if (n.isTextblock) return inline(n);
    if (t === "sheet") return (n.attrs.rows as string[][]).map((r) => r.join("\t")).join("\n");
    if (t === "table") return kids(n, "\n", block);
    if (t === "table_row") return kids(n, "\t", cell);
    if (t === "bullet_list" || t === "ordered_list") {
      return kids(n, "\n", (c, i) => {
        const sign = t === "ordered_list" ? `${n.attrs.start + i}. ` : c.attrs.checked === null ? "• " : c.attrs.checked ? "[x] " : "[ ] ";
        return sign + block(c).replace(/\n/g, "\n" + " ".repeat(sign.length));
      });
    }
    if (t === "horizontal_rule" || t === "page_break") return "";
    if (n.isAtom) return String(n.attrs.text ?? n.attrs.title ?? "");
    return kids(n, "\n", block);
  };
  return kids(slice.content, "\n", (c) => c.isInline ? c.text ?? "" : block(c));
}

/** HTML of a copy. A comment is private: only its number goes along, which means something in this window alone. */
const base = model.DOMSerializer.fromSchema(schema);
export const toOutside = new model.DOMSerializer(base.nodes, {
  ...base.marks,
  span: (m: M.Mark, inline: boolean) => {
    const a = m.attrs.a as Record<string, string>;
    if (!a.comment) return base.marks.span(m, inline);
    const { comment: _c, by: _b, at: _a, ...look } = a;
    return ["span", { ...domAttrs(look), "data-jw-t": "span", "data-jw": JSON.stringify({ a: { note: noted(a) } }) }, 0];
  },
});
