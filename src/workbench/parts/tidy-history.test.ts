import { describe, expect, it } from "vitest";
import { sizeText } from "./tidy-history";

describe("sizeText", () => {
  it("says bytes in the nearest unit, one decimal below ten", () => {
    expect(sizeText(0)).toBe("0 B");
    expect(sizeText(900)).toBe("900 B");
    expect(sizeText(1700)).toBe("1.7 KB");
    expect(sizeText(33 * 1024)).toBe("33 KB");
    expect(sizeText(500 * 1024 ** 2)).toBe("500 MB");
    expect(sizeText(1.5 * 1024 ** 3)).toBe("1.5 GB");
    expect(sizeText(3 * 1024 ** 4)).toBe("3072 GB");
  });
});
