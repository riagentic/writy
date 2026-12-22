import { assertEquals } from "@std/assert";
import { nextCase } from "../src/editor/commands.ts";
import { lengthOf } from "../src/ui/insert.ts";

const cycle = (s: string, n = 3) => Array.from({ length: n }, () => s = nextCase(s)(s));

Deno.test("change case goes lower → UPPER → Each Word → lower, whatever it starts from", () => {
  assertEquals(cycle("don't stop"), ["DON'T STOP", "Don't Stop", "don't stop"]);
  assertEquals(cycle("mIxed", 1), ["mixed"]);
  assertEquals(cycle("a", 2), ["A", "a"]); // one letter: Each Word is the same as UPPER
  assertEquals(nextCase("BIG")("IG", "B"), "ig"); // the rest of a word begun in other formatting
});

Deno.test("lengths as people write them", () => {
  assertEquals(["12", "1,5 cm", "0", "", "2 EM", "wide"].map((s) => lengthOf(s, "pt")), ["12pt", "1.5cm", "", "", "2em", null]);
});
