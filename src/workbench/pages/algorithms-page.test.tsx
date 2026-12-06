// @vitest-environment jsdom
import "../../design/testing/jsdom-setup";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { AlgorithmsView } from "../protocol/generated";
import { createMockClient } from "../protocol/mock";
import { kernelLikeClient, renderInShell } from "../testing/harness";
import type { TabState } from "../state/store";
import { ALGORITHMS_TARGET, AlgorithmsPage } from "./algorithms-page";

const tab: TabState = { id: "t1", target: ALGORITHMS_TARGET, title: "", icon: "lock", pinned: false, envId: null, params: {} };

describe("the signature methods (7-5 §8.5)", () => {
  it("shows each lock, accepts a loosening only when asked, and only stops a lock", async () => {
    let view: AlgorithmsView = {
      items: [
        { name: "ed25519", kind: "sign", status: "verifyOnly", since: 1_800_000_000_000, mine: false },
        { name: "sha256", kind: "hash", status: "inUse", since: 0, mine: false },
      ],
      loosened: ["ed25519"],
      log: [],
      rootKeys: ["ed25519", "test-dup"],
    };
    const algorithms = vi.fn(async () => view);
    const algorithmsAccept = vi.fn(async () => (view = { ...view, loosened: [] }));
    const algorithmsTighten = vi.fn(async () => view);
    const client = kernelLikeClient(createMockClient({ fresh: true, quiet: true }), { identity: { algorithms, algorithmsAccept, algorithmsTighten } as never });
    renderInShell(client, <AlgorithmsPage tab={tab} />);
    expect(await screen.findByText("sha256")).toBeTruthy();
    expect(screen.getByText("Digests")).toBeTruthy();
    expect(screen.getByText("ed25519, test-dup")).toBeTruthy();
    expect(screen.getByText(/puts back in use: ed25519/)).toBeTruthy();
    expect(algorithmsAccept).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Accept" }));
    await waitFor(() => expect(algorithmsAccept).toHaveBeenCalled());
    await waitFor(() => expect(screen.queryByText(/puts back in use/)).toBeNull());
    // A lock already only checked cannot be switched back; one in use can be stopped.
    const switches = screen.getAllByRole("switch", { name: "Stop using it now" });
    expect((switches[0] as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(switches[1]!);
    await waitFor(() => expect(algorithmsTighten).toHaveBeenCalledWith("sha256", "verifyOnly", expect.any(Number)));
  });
});
