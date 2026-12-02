// @vitest-environment jsdom
import "../../design/testing/jsdom-setup";
import { fireEvent, screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { createMockClient } from "../protocol/mock";
import type { ViewNode } from "../protocol";
import { kernelLikeClient, renderInShell } from "../testing/harness";
import { ViewNodes } from "./view-nodes";

type Table = Extract<ViewNode, { type: "table" }>;

const node = (over: Partial<Table> = {}): Table => ({
  type: "table",
  id: "orders",
  columns: [
    { key: "name", label: "Name" },
    { key: "state", label: "State" },
  ],
  rows: Array.from({ length: 10 }, (_, i) => [`row ${i + 10}`, "open"]),
  queryParam: "view.q",
  paging: { offset: 10, limit: 10, total: 1234 },
  sortable: ["name"],
  sorts: [{ column: "name", asc: true }],
  filterable: [{ column: "state", operators: ["eq", "empty"], values: [{ value: "open", label: "Open" }, { value: "done", label: "Done" }] }],
  filters: [{ column: "state", op: "eq", value: "open" }],
  ...over,
});

function show(n: Table, params: Record<string, string> = {}) {
  const onParam = vi.fn();
  const client = kernelLikeClient(createMockClient({ fresh: true, quiet: true }), {});
  const r = renderInShell(client, <ViewNodes nodes={[n]} params={params} onParam={onParam} />);
  return { onParam, rerender: (m: Table, p: Record<string, string>) => r.rerender(<ViewNodes nodes={[m]} params={p} onParam={onParam} />) };
}

const asked = (onParam: ReturnType<typeof vi.fn>) => {
  const [name, value] = onParam.mock.calls.at(-1)!;
  expect(name).toBe("view.q");
  return JSON.parse(value as string);
};

describe("a table another system pages, sorts and filters (stage 4.5 §12.1, D563)", () => {
  it("shows which rows these are; next and previous ask for the neighbouring pages, keeping sorts and filters", () => {
    const { onParam } = show(node());
    expect(screen.getByText("11–20 of 1,234")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Next page" }));
    expect(asked(onParam)).toEqual({ offset: 20, sorts: [{ column: "name", asc: true }], filters: [{ column: "state", op: "eq", value: "open" }] });
    fireEvent.click(screen.getByRole("button", { name: "Previous page" }));
    expect(asked(onParam).offset).toBe(0);
  });

  it("the last page (no total: fewer rows than a page) has no next", () => {
    show(node({ paging: { offset: 20, limit: 10 }, rows: [["a", "open"]] }));
    expect(screen.getByText("21–21")).toBeTruthy();
    expect((screen.getByRole("button", { name: "Next page" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("a header the page offers sorts by asking (back to the first page); the rows stay in the order given", () => {
    const { onParam } = show(node());
    fireEvent.click(screen.getByRole("columnheader", { name: /Name/ }));
    expect(asked(onParam)).toMatchObject({ offset: 0, sorts: [{ column: "name", asc: false }] });
    const before = onParam.mock.calls.length;
    fireEvent.click(screen.getByRole("columnheader", { name: /State/ }));
    expect(onParam.mock.calls.length).toBe(before);
    const text = document.body.textContent ?? "";
    expect(text.indexOf("row 10")).toBeLessThan(text.indexOf("row 19"));
  });

  it("filters: each one in words with a remove button; adding one asks with it from the first page", () => {
    const { onParam } = show(node());
    expect(screen.getByText("State is Open")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Remove this filter" }));
    expect(asked(onParam)).toEqual({ offset: 0, sorts: [{ column: "name", asc: true }], filters: [] });
    fireEvent.click(screen.getByRole("button", { name: "Add filter" }));
    const dialog = screen.getByRole("dialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Apply" }));
    // the first comparison needs a value: not ready until one is picked
    expect(asked(onParam).filters).toEqual([]);
  });

  it("while the page has not answered, the old rows stay and the controls wait", () => {
    const n = node();
    const { rerender } = show(n);
    rerender(n, { "view.q": JSON.stringify({ offset: 20, sorts: [{ column: "name", asc: true }], filters: [{ column: "state", op: "eq", value: "open" }] }) });
    expect(screen.getByText("row 10")).toBeTruthy();
    expect((screen.getByRole("button", { name: "Next page" }) as HTMLButtonElement).disabled).toBe(true);
    rerender(node({ paging: { offset: 20, limit: 10, total: 1234 }, rows: [["row 20", "open"]] }), { "view.q": JSON.stringify({ offset: 20, sorts: [{ column: "name", asc: true }], filters: [{ column: "state", op: "eq", value: "open" }] }) });
    expect(screen.getByText("row 20")).toBeTruthy();
    expect((screen.getByRole("button", { name: "Next page" }) as HTMLButtonElement).disabled).toBe(false);
  });

  it("a table without a query is drawn as before", () => {
    show({ type: "table", id: "plain", columns: [{ key: "a", label: "A" }], rows: [["x"]] });
    expect(screen.queryByRole("button", { name: "Next page" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Add filter" })).toBeNull();
  });
});
