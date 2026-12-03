import type { OutputCell } from "../protocol";

/** Rows looked at: enough to see what a column holds, cheap for a big table. */
const SAMPLE = 200;
/** About one Latin letter at the grid's text size; a CJK character counts as two. */
const CHAR = 8;
/** The cell's padding on both sides. */
const PAD = 24;
/** A header's sort arrow beside its label. */
const SORT = 16;
const MIN = 72;
const MAX = 360;

/** Width of a text in "letters": wide (CJK, full-width) characters count as two. */
export function textUnits(s: string): number {
  let n = 0;
  for (const ch of s) n += /[ᄀ-ᅟ⺀-꓏가-힣豈-﫿︰-﹏＀-｠￠-￦]/u.test(ch) ? 2 : 1;
  return n;
}

/**
 * Default widths of a page table's columns from what they hold (stage 6, the register's State column cut off at
 * 1440 wide): each column as wide as its longest header or cell among the first rows, within bounds. The user can
 * still drag them.
 */
export function columnWidths(labels: string[], rows: OutputCell[][]): number[] {
  const sample = rows.slice(0, SAMPLE);
  return labels.map((label, i) => {
    let units = 0;
    for (const r of sample) {
      const v = r[i];
      if (v !== null && v !== undefined) units = Math.max(units, textUnits(String(v)));
    }
    return Math.min(MAX, Math.max(MIN, units * CHAR + PAD, textUnits(label) * CHAR + PAD + SORT));
  });
}
