// @vitest-environment jsdom
import "../../design/testing/jsdom-setup";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { PageDescriptor } from "../protocol";
import type { AppIdentity } from "../protocol/generated";
import { createMockClient } from "../protocol/mock";
import { kernelLikeClient, renderInShell } from "../testing/harness";
import type { TabState } from "../state/store";
import { ContactPage, IDENTITY_TARGET, IdentityPage } from "./identity-page";

const tab: TabState = { id: "t1", target: IDENTITY_TARGET, title: "", icon: "fingerprint", pinned: false, envId: null, params: {} };
const FP = "38CD CCC6 92DE 4055 3D82 EC04 13A2 A8EE";

/** A person as the main process says it (stage 2). */
function person(name: string, custodian = true): AppIdentity {
  return {
    person: { name, org: "", fingerprint: FP, publicKey: "ab".repeat(32), number: "K7Q2M4XH", pendingUpload: false, custodian, recoveryConfirmed: false, devices: [{ id: "D1", name: "This Mac", since: 1_700_000_000_000, thisOne: true }], previous: [] },
    waiting: false,
    upgrade: false,
    revoked: false,
    orgs: [],
    registry: "",
  };
}

const groups = Array.from({ length: 13 }, (_, i) => `G${String(i).padStart(2, "0")}X${i % 10}`);

describe("my identity (stage 2)", () => {
  it("is got with a name, shows the recovery card to copy (two groups typed back), then its number and fingerprint", async () => {
    let id: AppIdentity = { waiting: false, upgrade: false, revoked: false, orgs: [], registry: "" };
    const identity = {
      get: vi.fn(async () => id),
      workspace: vi.fn(async () => ({ ownerIsMe: true })),
      create: vi.fn(async (p: { name: string }) => (id = person(p.name))),
      recoveryCode: vi.fn(async () => ({ name: "Teacher Zhang", number: "K7Q2M4XH", fingerprint: FP, groups, madeAt: 1 })),
      recoveryConfirm: vi.fn(async () => ({ ok: true })),
      exportCard: vi.fn(async () => undefined),
      loginRequests: vi.fn(async () => []),
    };
    renderInShell(kernelLikeClient(createMockClient({ fresh: true, quiet: true }), { identity: identity as never, contact: { importCard: vi.fn(), addCard: vi.fn(), confirmRotation: vi.fn(), setChecked: vi.fn(), exportCard: vi.fn() } }), <IdentityPage tab={tab} />);
    const make = await screen.findByRole("button", { name: "Get an identity" });
    expect((make as HTMLButtonElement).disabled).toBe(true);
    fireEvent.change(screen.getByRole("textbox", { name: "Name" }), { target: { value: "Teacher Zhang" } });
    fireEvent.click(make);
    await waitFor(() => expect(identity.create).toHaveBeenCalledWith({ name: "Teacher Zhang", org: "", deviceName: "This Mac" }));
    // The recovery card: 13 groups; “copied” asks for two of them back.
    const card = await screen.findByRole("dialog");
    expect(card.textContent).toContain(groups[12]);
    fireEvent.click(within(card).getByRole("button", { name: "I have copied it" }));
    const asked = within(await screen.findByRole("dialog")).getAllByText(/^Group \d+$/).map((l) => Number(l.textContent!.slice(6)));
    const fields = within(screen.getByRole("dialog")).getAllByRole("textbox");
    expect(asked.every((n) => n >= 1 && n <= 13)).toBe(true);
    fields.forEach((f, i) => fireEvent.change(f, { target: { value: groups[asked[i]! - 1]!.toLowerCase() } }));
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Check" }));
    await waitFor(() => expect(identity.recoveryConfirm).toHaveBeenCalled());
    expect(await screen.findByText(FP)).toBeTruthy();
    expect(screen.getByText("K7Q2M4XH")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Export identity card" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.change(within(dialog).getByRole("textbox", { name: "File path" }), { target: { value: "/tmp/zhang.odid" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Use" }));
    await waitFor(() => expect(identity.exportCard).toHaveBeenCalledWith("/tmp/zhang.odid"));
  });

  it("upgrades an identity from before: several keys — one is picked, the name kept, the recovery card copied", async () => {
    let id: AppIdentity = { waiting: false, upgrade: true, revoked: false, orgs: [], registry: "" };
    const identity = {
      get: vi.fn(async () => id),
      workspace: vi.fn(async () => ({ ownerIsMe: false, legacy: { name: "Old Zhang", org: "School", publicKey: "ab", fingerprint: "AAAA", createdAt: 1 } })),
      upgradePlan: vi.fn(async () => ({ keys: [{ fingerprint: "AAAA 1111", workspaces: ["Home"] }, { fingerprint: "BBBB 2222", workspaces: ["Work", "Lab"] }] })),
      upgradePrepare: vi.fn(async (root: string) => ({ name: "", fingerprint: root, groups, madeAt: 1 })),
      upgrade: vi.fn(async () => (id = person("Old Zhang"))),
      loginRequests: vi.fn(async () => []),
    };
    renderInShell(kernelLikeClient(createMockClient({ fresh: true, quiet: true }), { identity: identity as never }), <IdentityPage tab={tab} />);
    fireEvent.click(await screen.findByRole("button", { name: "Upgrade now" }));
    const dialog = await screen.findByRole("dialog");
    expect(await within(dialog).findByText("Which one is you")).toBeTruthy();
    expect((within(dialog).getByRole("textbox", { name: "Name" }) as HTMLInputElement).value).toBe("Old Zhang");
    fireEvent.click(within(dialog).getByRole("button", { name: "Next" }));
    await waitFor(() => expect(identity.upgradePrepare).toHaveBeenCalledWith("AAAA 1111"));
    const card = await screen.findByRole("dialog", { name: "Your recovery card" });
    // Upgrading: the card must be copied (no “copy later”).
    expect(within(card).queryByRole("button", { name: "Copy later" })).toBeNull();
    fireEvent.click(within(card).getByRole("button", { name: "I have copied it" }));
    const asked = within(await screen.findByRole("dialog")).getAllByText(/^Group \d+$/).map((l) => Number(l.textContent!.slice(6)));
    within(screen.getByRole("dialog")).getAllByRole("textbox").forEach((f, i) => fireEvent.change(f, { target: { value: groups[asked[i]! - 1] } }));
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Check" }));
    await waitFor(() => expect(identity.upgrade).toHaveBeenCalledWith(expect.objectContaining({ root: "AAAA 1111", name: "Old Zhang", org: "School" })));
  });

  it("never shows the words of the machinery (stage 2 §1)", async () => {
    const identity = { get: vi.fn(async () => person("Zhang")), workspace: vi.fn(async () => ({ ownerIsMe: true })), loginRequests: vi.fn(async () => []) };
    renderInShell(kernelLikeClient(createMockClient({ fresh: true, quiet: true }), { identity: identity as never }), <IdentityPage tab={tab} />);
    expect(await screen.findByText(FP)).toBeTruthy();
    const text = document.body.textContent ?? "";
    for (const w of ["root key", "certificate", "revocation note", "key change"]) expect(text.toLowerCase()).not.toContain(w);
  });
});

describe("a contact (D487 §33)", () => {
  it("is marked checked only after confirming the fingerprint was compared", async () => {
    let checked = false;
    const res = () => ({ id: "c1", kind: "core:contact", kindLabel: "core:contact", icon: "id-card", tree: "contacts", parentId: null, description: "", tags: [], location: [], state: "ok", origin: "original", rev: 1, name: "Teacher Zhang", body: { fingerprint: FP, org: "School", checked, source: "card", card: {} } });
    const setChecked = vi.fn(async (_id: string, on: boolean) => void (checked = on));
    const mock = createMockClient({ fresh: true, quiet: true });
    const client = kernelLikeClient(mock, { contact: { importCard: vi.fn(), addCard: vi.fn(), confirmRotation: vi.fn(), setChecked, exportCard: vi.fn() }, resource: { ...mock.resource, get: async () => res() as never } });
    const descriptor = { target: "resource:c1", title: "Teacher Zhang", icon: "id-card", found: true, state: "ok", breadcrumb: [], page: "contact", view: [], actions: [], resultTabs: [], usesEnv: false, hasInfo: true, readOnly: true, recompute: false, values: {}, autosave: false, resourceId: "c1" } as unknown as PageDescriptor;
    renderInShell(client, <ContactPage tab={{ ...tab, target: "resource:c1" }} descriptor={descriptor} />);
    expect(await screen.findByText(FP)).toBeTruthy();
    expect(screen.getAllByText("Not checked").length).toBeGreaterThan(0);
    fireEvent.click(screen.getByRole("switch", { name: "I have checked this fingerprint" }));
    const dialog = await screen.findByRole("dialog");
    expect(dialog.textContent).toContain(FP);
    expect(setChecked).not.toHaveBeenCalled();
    fireEvent.click(within(dialog).getByRole("button", { name: "Yes, it is the same" }));
    await waitFor(() => expect(setChecked).toHaveBeenCalledWith("c1", true));
  });

  it("shows the new keys remembered for them, which only the user forgets, after confirming (7-5 §7)", async () => {
    let rootKeys: string[] | undefined = ["test-dup:AAAA"];
    const res = () => ({ id: "c1", kind: "core:contact", kindLabel: "core:contact", icon: "id-card", tree: "contacts", parentId: null, description: "", tags: [], location: [], state: "ok", origin: "original", rev: 1, name: "Teacher Zhang", body: { fingerprint: FP, checked: true, source: "card", card: {}, ...(rootKeys ? { rootKeys } : {}) } });
    const clearRootKeys = vi.fn(async () => void (rootKeys = undefined));
    const mock = createMockClient({ fresh: true, quiet: true });
    const client = kernelLikeClient(mock, { contact: { importCard: vi.fn(), addCard: vi.fn(), confirmRotation: vi.fn(), setChecked: vi.fn(), exportCard: vi.fn(), clearRootKeys }, resource: { ...mock.resource, get: async () => res() as never } });
    const descriptor = { target: "resource:c1", title: "Teacher Zhang", icon: "id-card", found: true, state: "ok", breadcrumb: [], page: "contact", view: [], actions: [], resultTabs: [], usesEnv: false, hasInfo: true, readOnly: true, recompute: false, values: {}, autosave: false, resourceId: "c1" } as unknown as PageDescriptor;
    renderInShell(client, <ContactPage tab={{ ...tab, target: "resource:c1" }} descriptor={descriptor} />);
    expect(await screen.findByText("test-dup:AAAA")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Forget these keys…" }));
    const dialog = await screen.findByRole("dialog");
    expect(clearRootKeys).not.toHaveBeenCalled();
    fireEvent.click(within(dialog).getByRole("button", { name: "Forget" }));
    await waitFor(() => expect(clearRootKeys).toHaveBeenCalledWith("c1"));
    await waitFor(() => expect(screen.queryByText("test-dup:AAAA")).toBeNull());
  });

  it("shows a new key waiting to be checked, by its fingerprint, and accepts it with one button (D808)", async () => {
    const PFP = "1389 1DE2 F1F3 4889 30AB C6F8 71E8 99E2";
    let rootKeysPending: { key: string; fingerprint: string }[] | undefined = [{ key: "test-dup:AAAA", fingerprint: PFP }];
    const res = () => ({ id: "c1", kind: "core:contact", kindLabel: "core:contact", icon: "id-card", tree: "contacts", parentId: null, description: "", tags: [], location: [], state: "ok", origin: "original", rev: 1, name: "Teacher Zhang", body: { fingerprint: FP, checked: true, source: "card", card: {}, ...(rootKeysPending ? { rootKeysPending } : {}) } });
    const acceptRootKeys = vi.fn(async () => void (rootKeysPending = undefined));
    const mock = createMockClient({ fresh: true, quiet: true });
    const client = kernelLikeClient(mock, { contact: { importCard: vi.fn(), addCard: vi.fn(), confirmRotation: vi.fn(), setChecked: vi.fn(), exportCard: vi.fn(), acceptRootKeys }, resource: { ...mock.resource, get: async () => res() as never } });
    const descriptor = { target: "resource:c1", title: "Teacher Zhang", icon: "id-card", found: true, state: "ok", breadcrumb: [], page: "contact", view: [], actions: [], resultTabs: [], usesEnv: false, hasInfo: true, readOnly: true, recompute: false, values: {}, autosave: false, resourceId: "c1" } as unknown as PageDescriptor;
    renderInShell(client, <ContactPage tab={{ ...tab, target: "resource:c1" }} descriptor={descriptor} />);
    expect(await screen.findByText(PFP)).toBeTruthy();
    expect(screen.getByText(/before accepting it/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Accept this key" }));
    await waitFor(() => expect(acceptRootKeys).toHaveBeenCalledWith("c1"));
    await waitFor(() => expect(screen.queryByText(PFP)).toBeNull());
  });

  it("says why a key change signed only with retired locks was not asked about (D811)", async () => {
    const OLD = "5647 5AA7 5463 474C 0285 DF5D BF2B CAB7";
    const res = () => ({ id: "c1", kind: "core:contact", kindLabel: "core:contact", icon: "id-card", tree: "contacts", parentId: null, description: "", tags: [], location: [], state: "ok", origin: "original", rev: 1, name: "Teacher Zhang", body: { fingerprint: FP, checked: false, source: "card", card: {}, rotationUnproven: OLD } });
    const mock = createMockClient({ fresh: true, quiet: true });
    const client = kernelLikeClient(mock, { contact: { importCard: vi.fn(), addCard: vi.fn(), confirmRotation: vi.fn(), setChecked: vi.fn(), exportCard: vi.fn() }, resource: { ...mock.resource, get: async () => res() as never } });
    const descriptor = { target: "resource:c1", title: "Teacher Zhang", icon: "id-card", found: true, state: "ok", breadcrumb: [], page: "contact", view: [], actions: [], resultTabs: [], usesEnv: false, hasInfo: true, readOnly: true, recompute: false, values: {}, autosave: false, resourceId: "c1" } as unknown as PageDescriptor;
    renderInShell(client, <ContactPage tab={{ ...tab, target: "resource:c1" }} descriptor={descriptor} />);
    expect(await screen.findByText(new RegExp(`replaces the keys of ${OLD}.*retired`))).toBeTruthy();
  });
});

describe("members of an organisation (stage 7 §13, D740)", () => {
  it("the holder of the seal lists, gives, hands over and revokes memberships; a member takes one from a file", async () => {
    const ORG = "ORG1 ORG1";
    const id: AppIdentity = { ...person("Zhang"), orgs: [{ name: "Acme", fingerprint: ORG, custodian: true, may: ["books"] }] };
    let rows = [{ id: "m1", member: "B", memberName: "Bo", title: "会计", may: ["books"], since: 1, until: null, issued: 1, revokedAt: null as number | null }];
    const identity = {
      get: vi.fn(async () => id),
      workspace: vi.fn(async () => ({ ownerIsMe: true })),
      loginRequests: vi.fn(async () => []),
      exportCard: vi.fn(async () => undefined),
      orgMembers: vi.fn(async () => rows),
      orgMemberIssue: vi.fn(async () => ({ id: "m2" })),
      orgMemberExport: vi.fn(async () => undefined),
      orgMemberRevoke: vi.fn(async () => (rows = [{ ...rows[0]!, revokedAt: 5 }])),
      membershipAccept: vi.fn(async () => id),
    };
    const base = createMockClient({ fresh: true, quiet: true });
    const client = kernelLikeClient(base, {
      identity: identity as never,
      contact: { importCard: vi.fn(), addCard: vi.fn(), confirmRotation: vi.fn(), setChecked: vi.fn(), exportCard: vi.fn() },
      tree: { ...base.tree, children: vi.fn(async () => ({ nodes: [{ key: "c1", tree: "contacts", label: "Bo", icon: "id-card", kind: "core:contact", expandable: false, state: "ok" }], next: null })) } as never,
      platform: { pickSaveFile: vi.fn(async () => "/tmp/bo.odmember.json"), pickDocumentFile: vi.fn(async () => "/tmp/mine.odmember.json") },
    });
    renderInShell(client, <IdentityPage tab={tab} />);
    expect(await screen.findByText("Bo")).toBeTruthy();
    expect(screen.getByText("会计")).toBeTruthy();
    // give one
    fireEvent.click(screen.getByRole("button", { name: "Give someone a membership…" }));
    const d = await screen.findByRole("dialog");
    expect(d.textContent).toContain("A membership of Acme");
    expect((within(d).getByRole("button", { name: "Sign and save…" }) as HTMLButtonElement).disabled).toBe(true);
    await waitFor(() => expect(within(d).getAllByRole("combobox").length).toBeGreaterThan(0));
    fireEvent.click(within(d).getAllByRole("combobox")[0]!);
    fireEvent.click(await screen.findByRole("option", { name: "Bo" }));
    fireEvent.change(within(d).getByRole("textbox", { name: "Title" }), { target: { value: "出纳" } });
    fireEvent.click(within(d).getByRole("button", { name: "Sign and save…" }));
    await waitFor(() => expect(identity.orgMemberIssue).toHaveBeenCalledWith({ org: ORG, contact: "c1", title: "出纳", may: ["books"] }));
    await waitFor(() => expect(identity.orgMemberExport).toHaveBeenCalledWith(ORG, "m2", "/tmp/bo.odmember.json"));
    // revoke
    fireEvent.click(screen.getByRole("button", { name: "Revoke" }));
    const r = await screen.findByRole("dialog");
    fireEvent.click(within(r).getByRole("button", { name: "Revoke" }));
    await waitFor(() => expect(identity.orgMemberRevoke).toHaveBeenCalledWith(ORG, "m1", ""));
    expect(await screen.findByText(/^Revoked from/)).toBeTruthy();
    // take one
    fireEvent.click(screen.getByRole("button", { name: "Take a membership…" }));
    await waitFor(() => expect(identity.membershipAccept).toHaveBeenCalledWith("/tmp/mine.odmember.json"));
  });
});
