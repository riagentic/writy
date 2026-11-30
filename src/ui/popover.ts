// Popovers live in the viewport (position: fixed) so a scrolling/clipping parent like the ribbon can't hide them.

/** Top-left for a popover of width `w` under `anchor`, kept inside the window (8px gutter). */
export function below(anchor: Element | null | undefined, w: number): { left: string; top: string } {
  const r = anchor?.getBoundingClientRect();
  if (!r) return { left: "8px", top: "8px" };
  return { left: `${Math.max(8, Math.min(r.left, innerWidth - w - 8))}px`, top: `${r.bottom + 4}px` };
}

/** Escape closes the open palette in `root` wherever the focus is (a mouse click leaves it in the document). Returns the remover. */
export function onEscape(root: () => Element | null, close: () => void): () => void {
  const f = (e: KeyboardEvent) => {
    if (e.key === "Escape" && root()?.querySelector(".jw-palette")) (e.stopPropagation(), close());
  };
  addEventListener("keydown", f, true);
  return () => removeEventListener("keydown", f, true);
}

/** Does a click on `t` leave the peeking (collapsed) ribbon open? It opens a popover or a list, or sets a value. */
export const keepsPeek = (t: Element): boolean => !t.closest(".jw-swatch, .jw-pal-none, .jw-tgrid") && !!t.closest(".jw-split, select, input, label");
