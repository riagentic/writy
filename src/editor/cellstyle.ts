// Sheet cell styles (pure). Stored on the sheet as `cells="B2:b bg=#fff3a3;C:al=r"`: a target (a column, for every body row,
// or one cell) and its tokens. Later rules win per property; a cell rule beats its column (`bg=none`, `wr=0` … switch the
// column's setting off). core/src/sheet.rs reads the same text.
import { colLetters } from "./refs.ts";

export type Style = { b?: boolean; i?: boolean; al?: "l" | "c" | "r" | "none"; fg?: string; bg?: string; wr?: boolean; bd?: boolean };
export type Patch = { [K in keyof Style]?: Style[K] | null };
type Rule = [target: string, style: Style];

const COLOR = /^(#[0-9a-f]{3,8}|none)$/i;
/** What a cell says to switch off its column's setting. */
const OFF: Required<Style> = { b: false, i: false, al: "none", fg: "none", bg: "none", wr: false, bd: false };
const TARGET = /^([A-Z]{1,3})(\d*)$/;

export function parseStyles(s: string): Rule[] {
  return String(s || "").split(";").flatMap((rule): Rule[] => {
    const [t, body = ""] = rule.split(/:(.*)/s, 2);
    if (!TARGET.test(t?.trim() ?? "")) return [];
    const st: Style = {};
    for (const tok of body.trim().split(/\s+/)) {
      const [k, v] = tok.split("=", 2);
      if (k === "b" || k === "i") st[k] = v !== "0";
      else if ((k === "wr" || k === "bd") && (v === undefined || v === "0")) st[k] = v === undefined;
      else if (k === "al" && (v === "l" || v === "c" || v === "r" || v === "none")) st.al = v;
      else if ((k === "fg" || k === "bg") && COLOR.test(v ?? "")) st[k] = v;
    }
    return Object.keys(st).length ? [[t.trim(), st]] : [];
  });
}

export function writeStyles(rules: Rule[]): string {
  return rules.map(([t, s]) => {
    const toks = [
      s.b !== undefined && (s.b ? "b" : "b=0"),
      s.i !== undefined && (s.i ? "i" : "i=0"),
      s.al && `al=${s.al}`,
      s.fg && `fg=${s.fg}`,
      s.bg && `bg=${s.bg}`,
      s.wr !== undefined && (s.wr ? "wr" : "wr=0"),
      s.bd !== undefined && (s.bd ? "bd" : "bd=0"),
    ].filter(Boolean);
    return toks.length ? `${t}:${toks.join(" ")}` : "";
  }).filter(Boolean).join(";");
}

/** Rules by target, later ones over earlier ones (kept per rule list: a grid asks for every cell). */
const byTarget = new WeakMap<Rule[], Map<string, Style>>();
const merged = (rules: Rule[]): Map<string, Style> => {
  const m = new Map<string, Style>();
  for (const [t, s] of rules) m.set(t, { ...m.get(t), ...s });
  return m;
};

/** The style a cell shows: column rules (body rows only), then its own rules. */
export function styleAt(rules: Rule[], r: number, c: number, head: number): Style {
  let m = byTarget.get(rules);
  if (!m) byTarget.set(rules, m = merged(rules));
  const col = colLetters(c);
  const out: Style = { ...(r >= head ? m.get(col) : null), ...m.get(`${col}${r + 1}`) };
  for (const k of ["al", "fg", "bg", "wr", "bd"] as const) if (out[k] === OFF[k]) delete out[k];
  return out;
}

/**
 * Apply `patch` (null removes a property, or switches it off where the column has it) to each target; a column target
 * also clears that property from its cells.
 */
export function applyStyle(s: string, targets: string[], patch: Patch): string {
  const rules = merged(parseStyles(s));
  const keys = Object.keys(patch) as (keyof Style)[];
  for (const t of targets) {
    const col = TARGET.exec(t)![1];
    if (t === col) {
      for (const [rt, st] of rules) if (rt !== t && TARGET.exec(rt)![1] === t) keys.forEach((k) => delete st[k]);
    }
    const st = rules.get(t) ?? {};
    rules.set(t, st);
    for (const k of keys) {
      const off = t !== col && rules.get(col)?.[k] !== undefined;
      const v = patch[k] ?? (off ? OFF[k] : null);
      if (v === null) delete st[k];
      else (st as Record<string, unknown>)[k] = v;
    }
  }
  return writeStyles([...rules]);
}

/** Inline CSS for a style. */
export function styleCss(s: Style): string {
  return [
    s.b !== undefined && `font-weight:${s.b ? 700 : 400}`,
    s.i !== undefined && `font-style:${s.i ? "italic" : "normal"}`,
    s.al && `text-align:${{ l: "left", c: "center", r: "right", none: "" }[s.al]}`,
    s.fg && `color:${s.fg}`,
    s.bg && `background:${s.bg}`,
    s.wr && "white-space:pre-wrap",
    s.bd && "border:1px solid #000 !important", // beats the editor's grid lines
  ].filter(Boolean).join(";");
}

/** `C:0.00;D2:0%` → its rules. A number format may hold a `;` itself (`0.00;(0.00)`): only one before a target ends a rule. */
export const splitRules = (spec: string): string[] =>
  String(spec || "").split(/;(?=\s*[A-Z]{1,3}\d*:)/).map((x) => x.trim().replace(/;$/, "")).filter((x) => x.includes(":"));

/** Cell targets follow rows that moved (`to[from]` = new 0-based row; sorting). Works for `cells` and `fmt` alike. */
export function moveRows(spec: string, to: Map<number, number>): string {
  return splitRules(spec).map((rule) => {
    const m = /^([A-Z]{1,3})(\d+):/.exec(rule);
    const r = m ? to.get(+m[2] - 1) : undefined;
    return m && r !== undefined ? `${m[1]}${r + 1}${rule.slice(m[0].length - 1)}` : rule;
  }).join(";");
}

/** More / fewer decimals on an Excel number format (General takes the decimals of the value shown). */
export function stepDecimals(code: string, dir: 1 | -1, shown = ""): string {
  const base = code || ((d) => (d ? `0.${"0".repeat(d)}` : "0"))(/\.(\d+)/.exec(shown)?.[1].length ?? 0);
  const m = /0(\.(0+))?(?=[^0]*$)/.exec(base);
  if (!m) return code;
  const n = Math.max(0, (m[2]?.length ?? 0) + dir);
  return base.slice(0, m.index) + (n ? `0.${"0".repeat(n)}` : "0") + base.slice(m.index + m[0].length);
}
