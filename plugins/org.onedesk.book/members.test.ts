import { describe, expect, it } from "vitest";
// @ts-ignore plain JS module, no types
import { defaultDuties, membersEvent, renderMembers, specOf } from "./members.js";
import { checkView, t } from "../_testing/view-check";

const ANN = "AAAA BBBB CCCC DDDD EEEE FFFF 0000 1111";
const BO = "BBBB CCCC DDDD EEEE FFFF 0000 1111 2222";

function fakeHost(opts: { current?: any; keeperHere?: boolean } = {}) {
  const calls: any[] = [];
  const rows = new Map<string, any>([
    ["b1", { id: "b1", kind: "org.onedesk.book:book", name: "Handbook", parentId: null, body: {} }],
    ["m1", { id: "m1", kind: "org.onedesk.book:members", parentId: "b1", body: {} }],
    ["p1", { id: "p1", kind: "org.onedesk.book:page", parentId: "b1", body: {} }],
  ]);
  const host = {
    resources: {
      get: async (id: string) => rows.get(id) ?? null,
      tree: async (id: string) => ({ nodes: [...rows.values()].filter((r) => r.parentId === id).map((r) => ({ id: r.id, kind: r.kind, depth: 1, parent: id })) }),
      update: async (id: string, ch: any) => void calls.push(["update", id, ch]),
    },
    units: {
      members: {
        get: async () => opts.current ?? null,
        plan: async (_u: string, spec: any) => ({ v: 1, added: spec.rows.map((r: any) => r.who), removed: [], narrowed: [], rotate: false }),
        set: async (u: string, spec: any) => {
          calls.push(["set", u, spec]);
          return { v: 1 };
        },
      },
      status: async () => null,
      places: async () => [{ id: "pl1", name: "坚果云", kind: "x.store:folder" }],
      join: async (...a: any[]) => void calls.push(["join", ...a]),
      leave: async (u: string) => void calls.push(["leave", u]),
      attach: async (...a: any[]) => void calls.push(["attach", ...a]),
    },
    letters: {
      mailboxes: async () => [{ id: "mb", name: "信箱" }],
      write: async (...a: any[]) => void calls.push(["write", ...a]),
      info: async () => null,
      // Contacts are the kernel's: read through letters, only checked ones count.
      contacts: async () => [{ id: "c-bo", name: "Bo", fingerprint: BO, checked: true }, { id: "c-cy", name: "Cy", fingerprint: "CY", checked: false }],
    },
  };
  return { host, rows, calls };
}

const ctxOf = (host: unknown, resource?: unknown, params?: Record<string, string>) => ({ locale: "en-US", host, t, resource, params });

describe("the members page (stage 7 §6.2, D720)", () => {
  it("turns people and duties into a members table, per kind, with the kind's own acts; out of force and unknown people left out", async () => {
    const { host } = fakeHost();
    const [editor, reader] = defaultDuties(ctxOf(host)).map((d: any) => d.duty);
    const duties = [...defaultDuties(ctxOf(host)), { duty: "Clerk", kind: "x.ledger:voucher", create: true, edit: true, submit: true, acts: "post, audit" }];
    const body = {
      duties,
      people: [
        { person: "c-bo", duty: editor },
        { person: "c-bo", duty: "Clerk" },
        { person: ANN, duty: reader, to: "2000-01-01" },
        { person: "nobody", duty: reader },
        { person: "c-cy", duty: reader },
      ],
      note: "first",
    };
    const { spec, missing } = await specOf(ctxOf(host), body);
    expect(spec.rows).toEqual([{ who: { person: BO }, kinds: { "*": ["create", "edit", "move", "propose"], "x.ledger:voucher": ["create", "edit", "submit", "act:post", "act:audit"] } }]);
    expect(missing).toEqual(["nobody", "c-cy"]);
    expect(spec.remark).toBe("first");
    expect(spec.writer).toBeUndefined();
  });

  it("gives duties to an organisation's members by title, and lets an organisation keep the book (D849)", async () => {
    const { host } = fakeHost();
    const ACME = "ACME ACME ACME ACME ACME ACME ACME ACME";
    const body = {
      duties: [{ duty: "Accountant", kind: "*", create: true, edit: true }],
      orgs: [
        { org: ACME, title: "会计", duty: "Accountant" },
        { org: ACME, title: "", duty: "Accountant", to: "2000-01-01" },
      ],
      custodianOrg: ACME,
    };
    const { spec } = await specOf(ctxOf(host), body);
    expect(spec.rows).toEqual([{ who: { org: ACME, title: "会计" }, kinds: { "*": ["create", "edit"] } }]);
    expect(spec.custodian).toEqual({ org: ACME });
  });

  it("shows apply and invite on the keeping device, and only save and leave elsewhere", async () => {
    const here = fakeHost({ current: { v: 2, keeperHere: true } });
    const r = await renderMembers(ctxOf(here.host, here.rows.get("m1")));
    checkView(r.view);
    expect(r.actions).toEqual(["save", "apply", "invite"]);
    const there = fakeHost({ current: { v: 2, keeperHere: false } });
    there.host.units.status = async () => ({ label: "坚果云", leftAt: null }) as any;
    const r2 = await renderMembers(ctxOf(there.host, there.rows.get("m1")));
    expect(r2.actions).toEqual(["save", "leave"]);
    expect(JSON.stringify(r2.view)).toContain("members.elsewhere");
  });

  it("apply writes the version; invite writes one letter per new person and remembers them", async () => {
    const { host, rows, calls } = fakeHost();
    const editor = defaultDuties(ctxOf(host))[0].duty;
    const m = { ...rows.get("m1"), body: { duties: defaultDuties(ctxOf(host)), people: [{ person: "c-bo", duty: editor }], place: "pl1" } };
    await membersEvent(ctxOf(host, m), "apply");
    expect(calls.find((c) => c[0] === "set")[2].rows[0].who.person).toBe(BO);
    // The first apply puts the book into the box chosen on the page (D766).
    expect(calls).toContainEqual(["attach", "b1", "pl1"]);
    host.units.members.get = async () => ({ v: 1, keeperHere: true });
    await membersEvent(ctxOf(host, m), "invite");
    const w = calls.find((c) => c[0] === "write");
    expect(w[2]).toMatchObject({ to: ["c-bo"], route: { post: "mb" }, invite: { unit: "b1", duty: editor, place: "pl1" } });
    expect(calls.find((c) => c[0] === "update" && c[2]["body.invited"])[2]["body.invited"]).toEqual(["c-bo"]);
  });

  it("invite says which computers got the old lock and which were left out (8-0 §8.3, D867)", async () => {
    const { host, rows } = fakeHost();
    const editor = defaultDuties(ctxOf(host))[0].duty;
    const m = { ...rows.get("m1"), body: { duties: defaultDuties(ctxOf(host)), people: [{ person: "c-bo", duty: editor }], place: "pl1" } };
    host.units.members.get = async () => ({ v: 1, keeperHere: true }) as any;
    host.letters.write = (async () => ({ path: "post:mb", weak: [{ person: "R", personName: "Bo", device: "D1", deviceName: "Old Mac" }], skipped: [] })) as any;
    const r = await membersEvent(ctxOf(host, m), "invite");
    expect(r.message).toContain("members.invite.sent");
    expect(r.message).toContain("sealed.weak");
    expect(r.message).not.toContain("sealed.skipped");
  });

  it("a received copy with an invitation offers join with a place", async () => {
    const { host, calls } = fakeHost();
    host.letters.info = async () => ({ invite: { title: "Handbook", duty: "Editor", box: { label: "坚果云" }, joined: false } }) as any;
    const copy = { id: "m9", kind: "org.onedesk.book:members", parentId: "inbox", body: {} };
    const r = await renderMembers(ctxOf(host, copy));
    checkView(r.view);
    expect(r.actions).toEqual(["join"]);
    await membersEvent(ctxOf(host, copy, { place: "pl1" }), "join");
    expect(calls).toContainEqual(["join", "m9", { place: "pl1" }]);
  });
});
