import { describe, expect, it } from "vitest";
import { awayText } from "./ref-away";
import type { RefInfo } from "../protocol";

const t = ((key: string, p?: Record<string, unknown>) => `${key}${p ? JSON.stringify(p) : ""}`) as Parameters<typeof awayText>[0];
const ref = (away?: RefInfo["away"]) => ({ text: "Rates", state: "missing", away }) as unknown as RefInfo;

describe("awayText (D826)", () => {
  it("falls back to the plain hint without a description", () => {
    expect(awayText(t, ref())).toBe('refs.missingHint{"text":"Rates"}');
  });
  it("names the target alone when the package said only its name", () => {
    expect(awayText(t, ref({ name: "Rates" }))).toBe('refs.awayName{"name":"Rates"}');
  });
  it("says the book, its publisher and its edition", () => {
    const s = awayText(t, ref({ name: "Rates", title: "Tax", publisherName: "Lee", edition: 2 }));
    expect(s.startsWith("refs.awayEdition")).toBe(true);
    expect(s).toContain("refs.awayBookBy");
    expect(s).toContain('"edition":2');
  });
});
