// Small UI pieces: find bar keys, popovers, header & footer fields.
// deno-lint-ignore-file no-explicit-any
import { assert, assertEquals } from "@std/assert";
import { testUI } from "aio/testing";
import { Window } from "happy-dom";
import FindBar from "../src/ui/FindBar.tsx";
import { join, split } from "../src/ui/HeaderFooter.tsx";
import { hfText } from "../src/ui/paper.ts";
import { keepsPeek, onEscape } from "../src/ui/popover.ts";

testUI(FindBar, "find bar: Enter on a button presses it, never replaces", () => {
  const d: any = document;
  for (const name of ["Next match", "Previous match", "Close find", "Match case", "Find"]) {
    const e = new d.defaultView.KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true });
    d.querySelector(`[aria-label="${name}"]`).dispatchEvent(e);
    assertEquals(e.defaultPrevented, name === "Find", name);
  }
});

Deno.test("header & footer: a typed | never shifts the other parts", () => {
  const t = join(["Acme | Sales", "Title", "{page}"]);
  assertEquals(split(t), ["Acme ¦ Sales", "Title", "{page}"]);
  assertEquals(hfText(t, "T", 1, 2), ["Acme ¦ Sales", "Title", "1"]);
});

const page = (html: string) => {
  const win: any = new Window();
  win.document.body.innerHTML = html;
  return { win, q: (s: string) => win.document.querySelector(s) };
};

Deno.test("collapsed ribbon stays for a palette, a list or a field; a command or a picked colour closes it", () => {
  const { q } = page(
    `<button id=cmd></button><select></select><div class=jw-split><button id=arrow></button><div class=jw-palette><button class=jw-swatch></button>
     <button class=jw-pal-none></button><label id=more><input></label><div class=jw-tgrid><span></span></div></div></div>`,
  );
  for (const s of ["select", "#arrow", "#more", "input"]) assert(keepsPeek(q(s)), s);
  for (const s of ["#cmd", ".jw-swatch", ".jw-pal-none", ".jw-tgrid span"]) assert(!keepsPeek(q(s)), s);
});

Deno.test("Escape closes an open palette while the focus is elsewhere, and only then", () => {
  const { win, q } = page("<div id=root></div><p id=doc></p>");
  const g: any = globalThis, was = [g.addEventListener, g.removeEventListener];
  [g.addEventListener, g.removeEventListener] = [win.addEventListener.bind(win), win.removeEventListener.bind(win)];
  try {
    let closed = 0, seen = 0;
    const off = onEscape(() => q("#root"), () => closed++);
    win.addEventListener("keydown", () => seen++);
    const press = (key: string) => q("#doc").dispatchEvent(new win.KeyboardEvent("keydown", { key, bubbles: true }));
    press("Escape");
    assertEquals([closed, seen], [0, 1]);
    q("#root").innerHTML = "<div class=jw-palette></div>";
    press("a");
    press("Escape");
    assertEquals([closed, seen], [1, 2], "the document does not get that Escape");
    off();
    press("Escape");
    assertEquals(closed, 1);
  } finally {
    [g.addEventListener, g.removeEventListener] = was;
  }
});
