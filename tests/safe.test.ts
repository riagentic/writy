import { assertEquals } from "@std/assert";
import { isCodeAttr } from "../src/doc/safe.ts";

Deno.test("isCodeAttr: handlers and code URLs, not ordinary attributes", () => {
  const bad = [["onerror", "x"], ["ONCLICK", "x"], ["srcdoc", "<p>"], ["href", "javascript:alert(1)"], ["xlink:href", " java\nscript:x"], [
    "src",
    "data:text/html,x",
  ]];
  const good = [["href", "https://x.y"], ["href", "#a"], ["src", "data:image/png;base64,AA"], ["title", "javascript: the book"], ["style", "color:red"]];
  for (const [n, v] of bad) assertEquals(isCodeAttr(n, v), true, `${n}=${v}`);
  for (const [n, v] of good) assertEquals(isCodeAttr(n, v), false, `${n}=${v}`);
});
