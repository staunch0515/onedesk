// @vitest-environment jsdom
import "../../design/testing/jsdom-setup";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { createMockClient } from "../protocol/mock";
import { kernelLikeClient, renderInShell } from "../testing/harness";
import { AttachmentField, BlobScope, attachmentsOf, factsOf } from "./blobs";

const pdf = { blob: "b1", name: "bill.pdf", type: "application/pdf", size: 2048 };

function setup(value: unknown, readOnly = false) {
  const base = createMockClient({ fresh: true, quiet: true });
  const put = vi.fn(async () => ({ blob: "b2", type: "text/csv", size: 10 }));
  const save = vi.fn(async () => undefined);
  const onChange = vi.fn();
  const client = kernelLikeClient(base, {
    blob: { put, read: async () => ({ type: "application/pdf", data: "" }), save },
    platform: { pickSaveFile: async (name?: string) => `/Users/me/${name}` },
  } as never);
  renderInShell(
    client,
    <BlobScope.Provider value="r1">
      <AttachmentField label="Originals" accept="file" value={value} readOnly={readOnly} onChange={onChange} />
    </BlobScope.Provider>,
  );
  return { put, save, onChange };
}

describe("attachment fields that take files (D574)", () => {
  it("reads one file or a list", () => {
    expect(attachmentsOf(pdf)).toEqual([pdf]);
    expect(attachmentsOf([pdf, { x: 1 }])).toEqual([pdf]);
    expect(attachmentsOf(null)).toEqual([]);
    expect(factsOf(pdf)).toBe("PDF · 2.0 KB");
  });

  it("lists the files, saves one where the user says, removes one", async () => {
    const { save, onChange } = setup([pdf]);
    expect(screen.getByText("bill.pdf")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Save as…: bill.pdf" }));
    await waitFor(() => expect(save).toHaveBeenCalledWith("b1", "r1", "/Users/me/bill.pdf"));
    fireEvent.click(screen.getByRole("button", { name: "Remove: bill.pdf" }));
    expect(onChange).toHaveBeenCalledWith([]);
  });

  it("adds a dropped document with its name", async () => {
    const { put, onChange } = setup([pdf]);
    const file = new File(["a,b\n1,2\n"], "rows.csv", { type: "text/csv" });
    fireEvent.drop(screen.getByRole("group", { name: "Originals" }), { dataTransfer: { files: [file] } });
    await waitFor(() => expect(onChange).toHaveBeenCalled());
    expect(put).toHaveBeenCalledWith(expect.objectContaining({ name: "rows.csv" }));
    expect(onChange.mock.calls[0]?.[0]).toEqual([pdf, { blob: "b2", name: "rows.csv", type: "text/csv", size: 10 }]);
  });

  it("read-only: saving only", () => {
    setup([pdf], true);
    expect(screen.getByRole("button", { name: "Save as…: bill.pdf" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Remove: bill.pdf" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Add a file…" })).toBeNull();
  });
});
