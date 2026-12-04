import { useSyncExternalStore } from "react";
import { preparePrint, stillLoading } from "../../design";

/**
 * Stage 6 §12.2 (D582): “Print…” prints the view in the current tab. For a moment everything in it is drawn (a book's
 * chapters are otherwise drawn only near where the reader is) and fetched; then a copy of it alone goes to paper.
 */
let printing = false;
const listeners = new Set<() => void>();
const set = (v: boolean) => {
  printing = v;
  for (const l of listeners) l();
};

/** Whether the view is being drawn whole for printing. */
export function usePrinting(): boolean {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    () => printing,
  );
}

/** The longest it waits for the parts still being fetched. */
const MAX_WAIT_MS = 60_000;
const STEP_MS = 100;
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
const frame = () => new Promise((r) => requestAnimationFrame(() => r(null)));

/** The content of the tab in front (the frames of the other tabs are hidden). */
function shownArea(): HTMLElement | null {
  for (const el of document.querySelectorAll<HTMLElement>(".od-print-area")) {
    if (Array.from(el.children).some((c) => c.getClientRects().length > 0)) return el;
  }
  return null;
}

/** Draws the tab's view whole, waits for what it fetches, and hands a copy of it to `print`. `false`: nothing open. */
export async function printView(print: () => Promise<void> | void): Promise<boolean> {
  if (!shownArea()) return false;
  set(true);
  let done: (() => void) | null = null;
  try {
    await frame();
    const until = Date.now() + MAX_WAIT_MS;
    // Fetched parts may bring more parts to fetch: done once nothing has been loading for a moment.
    let quiet = 0;
    while (Date.now() < until && quiet < 3) {
      await sleep(STEP_MS);
      const area = shownArea();
      quiet = area && !stillLoading(area) ? quiet + 1 : 0;
    }
    const area = shownArea();
    if (!area) return false;
    done = preparePrint(area);
  } finally {
    set(false);
  }
  // The copy stays (it shows only on paper) until the printing is over, or the next time.
  window.addEventListener("afterprint", () => done?.(), { once: true });
  await print();
  return true;
}

/** “Print…”: through the desktop's own print dialog when there is one, else the browser's. `false`: no page open. */
export function printCurrent(platformPrint?: () => Promise<void>): Promise<boolean> {
  return printView(platformPrint ?? (() => window.print()));
}
