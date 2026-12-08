// @vitest-environment jsdom
import "../../design/testing/jsdom-setup";
import { screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { createMockClient } from "../protocol/mock";
import { kernelLikeClient, renderInShell } from "../testing/harness";
import { StrangersSection } from "./strangers-section";

describe("letters from strangers (stage 6.5 §8.2, D699)", () => {
  it("shows the setting, holding them by default; nothing without letters", async () => {
    const mock = createMockClient({ fresh: true, quiet: true });
    const setConfig = vi.fn(async () => undefined);
    const client = kernelLikeClient(mock, {
      contact: { setChecked: vi.fn() } as never,
      workspace: { ...mock.workspace, getConfig: async () => null, setConfig } as never,
    });
    renderInShell(client, <StrangersSection />);
    await waitFor(() => expect(screen.getByText("Letters from strangers")).toBeTruthy());
    expect(screen.getByText("Hold for me to look at")).toBeTruthy();
  });

  it("is not shown where there are no letters", () => {
    const mock = createMockClient({ fresh: true, quiet: true });
    renderInShell(kernelLikeClient(mock, { contact: undefined } as never), <StrangersSection />);
    expect(screen.queryByText("Letters from strangers")).toBeNull();
  });
});
