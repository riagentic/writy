// Document HTML (raw `=html` blocks) shown inside the app: its looks, never its code. The saved file has its own policy.

const DROP = "script, iframe, frame, object, embed, base, meta, link, animate[attributeName$=href i], set[attributeName$=href i]";
const CODE_URL = /^(javascript|vbscript|data:text\/html|data:application)/i;

/** Would this attribute run code? (`url` schemes ignore blanks and control characters, as browsers do.) Pure. */
export const isCodeAttr = (name: string, value: string): boolean =>
  /^on/i.test(name) || /^srcdoc$/i.test(name) ||
  // deno-lint-ignore no-control-regex
  /^((xlink:)?href|src|action|formaction|data)$/i.test(name) && CODE_URL.test(value.replace(/[\u0000- ]/g, ""));

/** Remove everything under `root` that could run code. */
export function defuse<T extends ParentNode>(root: T): T {
  root.querySelectorAll(DROP).forEach((e) => e.remove());
  root.querySelectorAll("*").forEach((e) => [...e.attributes].forEach((a) => isCodeAttr(a.name, a.value) && e.removeAttribute(a.name)));
  return root;
}

/** Parse HTML without running or loading anything, and defuse it. */
export const safeBody = (html: string): HTMLElement => defuse(new DOMParser().parseFromString(html, "text/html")).body;
