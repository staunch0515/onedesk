import { describe, expect, it } from "vitest";
import { treeBadge } from "./side-panel";

describe("tree badges", () => {
  it("a run's status in the runs tree is said in words; other badges stay as they are", () => {
    const t = (k: string) => `<${k}>`; // any key
    expect(treeBadge("runs", "success", t)).toBe("<run.success>");
    expect(treeBadge("runs", "error", t)).toBe("<run.error>");
    expect(treeBadge("runs", "running", t)).toBe("<run.running>");
    expect(treeBadge("runs", "cancelled", t)).toBe("<run.cancelled>");
    expect(treeBadge("runs", "3", t)).toBe("3");
    expect(treeBadge("plugins", "success", t)).toBe("success");
    expect(treeBadge("runs", undefined, t)).toBeUndefined();
  });
});
