import { describe, expect, it } from "vitest";
import type { ViewField, ViewNode } from "../protocol";
import { applyPageParams, runParams, tableQueries, viewParams } from "./run-params";

const field = (name: string, envValue?: string): ViewField => ({ name, label: name, kind: "text", param: true, envValue });

describe("runParams", () => {
  it("sends only what the user entered on kernel pages, not the environment's placeholder", () => {
    expect(runParams([field("a", "from-env"), field("b", "env-b"), field("c")], { b: "mine" }, true)).toEqual({ b: "mine" });
  });

  it("keeps the displayed value for demo pages", () => {
    expect(runParams([field("a", "from-env"), field("b")], {}, false)).toEqual({ a: "from-env", b: "" });
  });
});

describe("tableQueries (D566)", () => {
  it("a run gets what a paged table holds, and no other view state", () => {
    const view = [
      { type: "table", id: "t", columns: [], rows: [], queryParam: "view.q0", paging: { offset: 0, limit: 20 } },
      { type: "table", id: "plain", columns: [], rows: [] },
    ] as unknown as ViewNode[];
    const entered = { "view.q0": '{"offset":20,"sorts":[],"filters":[]}', "view.mode": "edit", note: "x" };
    expect(tableQueries(view, entered)).toEqual({ "view.q0": '{"offset":20,"sorts":[],"filters":[]}' });
    expect(tableQueries(view, {})).toEqual({});
  });
});

describe("applyPageParams", () => {
  it("applies only keys of the page's own param fields and drops the rest", () => {
    expect(applyPageParams([field("pick"), field("other")], { pick: "/a", other: "x" }, { pick: "", stray: "y", "body.text": "z" })).toEqual({ pick: "", other: "x" });
  });

  it("clears with an empty string, ignores non-strings, and returns null when nothing applies", () => {
    expect(applyPageParams([field("pick")], { pick: "/a" }, { pick: "" })).toEqual({ pick: "" });
    expect(applyPageParams([field("pick")], { pick: "/a" }, { pick: 3 as unknown as string })).toBeNull();
    expect(applyPageParams([field("pick")], { pick: "/a" }, { stray: "y" })).toBeNull();
    expect(applyPageParams([field("pick")], {}, undefined)).toBeNull();
  });
});

describe("view state (D467)", () => {
  it("a page event may set view.<x> keys without a field; overly long values and a bare prefix are dropped", () => {
    expect(applyPageParams([], { a: "1" }, { "view.mode": "read" })).toEqual({ a: "1", "view.mode": "read" });
    expect(applyPageParams([], {}, { "view.": "x", "view.big": "x".repeat(1001) })).toBeNull();
  });

  it("view state goes back to the page but never to a run", () => {
    const entered = { "view.mode": "read", city: "Paris" };
    expect(viewParams(entered)).toEqual({ "view.mode": "read" });
    expect(runParams([field("city")], entered, true)).toEqual({ city: "Paris" });
  });
});
