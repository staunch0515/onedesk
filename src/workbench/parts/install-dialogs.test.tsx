// @vitest-environment jsdom
import "../../design/testing/jsdom-setup";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { InstallPreview } from "../protocol";
import { createMockClient } from "../protocol/mock";
import { kernelLikeClient, renderInShell } from "../testing/harness";
import { InstallDialogs, inspectFolder, startInstall } from "./install-dialogs";

const preview = (over: Partial<InstallPreview> = {}): InstallPreview => ({
  valid: true,
  id: "org.example.web",
  version: "0.2.0",
  fingerprint: "fp-web-2",
  name: "Web tool",
  description: "Calls web services",
  icon: "globe",
  author: "Example",
  permissions: [
    { id: "network", detail: "api.example.com", granted: false, required: true },
    { id: "files", detail: "", granted: false, required: false },
  ],
  installed: ["0.1.0"],
  addedPermissions: ["network"],
  provides: { kinds: [], actions: [], trees: [], resultTabs: [], other: [] },
  ...over,
});

function setup(p: InstallPreview, pick?: () => Promise<string | null>, pickPackage?: () => Promise<string | null>) {
  const app = { inspectPlugin: vi.fn(async () => p), installPlugin: vi.fn(async () => ({ plugin: p.id, version: p.version })), removePlugin: vi.fn(async () => undefined) };
  const confirmPermissions = vi.fn(async () => undefined);
  const base = kernelLikeClient(createMockClient({ fresh: true, quiet: true }), { app });
  const client = { ...base, platform: pick || pickPackage ? { pickFolder: pick, pickPackageFile: pickPackage } : undefined, plugin: { ...base.plugin, confirmPermissions } };
  const { store } = renderInShell(client, <InstallDialogs />);
  return { app, confirmPermissions, store, client };
}

describe("install flow: signatures (stage 1 §4.7)", () => {
  it("names the publisher, says how it stands to the installed versions, and sends back the key it showed", async () => {
    const signing = { status: "valid", publicKey: "ab".repeat(32), fingerprint: "AAAA BBBB", name: "Zhang", known: "self" };
    const { app, store, client } = setup(preview({ signing, publisher: "same" }));
    await act(async () => inspectFolder(client, store, "/pkg"));
    expect(await screen.findByText("Publisher: you (AAAA BBBB)")).toBeTruthy();
    expect(screen.getByText("The same publisher as the versions already installed.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Install" }));
    await waitFor(() => expect(app.installPlugin).toHaveBeenCalledWith("/pkg", "org.example.web", "0.2.0", "fp-web-2", { publicKey: "ab".repeat(32), request: undefined }));
  });

  it("warns about a package nobody signed, and says why a refused one cannot be installed", async () => {
    const { store, client } = setup(preview({ signing: { status: "unsigned" }, publisher: "unsigned" }));
    await act(async () => inspectFolder(client, store, "/pkg"));
    expect(await screen.findByText("Not signed.")).toBeTruthy();
    act(() => store.set({ install: null }));
    const refused = preview({ valid: false, signing: { status: "valid", publicKey: "cd".repeat(32), fingerprint: "CCCC", name: "X", known: "unknown" }, problem: { code: "invalid", params: { reason: "otherPublisher", name: "Zhang", fingerprint: "AAAA BBBB" } } });
    act(() => store.set({ install: { stage: "preview", folder: "/pkg", preview: refused } }));
    expect(await screen.findByText(/signed by Zhang \(AAAA BBBB\) are installed/)).toBeTruthy();
    expect((screen.getByRole("button", { name: "Install" }) as HTMLButtonElement).disabled).toBe(true);
  });
});

describe("install flow", () => {
  it("lists every permission, marks the new one, and installs then confirms on Install", async () => {
    const { app, confirmPermissions, store, client } = setup(preview());
    await act(async () => inspectFolder(client, store, "/pkg"));
    expect(await screen.findByText("Install Web tool?")).toBeTruthy();
    expect(screen.getByText("Network access")).toBeTruthy();
    expect(screen.getByText("api.example.com")).toBeTruthy();
    expect(screen.getByText("Files in granted folders")).toBeTruthy();
    expect(screen.getAllByText("New")).toHaveLength(1);
    expect(app.installPlugin).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Install" }));
    // What was seen goes back with the request; the main process records the confirmation itself.
    await waitFor(() => expect(app.installPlugin).toHaveBeenCalledWith("/pkg", "org.example.web", "0.2.0", "fp-web-2", { publicKey: undefined, request: undefined }));
    expect(confirmPermissions).not.toHaveBeenCalled();
    await waitFor(() => expect(store.get().install).toBeNull());
  });

  it("closes with a warning when the install result carries one (the automatic switch failed)", async () => {
    const { app, store, client } = setup(preview());
    app.installPlugin.mockResolvedValueOnce({ plugin: "org.example.web", version: "0.2.0", warning: { code: "pluginError", params: { reason: "migrateFailed" } } } as never);
    await act(async () => inspectFolder(client, store, "/pkg"));
    fireEvent.click(await screen.findByRole("button", { name: "Install" }));
    await waitFor(() => expect(store.get().install).toBeNull());
    expect(app.installPlugin).toHaveBeenCalledTimes(1);
  });

  it("explains a refused package and cannot be confirmed", async () => {
    const bad = preview({ valid: false, problem: { code: "invalid", params: { reason: "schema" } }, permissions: [] });
    const { app, store, client } = setup(bad);
    await act(async () => inspectFolder(client, store, "/bad"));
    expect(await screen.findByText("This package cannot be installed")).toBeTruthy();
    expect(screen.getByText("The package was refused")).toBeTruthy();
    expect((screen.getByRole("button", { name: "Install" }) as HTMLButtonElement).disabled).toBe(true);
    expect(app.installPlugin).not.toHaveBeenCalled();
  });

  it("asks for a path in the browser and inspects it; the desktop dialog goes straight to the preview", async () => {
    const { app, store, client } = setup(preview());
    await act(async () => startInstall(client, store, { fail: () => undefined }));
    expect(store.get().install).toEqual({ stage: "path" });
    const input = await screen.findByPlaceholderText("/Users/…");
    fireEvent.change(input, { target: { value: "/Users/me/pkg" } });
    fireEvent.click(screen.getByRole("button", { name: "Look inside" }));
    await waitFor(() => expect(app.inspectPlugin).toHaveBeenCalledWith("/Users/me/pkg"));
    const desktop = setup(preview(), async () => "/picked");
    await act(async () => startInstall(desktop.client, desktop.store, { fail: () => undefined }, "folder"));
    expect(desktop.app.inspectPlugin).toHaveBeenCalledWith("/picked");
  });

  it("D456: on the desktop, Install a plugin picks a package file; a platform without that picker asks for a path", async () => {
    const desktop = setup(preview(), async () => "/picked-folder", async () => "/Users/me/org.example.web-0.2.0.odplugin");
    await act(async () => startInstall(desktop.client, desktop.store, { fail: () => undefined }));
    expect(desktop.app.inspectPlugin).toHaveBeenCalledWith("/Users/me/org.example.web-0.2.0.odplugin");
    const older = setup(preview(), async () => "/picked-folder");
    await act(async () => startInstall(older.client, older.store, { fail: () => undefined }));
    expect(older.store.get().install).toEqual({ stage: "path" });
  });
});
