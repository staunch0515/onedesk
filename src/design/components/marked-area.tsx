import { useCallback, useEffect, useLayoutEffect, useRef, useState, type MouseEvent, type ReactNode } from "react";
import { cx } from "./cx";
import "./marked-area.css";

/**
 * D553 (stage 5 §26): a reader's mark on a passage, as the W3C Web Annotation model points at words: the words
 * (`exact`), a few before and after them (`prefix`, `suffix`), and where they were (`start`–`end`, counted in the
 * area's text).
 */
export interface TextMark {
  id: string;
  exact: string;
  prefix?: string;
  suffix?: string;
  start?: number;
  end?: number;
  type: "highlight" | "comment";
  color?: "yellow" | "green" | "blue" | "pink";
}

/** Words the reader selected in an area. */
export interface TextQuote {
  exact: string;
  prefix: string;
  suffix: string;
  start: number;
  end: number;
}

/** How many characters before and after the words are kept to find them again. */
export const QUOTE_CONTEXT = 32;

/** The words the area shows, as one string (what marks count in). */
export function areaText(root: Node): string {
  const r = root.ownerDocument?.createRange();
  if (!r) return "";
  r.selectNodeContents(root);
  return r.toString();
}

/**
 * Where a mark stands in `text`: at `start`–`end` when the words there are its words; else where its words stand with
 * its `prefix` before and `suffix` after; else the one place its words are. `null` when none fits (it is not drawn).
 */
export function anchorMark(text: string, m: Pick<TextMark, "exact" | "prefix" | "suffix" | "start" | "end">): [number, number] | null {
  if (!m.exact) return null;
  if (m.start !== undefined && m.end !== undefined && text.slice(m.start, m.end) === m.exact) return [m.start, m.end];
  const found: number[] = [];
  for (let i = text.indexOf(m.exact); i >= 0; i = text.indexOf(m.exact, i + 1)) found.push(i);
  if (found.length === 0) return null;
  if (m.prefix || m.suffix) {
    const fits = found.filter((i) => (!m.prefix || text.slice(0, i).endsWith(m.prefix)) && (!m.suffix || text.slice(i + m.exact.length).startsWith(m.suffix)));
    if (fits.length >= 1) return [fits[0]!, fits[0]! + m.exact.length];
  }
  return found.length === 1 ? [found[0]!, found[0]! + m.exact.length] : null;
}

/** The words selected inside `root` (a selection reaching outside it counts only its part inside), or `null`. */
export function selectionIn(root: HTMLElement, sel: Selection | null = root.ownerDocument?.getSelection() ?? null): TextQuote | null {
  if (!sel || sel.rangeCount === 0 || sel.isCollapsed) return null;
  const range = sel.getRangeAt(0);
  if (!range.intersectsNode(root)) return null;
  const doc = root.ownerDocument;
  const offset = (node: Node, at: number) => {
    const r = doc.createRange();
    r.setStart(root, 0);
    r.setEnd(node, at);
    return r.toString().length;
  };
  const text = areaText(root);
  const start = root.contains(range.startContainer) ? offset(range.startContainer, range.startOffset) : 0;
  const end = root.contains(range.endContainer) ? offset(range.endContainer, range.endOffset) : text.length;
  if (end <= start) return null;
  const exact = text.slice(start, end);
  if (exact.trim() === "") return null;
  return { exact, prefix: text.slice(Math.max(0, start - QUOTE_CONTEXT), start), suffix: text.slice(end, end + QUOTE_CONTEXT), start, end };
}

/** The range of characters `start`–`end` of the area's text. */
function rangeOf(root: Node, start: number, end: number): Range | null {
  const doc = root.ownerDocument;
  if (!doc) return null;
  const walker = doc.createTreeWalker(root, 4 /* NodeFilter.SHOW_TEXT */);
  const r = doc.createRange();
  let at = 0;
  let begun = false;
  for (let n = walker.nextNode(); n; n = walker.nextNode()) {
    const len = (n as Text).data.length;
    if (!begun && start <= at + len) {
      r.setStart(n, start - at);
      begun = true;
    }
    if (begun && end <= at + len) {
      r.setEnd(n, end - at);
      return r;
    }
    at += len;
  }
  return null;
}

interface Drawn {
  id: string;
  type: TextMark["type"];
  color: NonNullable<TextMark["color"]>;
  boxes: Array<{ left: number; top: number; width: number; height: number }>;
}

export interface MarkedAreaProps {
  /** Marks drawn on the words; the ones whose words cannot be found are left out. */
  marks?: TextMark[];
  /** Clicking a drawn mark (not while selecting words). */
  onOpenMark?: (id: string) => void;
  /** Names the area for whoever looks for selections in it (`selectionIn`). */
  areaKey?: string;
  children: ReactNode;
}

/**
 * D553: words a reader can select and mark. The marks are drawn on a layer behind the words (the words themselves
 * are left as they are), found again whenever the words change or move.
 */
export function MarkedArea({ marks, onOpenMark, areaKey, children }: MarkedAreaProps) {
  const root = useRef<HTMLDivElement>(null);
  const content = useRef<HTMLDivElement>(null);
  const [drawn, setDrawn] = useState<Drawn[]>([]);

  const draw = useCallback(() => {
    const el = content.current;
    const base = root.current;
    if (!el || !base || !marks || marks.length === 0) {
      setDrawn((d) => (d.length ? [] : d));
      return;
    }
    const text = areaText(el);
    const origin = base.getBoundingClientRect();
    const out: Drawn[] = [];
    for (const m of marks) {
      const at = anchorMark(text, m);
      const r = at && rangeOf(el, at[0], at[1]);
      if (!r || typeof r.getClientRects !== "function") continue;
      const boxes = [...r.getClientRects()]
        .filter((b) => b.width > 0 && b.height > 0)
        .map((b) => ({ left: b.left - origin.left, top: b.top - origin.top, width: b.width, height: b.height }));
      if (boxes.length) out.push({ id: m.id, type: m.type, color: m.color ?? "yellow", boxes });
    }
    setDrawn(out);
  }, [marks]);

  useLayoutEffect(draw, [draw]);
  useEffect(() => {
    const el = content.current;
    if (!el) return;
    // The words arrive later (an embed loads) or change; the page may get wider or narrower.
    const mo = typeof MutationObserver === "undefined" ? null : new MutationObserver(() => draw());
    mo?.observe(el, { childList: true, subtree: true, characterData: true });
    const ro = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(() => draw());
    ro?.observe(el);
    return () => {
      mo?.disconnect();
      ro?.disconnect();
    };
  }, [draw]);

  const onClick = (e: MouseEvent<HTMLDivElement>) => {
    if (!onOpenMark || !root.current) return;
    const sel = root.current.ownerDocument.getSelection();
    if (sel && !sel.isCollapsed) return;
    const origin = root.current.getBoundingClientRect();
    const x = e.clientX - origin.left;
    const y = e.clientY - origin.top;
    const hit = drawn.find((d) => d.boxes.some((b) => x >= b.left && x <= b.left + b.width && y >= b.top && y <= b.top + b.height));
    if (hit) onOpenMark(hit.id);
  };

  return (
    <div ref={root} className="od-marked" data-od-marked={areaKey ?? ""} onClick={onClick}>
      <div className="od-marked__layer" aria-hidden="true">
        {drawn.map((d) =>
          d.boxes.map((b, i) => (
            <span
              key={`${d.id}:${i}`}
              data-mark={d.id}
              className={cx("od-marked__mark", d.type === "comment" ? "od-marked__mark--comment" : `od-marked__mark--${d.color}`)}
              style={{ left: b.left, top: b.top, width: b.width, height: b.height }} // od-allow-inline-style: where the marked words stand
            />
          )),
        )}
        {drawn
          .filter((d) => d.type === "comment")
          .map((d) => (
            <span key={`${d.id}:sign`} className="od-marked__sign" style={{ top: d.boxes[0]!.top, height: d.boxes[0]!.height }} /> // od-allow-inline-style: beside the comment's first line
          ))}
      </div>
      <div ref={content} className="od-marked__content">
        {children}
      </div>
    </div>
  );
}
