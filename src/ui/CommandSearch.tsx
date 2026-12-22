// Command search (Alt+Q): type what you want to do, Enter does it.
import type { JSX } from "aio";
import { onMount, useLocal, useRef } from "aio/air";
import { getView } from "../editor/session.ts";
import { commands } from "./palette.ts";
import { searchOpen } from "./state.ts";
import { search } from "./text.ts";

export default function CommandSearch(): JSX.Element {
  const [typed, setTyped] = useLocal("");
  const [at, setAt] = useLocal(0);
  const box = useRef<HTMLDivElement | null>(null);
  onMount(() => box.current?.querySelector("input")?.focus());
  const found = search(commands(), typed);
  const close = () => (searchOpen.set(false), getView()?.focus());
  const go = (i: number) => {
    const c = found[i];
    if (!c) return;
    close();
    c.run();
  };
  const move = (i: number) => {
    const n = (i + found.length) % (found.length || 1);
    setAt(n);
    box.current?.querySelectorAll(".jw-cmd")[n]?.scrollIntoView({ block: "nearest" });
  };
  const keys = (e: KeyboardEvent) => {
    const f =
      { Escape: close, Enter: () => go(at), ArrowDown: () => move(at + 1), ArrowUp: () => move(at - 1), Tab: () => move(at + (e.shiftKey ? -1 : 1)) }[e.key];
    if (!f || e.isComposing) return;
    e.preventDefault();
    e.stopPropagation();
    f();
  };
  return (
    <div class="jw-modal-back top" onMouseDown={(e: MouseEvent) => e.target === e.currentTarget && close()}>
      <div class="jw-modal jw-cmds" role="dialog" aria-modal="true" aria-label="Search commands" ref={box} onKeyDown={keys}>
        <input
          type="text"
          role="combobox"
          aria-label="What do you want to do?"
          aria-expanded="true"
          aria-controls="jw-cmd-list"
          aria-activedescendant={found.length ? `jw-cmd-${at}` : undefined}
          placeholder="What do you want to do?"
          value={typed}
          onInput={(e: Event) => (setTyped((e.target as HTMLInputElement).value), setAt(0))}
        />
        <div class="jw-cmd-list" id="jw-cmd-list" role="listbox" aria-label="Commands">
          {found.map((c, i) => (
            <div
              key={`${c.group} ${c.name}`}
              id={`jw-cmd-${i}`}
              role="option"
              aria-selected={i === at ? "true" : "false"}
              class={`jw-cmd${i === at ? " on" : ""}`}
              onClick={() => go(i)}
            >
              <span>{c.name}</span>
              <small>{c.group}</small>
              {c.keys ? <kbd>{c.keys}</kbd> : null}
            </div>
          ))}
          {found.length ? null : <p class="muted">No command by that name. To find words in the document, press Ctrl+F.</p>}
        </div>
      </div>
    </div>
  );
}
