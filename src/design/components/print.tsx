import type { ReactNode } from "react";
import "./print.css";

/** Stage 6 §12.2 (D582): marks what of a page is printed (its content — not the title bar, info panel or result area). */
export function PrintArea({ children }: { children: ReactNode }) {
  return <div className="od-print-area">{children}</div>;
}

/** Whether a part of `el` is still being fetched (an embed, a book's chapter): it carries `data-od-loading`. */
export function stillLoading(el: Element): boolean {
  return el.querySelector("[data-od-loading]") !== null;
}

/**
 * Copies `source` into a container that alone shows on paper (in the light theme), keeping what was typed into its
 * fields and what its canvases show. Returns a function that takes the copy away again.
 */
export function preparePrint(source: HTMLElement): () => void {
  for (const old of document.querySelectorAll(".od-print-root")) old.remove();
  const root = document.createElement("div");
  root.className = "od-print-root";
  root.setAttribute("data-theme", "light");
  const copy = source.cloneNode(true) as HTMLElement;
  // What is typed into a field is a property, not an attribute: copied by hand.
  const fields = "input, textarea, select";
  const from = source.querySelectorAll(fields);
  const to = copy.querySelectorAll(fields);
  from.forEach((f, i) => {
    const t = to[i];
    if (!t) return;
    if (f instanceof HTMLTextAreaElement) t.textContent = f.value;
    else if (f instanceof HTMLSelectElement) {
      for (const [j, o] of Array.from(f.options).entries()) if (o.selected) (t as HTMLSelectElement).options[j]?.setAttribute("selected", "");
    } else if (f instanceof HTMLInputElement) {
      if (f.type === "checkbox" || f.type === "radio") {
        if (f.checked) t.setAttribute("checked", "");
      } else t.setAttribute("value", f.value);
    }
  });
  // A canvas copies empty: its picture goes in its place.
  const canvases = source.querySelectorAll("canvas");
  copy.querySelectorAll("canvas").forEach((c, i) => {
    const src = canvases[i];
    if (!src) return;
    try {
      const img = document.createElement("img");
      img.src = src.toDataURL();
      img.alt = "";
      c.replaceWith(img);
    } catch {
      // A canvas that may not be read stays empty.
    }
  });
  root.appendChild(copy);
  document.body.appendChild(root);
  document.documentElement.classList.add("od-printing");
  return () => {
    root.remove();
    document.documentElement.classList.remove("od-printing");
  };
}
