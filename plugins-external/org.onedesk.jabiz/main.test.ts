import { readFileSync } from "node:fs";
import { beforeEach, describe, expect, it, vi } from "vitest";
// @ts-ignore plain JS module, no types
import plugin, { cell, describe as signInOf, forgetMeta, keyOf, legacyUrl, meta, partsOf, prefill, schemaFields, taskKey, toJabizFilter, typedInput } from "./main.js";
import { ACTION_RESULT_KEYS, RENDER_KEYS, TREE_NODE_KEYS, checkActionResult, checkView, onlyKeys, registry } from "../../plugins/_testing/view-check";

const load = (f: string) => JSON.parse(readFileSync(new URL(`./locales/${f}.json`, import.meta.url), "utf8")) as Record<string, string>;
const EN = load("en-US");
const t = (key: string) => ({ "en-US": EN[key] ?? key });

const CONN = { id: "c1", name: "QuizBuks staging", kind: "org.onedesk.connection:connection", fields: { url: "https://staging.example.com", connector: "org.onedesk.jabiz" } };

// jabiz as the API notes describe it (docs/handoff/jabiz-console-api.md), small.
const CONSOLE = {
  format: 1,
  groups: [{ id: "sales", label: "Sales", pages: ["so.orders", "so.order", "so.freight"] }],
  pages: [
    {
      id: "so.orders",
      kind: "list",
      label: "Sales orders",
      group: "sales",
      legacy: "/orders",
      tabs: [{ id: "open", label: "Open", source: { template: "so.list", params: { status: "PLACED" } } }],
      opens: { page: "so.order", column: "orderId" },
      rowActions: [{ process: "SO_SHIP", version: 1, label: "Ship", inputs: { orderId: { column: "orderId", fixed: true }, note: { column: "customerCode", fixed: false } } }],
      pageActions: [{ process: "SO_CREATE", version: 1, label: "New order", inputs: {} }],
    },
    { id: "so.order", kind: "detail", label: "Order", group: "sales", key: "orderId", legacy: "/orders/{orderId}", summary: { template: "so.summary" }, sections: [{ id: "history", label: "Changes", legacy: "/data/x/{orderId}/history" }], actions: [], approval: { column: "approvalRequestId" } },
    { id: "so.freight", kind: "controlled", label: "Freight", group: "sales", legacy: "/settings/freight", params: ["so.freight.rate"] },
  ],
};
const QUERIES = [
  { id: "so.list", title: "Orders", results: [{ name: "orderId", label: "Order", operators: ["eq", "in", "isNull"] }, { name: "customerCode", label: "Customer", operators: ["eq", "like"] }], sorts: ["orderId"], filters: ["customerCode"], defaultSort: { field: "orderId", asc: true } },
  { id: "so.summary", title: "Order", results: [{ name: "orderId", label: "Order" }, { name: "approvalRequestId", label: "Approval" }] },
];
const PROCESSES = [{ name: "SO_SHIP", version: 1, latest: true, label: "Ship the order", requiresMfa: true, input: { type: "object", required: ["orderId"], properties: { orderId: { type: "string", title: "Order" }, note: { type: "string", title: "Note", maxLength: 100 }, boxes: { type: "integer", title: "Boxes" } } } }];
const TASKS = { tasks: [{ taskId: "T1", type: "approval", subjectId: "R9", title: "Approve order SO-7", createdTime: "2026-12-02T10:00:00Z" }, { taskId: "T2", type: "fin.invoice", title: "Send the invoice", link: "/invoices/7" }], total: 2 };

type Sent = { req: any; conn: string };
function jabiz(over: (req: any) => any = () => undefined) {
  const sent: Sent[] = [];
  const answer = (status: number, body: unknown, headers: Record<string, string> = {}) => ({ data: { status, headers, body: JSON.stringify(body) } });
  const call = vi.fn(async (_i: string, action: string, req: any, o: { resource: string }) => {
    if (action !== "request") throw new Error("unexpected");
    sent.push({ req, conn: o.resource });
    const own = over(req);
    if (own) return own;
    if (req.path === "/api/meta/console") return req.headers["if-none-match"] === "e1" ? { data: { status: 304, headers: {}, body: "" } } : answer(200, CONSOLE, { etag: "e1" });
    if (req.path === "/api/meta/queries") return answer(200, QUERIES);
    if (req.path === "/api/meta/processes") return answer(200, PROCESSES);
    if (req.path.startsWith("/api/tasks/mine")) return answer(200, TASKS);
    if (req.path === "/api/queries/so.list") return answer(200, { items: [{ orderid: "SO-7", customercode: "C001" }, { orderid: "SO-8", customercode: "C002" }], total: 120, offset: req.body.offset, limit: 50 });
    if (req.path === "/api/queries/so.summary") return answer(200, { items: [{ orderid: "SO-7", approvalrequestid: "R9" }], offset: 0, limit: 1 });
    return answer(200, { output: { ok: true } });
  });
  const host = {
    interfaces: { resources: vi.fn(async () => [CONN]), call },
    ui: { open: vi.fn(async () => undefined), openExternal: vi.fn(async () => undefined) },
  };
  return { host, sent };
}
const ctxOf = (host: unknown, extra: Record<string, unknown> = {}) => ({ locale: "en-US", t, host, params: {}, ...extra });
const node = (key: string) => ({ node: { tree: "org.onedesk.jabiz:jabiz", key } });

beforeEach(() => forgetMeta());

describe("jabiz: how it signs in (connector/1)", () => {
  it("user name and password on the admin entry, a code at sign-in, a TOTP code before what needs one, memory only", () => {
    const d = signInOf(ctxOf({}));
    expect(d.sessionStorage).toBe("memory");
    expect(d.logins[0].request.body).toEqual({ userName: "{{user}}", password: "{{once:password|json}}", entry: "admin" });
    expect(d.logins[0].challenge).toMatchObject({ when: { json: "/status", equals: "MFA_REQUIRED" }, take: "/challenge" });
    expect(d.logins[0].challenge.request.body).toEqual({ challenge: "{{challenge}}", code: "{{once:code|json}}" });
    // jabiz puts the reason in its problem's violations
    expect(d.stepUp.when).toEqual({ status: 403, json: "/violations/0/ruleCode", equals: "MFA_REQUIRED" });
    expect(d.stepUp.request).toMatchObject({ method: "POST", path: "/api/auth/step-up", body: { code: "{{once:code|json}}" } });
    expect(d.realAddress).toBe(true);
    expect(JSON.stringify(d)).not.toMatch(/accessToken"\s*:\s*"[^{]/);
  });
});

describe("jabiz: pieces", () => {
  it("keys keep page ids with dots and values with bars", () => {
    expect(partsOf(keyOf("d", "c1", "so.order", "A|B"))).toEqual(["d", "c1", "so.order", "A|B"]);
    expect(taskKey("c1", TASKS.tasks[0])).toBe(keyOf("a", "c1", "R9", "T1"));
    expect(taskKey("c1", TASKS.tasks[1])).toBe(keyOf("t", "c1", "T2"));
  });
  it("columns are matched without case; filters become jabiz's", () => {
    expect(cell({ orderid: "SO-7" }, "orderId")).toBe("SO-7");
    expect(toJabizFilter({ column: "c", op: "contains", value: "ab" })).toEqual({ field: "c", op: "like", value: "%ab%" });
    expect(toJabizFilter({ column: "c", op: "between", value: ["1", "2"] })).toEqual({ field: "c", op: "between", from: "1", to: "2" });
    expect(toJabizFilter({ column: "c", op: "empty" })).toEqual({ field: "c", op: "isNull" });
    expect(toJabizFilter({ column: "c", op: "in", value: ["a"] })).toEqual({ field: "c", op: "in", values: ["a"] });
  });
  it("a row fills a process: fixed inputs are carried, the others start the form", () => {
    expect(prefill(CONSOLE.pages[0].rowActions![0], { orderid: "SO-7", customercode: "C001" })).toEqual({ p: "SO_SHIP", v: 1, fixed: { orderId: "SO-7" }, start: { note: "C001" } });
  });
  it("a process's schema as form fields; what is typed goes out typed", () => {
    const schema = PROCESSES[0].input;
    const fields = schemaFields(schema, { orderId: "SO-7" });
    expect(fields).toEqual([
      { name: "note", label: "Note", param: true, kind: "text" },
      { name: "boxes", label: "Boxes", param: true, kind: "number" },
    ]);
    expect(typedInput(schema, { orderId: "SO-7" }, { note: "fragile", boxes: "3", orderId: "other" })).toEqual({ orderId: "SO-7", note: "fragile", boxes: 3 });
  });
  it("the old admin page: under /admin on a plain address only", () => {
    expect(legacyUrl(CONN, "/orders")).toBe("https://staging.example.com/admin/orders");
    expect(legacyUrl({ fields: { url: "{{base}}" } }, "/orders")).toBeNull();
  });
  it("catalogs are asked again with their ETag; a 304 keeps what was there", async () => {
    const { host, sent } = jabiz();
    const ctx = ctxOf(host);
    expect((await meta(ctx, "c1", "/api/meta/console")).data.format).toBe(1);
    expect((await meta(ctx, "c1", "/api/meta/console")).data.pages).toHaveLength(3);
    expect(sent[1].req.headers).toMatchObject({ "if-none-match": "e1", "accept-language": "en-US" });
  });
});

describe("jabiz: the tree grows from jabiz's description", () => {
  it("a connection: to-dos, the groups, data views, the old admin page in one click", async () => {
    const { trees } = registry(plugin);
    const { host } = jabiz();
    const top = await trees.jabiz.children(ctxOf(host), null, 0);
    expect(top.nodes).toEqual([{ key: keyOf("c", "c1"), label: "QuizBuks staging", icon: "building-2", expandable: true }]);
    const kids = await trees.jabiz.children(ctxOf(host), keyOf("c", "c1"), 0);
    expect(kids.nodes.map((n: any) => n.label)).toEqual(["To-dos", "Sales", "Data views", "Old admin page"]);
    expect(kids.nodes[3].external).toBe("https://staging.example.com/admin/");
    for (const n of kids.nodes) expect(onlyKeys(n, TREE_NODE_KEYS)).toEqual([]);
    const sales = await trees.jabiz.children(ctxOf(host), keyOf("g", "c1", "sales"), 0);
    // the detail page is opened from a row, not from the tree; controlled settings open on the old admin page
    expect(sales.nodes).toEqual([
      { key: keyOf("p", "c1", "so.orders"), label: "Sales orders", icon: "table", expandable: false },
      { key: keyOf("x", "c1", "so.freight"), label: "Freight", icon: "external-link", expandable: false, external: "https://staging.example.com/admin/settings/freight" },
    ]);
    expect(await trees.jabiz.path(ctxOf(host), keyOf("p", "c1", "so.orders"))).toEqual([keyOf("c", "c1"), keyOf("g", "c1", "sales"), keyOf("p", "c1", "so.orders")]);
  });

  it("a description in a format it does not know: not drawn, says to update, the old admin page still there", async () => {
    const { trees } = registry(plugin);
    const { host } = jabiz((req) => (req.path === "/api/meta/console" ? { data: { status: 200, headers: {}, body: JSON.stringify({ format: 2, pages: [] }) } } : undefined));
    const kids = await trees.jabiz.children(ctxOf(host), keyOf("c", "c1"), 0);
    expect(kids.nodes.map((n: any) => n.label)).toEqual(["To-dos", EN["error.format"], "Data views", "Old admin page"]);
  });

  it("not signed in: says so where the pages would be", async () => {
    const { trees } = registry(plugin);
    const { host } = jabiz(() => ({ data: { status: 0, error: "noSession" } }));
    const kids = await trees.jabiz.children(ctxOf(host), keyOf("c", "c1"), 0);
    expect(kids.nodes[1].label).toBe(EN["error.notSignedIn"]);
  });
});

describe("jabiz: pages", () => {
  it("a list page: jabiz pages, sorts and filters; a row opens its detail; its buttons open the process's form", async () => {
    const { pages } = registry(plugin);
    const { host, sent } = jabiz();
    const q = JSON.stringify({ offset: 50, sorts: [{ column: "orderId", asc: false }], filters: [{ column: "customerCode", op: "contains", value: "C0" }] });
    const out = await pages.item.render(ctxOf(host, { ...node(keyOf("p", "c1", "so.orders")), params: { "view.q0": q } }));
    expect(onlyKeys(out, RENDER_KEYS)).toEqual([]);
    expect(checkView(out.view)).toEqual([]);
    expect(out.actions).toEqual([]);
    const asked = sent.find((s) => s.req.path === "/api/queries/so.list")!.req;
    expect(asked.body).toEqual({ params: { status: "PLACED" }, filters: [{ field: "customerCode", op: "like", value: "%C0%" }], sorts: [{ field: "orderId", asc: false }], offset: 50, limit: 50, count: true });
    const table = out.view.find((n: any) => n.id === "t0");
    expect(table.rows).toEqual([["SO-7", "C001"], ["SO-8", "C002"]]);
    expect(table.paging).toEqual({ offset: 50, limit: 50, total: 120 });
    expect(table.sortable).toEqual(["orderId"]);
    expect(table.filterable).toEqual([{ column: "customerCode", operators: ["eq", "contains"] }]);
    expect(decodeURIComponent(table.rowTargets[0])).toBe(`node:org.onedesk.jabiz:jabiz/${keyOf("d", "c1", "so.order", "SO-7")}`);
    expect(table.rowActions).toEqual([{ id: "ra0", label: "Ship", icon: "play" }]);
    expect(out.view.find((n: any) => n.id === "page-actions").rows).toEqual([["New order"]]);

    // a row's button: the form opens with the row's values
    await pages.item.onEvent(ctxOf(host, { ...node(keyOf("p", "c1", "so.orders")), row: table.rowKeys[0] }), "ra0");
    const [to, opts] = host.ui.open.mock.calls[0];
    expect(decodeURIComponent(to)).toBe(`node:org.onedesk.jabiz:jabiz/${keyOf("f", "c1", "SO_SHIP", 1, JSON.stringify({ orderId: "SO-7" }))}`);
    expect(opts).toEqual({ params: { note: "C001" } });
  });

  it("a detail page: the summary, a link to its approval, the sections on the old admin page", async () => {
    const { pages } = registry(plugin);
    const { host } = jabiz();
    const out = await pages.item.render(ctxOf(host, node(keyOf("d", "c1", "so.order", "SO-7"))));
    expect(checkView(out.view)).toEqual([]);
    expect(out.view[0].rows).toEqual([["Order", "SO-7"], ["Approval", "R9"]]);
    expect(out.view.find((n: any) => n.id === "approval").target).toContain(encodeURIComponent(keyOf("a", "c1", "R9")));
    const legacy = out.view.find((n: any) => n.id === "legacy");
    expect(legacy.rowKeys).toEqual(["/data/x/SO-7/history"]);
    await pages.item.onEvent(ctxOf(host, { ...node(keyOf("d", "c1", "so.order", "SO-7")), row: legacy.rowKeys[0] }), "legacy");
    expect(host.ui.openExternal).toHaveBeenCalledWith("https://staging.example.com/admin/data/x/SO-7/history");
  });

  it("a process form: what the row fixed is shown, the rest asked; Run sends it typed with an idempotency key", async () => {
    const { pages, actions } = registry(plugin);
    const { host, sent } = jabiz();
    const key = keyOf("f", "c1", "SO_SHIP", 1, JSON.stringify({ orderId: "SO-7" }));
    const out = await pages.item.render(ctxOf(host, node(key)));
    expect(checkView(out.view)).toEqual([]);
    expect(out.actions).toEqual(["submit"]);
    expect(out.view.map((n: any) => n.id)).toEqual(["mfa", "given", "input"]);
    const res = await actions.submit(ctxOf(host, { ...node(key), params: { note: "fragile", boxes: "2" } }), {});
    expect(checkActionResult(res)).toEqual([]);
    expect(onlyKeys(res, ACTION_RESULT_KEYS)).toEqual([]);
    expect(res.ephemeral).toBe(true);
    const run = sent.at(-1)!.req;
    expect(run).toMatchObject({ method: "POST", path: "/api/processes/SO_SHIP/1", body: { orderId: "SO-7", note: "fragile", boxes: 2 }, idempotent: true });
  });

  it("jabiz's refusal is shown in its words", async () => {
    const { actions } = registry(plugin);
    const { host } = jabiz((req) => (req.path?.startsWith("/api/processes/") ? { data: { status: 422, headers: {}, body: JSON.stringify({ detail: "x", violations: [{ field: null, ruleCode: "APPROVAL_OWN_REQUEST", message: "You cannot decide your own request." }] }) } } : undefined));
    await expect(actions.approve(ctxOf(host, node(keyOf("a", "c1", "R9", "T1"))), {})).rejects.toThrow("You cannot decide your own request.");
  });
});

describe("jabiz: to-dos and approvals", () => {
  it("the to-dos of every jabiz connection, an approval opened here, another on its page", async () => {
    const { actions } = registry(plugin);
    const { host } = jabiz();
    const res = await actions.list(ctxOf(host), {});
    expect(res.data.label).toBe("jabiz");
    expect(res.data.tasks).toEqual([
      { id: "c1|T1", title: "Approve order SO-7", system: "QuizBuks staging", at: "2026-12-02T10:00:00Z", target: `node:org.onedesk.jabiz:jabiz/${encodeURIComponent(keyOf("a", "c1", "R9", "T1"))}` },
      { id: "c1|T2", title: "Send the invoice", system: "QuizBuks staging", at: "", target: `node:org.onedesk.jabiz:jabiz/${encodeURIComponent(keyOf("t", "c1", "T2"))}` },
    ]);
    const not = jabiz(() => ({ data: { status: 0, error: "noSession" } }));
    expect((await actions.list(ctxOf(not.host), {})).data.error).toContain(EN["error.notSignedIn"]);
  });

  it("an approval: what it is, a reason, Approve and Reject; rejecting needs a reason", async () => {
    const { pages, actions } = registry(plugin);
    const { host, sent } = jabiz();
    const key = keyOf("a", "c1", "R9", "T1");
    const out = await pages.item.render(ctxOf(host, node(key)));
    expect(checkView(out.view)).toEqual([]);
    expect(out.actions).toEqual(["approve", "reject"]);
    expect(out.view[0].text).toContain("Approve order SO-7");
    await expect(actions.reject(ctxOf(host, node(key)), {})).rejects.toThrow(EN["approval.reasonNeeded"]);
    const res = await actions.reject(ctxOf(host, { ...node(key), params: { reason: "Wrong price" } }), {});
    expect(res.output.text).toBe(EN["approval.rejected"]);
    expect(sent.at(-1)!.req).toMatchObject({ method: "POST", path: "/api/processes/APPROVAL_DECIDE/latest", body: { requestId: "R9", decision: "REJECT", reason: "Wrong price" }, idempotent: true });
  });

  it("another kind of to-do opens on the old admin page", async () => {
    const { pages } = registry(plugin);
    const { host } = jabiz();
    const out = await pages.item.render(ctxOf(host, node(keyOf("t", "c1", "T2"))));
    await pages.item.onEvent(ctxOf(host, { ...node(keyOf("t", "c1", "T2")), row: out.view[1].rowKeys[0] }), "legacy");
    expect(host.ui.openExternal).toHaveBeenCalledWith("https://staging.example.com/admin/invoices/7");
  });
});

describe("jabiz: the package", () => {
  it("implements the connector and the task source; the three languages have the same keys", () => {
    const m = JSON.parse(readFileSync(new URL("./manifest.json", import.meta.url), "utf8"));
    expect(Object.keys(m.implements).sort()).toEqual(["onedesk.connector/1", "onedesk.task-source/1"]);
    expect(m.uses).toEqual(["onedesk.connection/1"]);
    const en = Object.keys(EN).sort();
    expect(Object.keys(load("zh-CN")).sort()).toEqual(en);
    expect(Object.keys(load("ja-JP")).sort()).toEqual(en);
  });
});
