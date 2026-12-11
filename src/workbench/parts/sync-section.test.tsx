// @vitest-environment jsdom
import "../../design/testing/jsdom-setup";
import { screen, waitFor } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { SyncStatus } from "../protocol/generated";
import { createMockClient } from "../protocol/mock";
import { kernelLikeClient, renderInShell } from "../testing/harness";
import { SyncSection } from "./sync-section";

const joining: SyncStatus = { joining: true, boxKinds: [{ kind: "org.onedesk.box.folder:box", plugin: "org.onedesk.box.folder", label: "Folder" }], boxes: [], units: [], devices: [], missingKinds: [], handOffs: [] };

function setup(status: SyncStatus, person: boolean) {
  const base = createMockClient({ fresh: true, quiet: true });
  const client = kernelLikeClient(base, {
    sync: { status: async () => status, join: async () => ({}), pairStart: async () => ({ check: "", device: "" }) },
    identity: { get: async () => (person ? { person: { name: "Me" } } : {}) },
  } as never);
  renderInShell(client, <SyncSection />);
}

/** Stage 5 §25.14 item 5: the "join from the sync box" section. */
describe("joining from the sync box", () => {
  it("logged in already: only the folder is left to choose, no 'log in first'", async () => {
    setup(joining, true);
    await waitFor(() => expect(screen.getByText("Choose the same folder your other computer uses.")).toBeTruthy());
    expect(screen.queryByText(/first/)).toBeNull();
  });

  it("names the identity page's own button when it does say to log in first", async () => {
    const { enUS } = await import("../i18n/en-US");
    expect(enUS["sync.joinHelp"]).toContain(`(Settings → ${enUS["identity.title"]} → ${enUS["identity.join"]})`);
    const { DEMO_LANGUAGES } = await import("../i18n/lang-files");
    for (const locale of ["zh-CN", "ja-JP"]) {
      const lang = DEMO_LANGUAGES.find((l) => l.locale === locale)!.texts;
      expect(lang["sync.joinHelp"], locale).toContain(lang["identity.join"]);
      expect(lang["sync.joinHelpSignedIn"], locale).toBeTruthy();
    }
  });

  it("a join going on by itself, and one waiting for its keys, say so", async () => {
    setup({ ...joining, joinKind: "org.onedesk.box.folder:box" }, true);
    await waitFor(() => expect(screen.getByText("Joining goes on by itself; this page shows everything once it is done.")).toBeTruthy());
  });

  it("waiting for the keys after the workspace opened again", async () => {
    setup({ ...joining, joinKind: "org.onedesk.box.folder:box", joinWaiting: "key" }, true);
    await waitFor(() => expect(screen.getByText(/Waiting for your other computer to give this one its keys/)).toBeTruthy());
    expect(screen.getByRole("button", { name: "Try again" })).toBeTruthy();
  });
});

/** 8-0 §8.4, §9.3: the box's encryption in one line on the status page. */
describe("the box's encryption", () => {
  const inUse = (encryption: SyncStatus["encryption"]): SyncStatus => ({ ...joining, joining: false, boxId: "b1", lastAt: 1, lastOk: true, encryption });
  const base = { newest: "xwing-hkdf-sha256-chacha20poly1305", waiting: [], leftOut: [], oldFiles: 0, oldBytes: 0, reencryptOff: false };

  it("waits for a computer to update, and says which", async () => {
    setup(inUse({ ...base, waiting: ["Old laptop"] }), true);
    await waitFor(() => expect(screen.getByText("Encryption: waiting for “Old laptop” to update OneDesk before the box moves to the new method.")).toBeTruthy());
    expect(screen.getByText("Encrypt old files again when idle")).toBeTruthy();
  });

  it("old files left with re-encrypting off, and a computer left out as a warning", async () => {
    setup(inUse({ ...base, oldFiles: 3, oldBytes: 30, reencryptOff: true, rekeyedAt: 1 }), true);
    await waitFor(() => expect(screen.getByText("Encryption: 3 old file(s) (1 MB) still use the old method (encrypting them again is off).")).toBeTruthy());
    expect(screen.getByText(/cloud drive's trash/)).toBeTruthy();
  });

  it("a computer left out is a warning", async () => {
    setup(inUse({ ...base, leftOut: ["Old laptop"] }), true);
    await waitFor(() => expect(screen.getByText("“Old laptop” must update OneDesk to go on syncing: the old encryption method is stopped.")).toBeTruthy());
  });
});
