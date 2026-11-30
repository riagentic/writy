// Word count & friends for a document range (pure).
import type { model as M } from "../vendor/pm.js";

export type Stats = { words: number; chars: number; charsNoSpaces: number; paragraphs: number };

// marks belong to their letter; apostrophes, hyphens and joiners inside a word, and . , inside a number, do not end it
const WORD = /[\p{L}\p{M}\p{N}]+(?:(?:['’\-\u2011\u00ad\u200c\u200d]|(?<=\p{N})[.,](?=\p{N}))[\p{L}\p{M}\p{N}]+)*/gu;

export function textStats(doc: M.Node, from = 0, to = doc.content.size): Stats {
  const text = doc.textBetween(from, to, "\n", " ");
  let paragraphs = 0;
  doc.nodesBetween(from, to, (n) => {
    if (n.isTextblock && n.textContent.trim()) paragraphs++;
    return !n.isTextblock;
  });
  return {
    words: (text.match(WORD) ?? []).length,
    chars: text.replace(/\n/g, "").length,
    charsNoSpaces: text.replace(/\s/g, "").length,
    paragraphs,
  };
}
