import { describe, expect, it } from "vitest";
import { columnWidths, textUnits } from "./column-widths";

describe("columnWidths", () => {
  it("sizes each column by its longest header or cell, within bounds", () => {
    const w = columnWidths(["Date", "State", "Note"], [["2026-12-04", "Reversed by CK-2026-0002", "x".repeat(200)], ["2026-12-03", "Kept", null]]);
    expect(w[0]).toBe(10 * 8 + 24);
    expect(w[1]).toBe(24 * 8 + 24);
    expect(w[2]).toBe(360);
  });
  it("gives a short column the least width", () => {
    expect(columnWidths(["#"], [[1], [2]])).toEqual([72]);
  });
  it("leaves a header room for its sort arrow", () => {
    expect(columnWidths(["Amount"], [["5"]])).toEqual([6 * 8 + 24 + 16]);
  });
  it("counts a CJK character as two letters", () => {
    expect(textUnits("留存")).toBe(4);
    expect(textUnits("CK-1")).toBe(4);
  });
});
