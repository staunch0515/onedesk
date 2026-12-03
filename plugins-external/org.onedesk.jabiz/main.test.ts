import { readFileSync } from "node:fs";
import { beforeEach, describe, expect, it, vi } from "vitest";
// @ts-ignore plain JS module, no types
import plugin, { ACCESS_TEMPLATE, CHANGES_DATASET, FILE_FORMATS, PARAMS_DATASET, cell, fileName, periodOf, changeOf, describe as signInOf, forgetMeta, keyOf, legacyUrl, localized, meta, parseCsv, partsOf, personalTemplate, prefill, schemaFields, taskKey, toJabizFilter, typedInput } from "./main.js";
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
  { id: "cu.list", title: "Customers", personal: true, results: [{ name: "code", label: "Code" }, { name: "email", label: "Email", personal: true }], sorts: [], filters: [] },
  { id: "fin.monthly", title: "Monthly sales", report: { period: null, landscape: false }, params: { type: "object", properties: { month: { type: "string", title: "Month", maxLength: 7 } } }, results: [], sorts: [], filters: [] },
  { id: "jabiz.security.access_review", title: "Access", report: { period: { from: null, to: "asOf" } }, params: { type: "object", properties: { asOf: { type: "string", format: "date-time" } } }, results: [] },
];
const REPORT_RUN = { runId: "rr-1", templateId: "fin.monthly", templateVersion: "3", title: "Monthly sales", period: "2026-11", asOf: "2026-12-01T00:00:00Z", rowCount: 12, contentHash: "abc", recomputable: true, issuedBy: "ann", issuedTime: "2026-12-02T09:00:00Z", supersededBy: null };
const ACCESS_RUN = { ...REPORT_RUN, runId: "ra-1", templateId: "jabiz.security.access_review", title: "Access", asOf: "2026-12-01T00:00:00Z" };
const DOC_RUN = { runId: "dr-1", layoutId: "inv", title: "Invoice", documentNo: "INV-9", subjectEntity: "SalesOrder", subjectId: "SO-7", issuedBy: "ann", issuedTime: "2026-12-02T09:00:00Z", pages: 2, recipients: ["a@example.com"], pdfHash: "p1" };
const DATASETS = [
  { id: "urn:jabiz:dataset:default:SalesOrder", entity: "SalesOrder", label: "Sales orders", isDefault: true },
  { id: "urn:jabiz:dataset:default:Customer", entity: "Customer", label: "Customers", isDefault: true },
];
const ORDER_ENTITY = { entity: "SalesOrder", label: "Sales order", display: "orderNo", fields: [{ name: "orderNo", label: "Order number" }, { name: "customerId", label: "Customer" }], references: [{ field: "customerId", targetEntity: "Customer" }] };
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
    if (req.path === "/api/meta/datasets") return answer(200, DATASETS);
    if (req.path === "/api/meta/entities/SalesOrder") return answer(200, ORDER_ENTITY);
    if (req.path.startsWith(`/api/datasets/${encodeURIComponent(DATASETS[0].id)}/lookup`)) return answer(200, [{ id: "o-7", label: { en: "SO-7", zh: "订单 SO-7" } }]);
    if (req.path === `/api/datasets/${encodeURIComponent(DATASETS[0].id)}/entities/o-7`) return answer(200, { id: "o-7", entityType: "SalesOrder", attributes: { orderNo: "SO-7", customerId: "cu-1" } });
    if (req.path === `/api/datasets/${encodeURIComponent(DATASETS[0].id)}/entities/o-7/history`) return answer(200, [{ version: 1, action: "INSERT" }, { version: 2, action: "UPDATE" }]);
    if (req.path === `/api/datasets/${encodeURIComponent(PARAMS_DATASET)}/query`) return answer(200, { items: [{ id: "p-1", attributes: { paramKey: "so.freight.rate", value: "0.10", description: "Freight rate" } }], total: 1 });
    if (req.path === `/api/datasets/${encodeURIComponent(CHANGES_DATASET)}/query`)
      return answer(200, { items: [
        { id: "ch-1", attributes: { targetEntity: "SysParam", targetId: "p-1", changeAction: "UPSERT", changeValues: JSON.stringify({ paramKey: "so.freight.rate", value: "0.12" }), reason: "Fuel", status: "PROPOSED", proposedBy: "ann" } },
        { id: "ch-2", attributes: { targetEntity: "SysParam", targetId: "p-9", changeAction: "UPSERT", changeValues: JSON.stringify({ paramKey: "other.key", value: "1" }), reason: "x", status: "PROPOSED", proposedBy: "bob" } },
      ] });
    if (req.path === `/api/datasets/${encodeURIComponent(CHANGES_DATASET)}/entities/ch-1`) return answer(200, { id: "ch-1", attributes: { targetEntity: "SysParam", targetId: "p-1", changeAction: "UPSERT", changeValues: '{"paramKey":"so.freight.rate","value":"0.12"}', reason: "Fuel", status: "PROPOSED", proposedBy: "ann" } });
    if (req.path?.endsWith("/export?format=csv")) return { output: { type: "text", file: "tmp/call-1.csv" }, data: { status: 200, headers: {}, body: "", bytes: 10 } };
    if (/\/export\?format=(xlsx|pdf)$/.test(req.path) || req.path?.endsWith("/pdf")) return { output: { type: "text", file: "tmp/call-2.bin" }, data: { status: 200, headers: {}, body: "", bytes: 2048 } };
    if (req.path === "/api/reports/runs?limit=200") return answer(200, [REPORT_RUN, ACCESS_RUN]);
    if (req.path === `/api/reports/runs?template=${encodeURIComponent(ACCESS_TEMPLATE)}&limit=200`) return answer(200, [ACCESS_RUN]);
    if (req.path === "/api/reports/runs/rr-1") return answer(200, { run: REPORT_RUN, params: { month: "2026-11" }, parameters: [{ label: "Month", value: "November 2026" }], columns: [{ name: "a", label: "A" }] });
    if (req.path === "/api/reports/runs/rr-1/verify") return answer(200, { verdict: "identical", recomputable: true });
    if (req.path === "/api/documents/runs?limit=200") return answer(200, [DOC_RUN]);
    if (req.path === "/api/documents/runs/dr-1") return answer(200, { run: DOC_RUN, sources: [{ templateId: "inv.lines", columns: [{ name: "item", label: "Item" }], rows: [["Box"]] }], deliveries: [{ address: "a@example.com", createdTime: "2026-12-02T09:01:00Z", outcome: "SENT" }] });
    if (req.path?.startsWith("/api/security/access-reviews/changes")) return answer(200, { hash: "h", items: [{ recordedTime: "2026-11-05T10:00:00Z", actorId: "root", entityType: "SecUserRole", entityId: "u1", action: "INSERT", changes: { roleId: { before: null, after: "admin" } } }] });
    if (req.path === "/api/security/access-reviews/conflicts") return answer(200, { hash: "h", items: [{ userId: "u1", userName: "Ann", ruleCode: "PAY-APPROVE", roles: ["payer", "approver"] }] });
    if (req.path === "/api/security/access-reviews") return answer(200, []);
    if (req.path === "/api/processes/REPORT_ISSUE/latest") return answer(200, { processSeqId: 1, output: { runId: "rr-1", rowCount: 12 } });
    if (req.path === "/api/queries/so.summary") return answer(200, { items: [{ orderid: "SO-7", approvalrequestid: "R9" }], offset: 0, limit: 1 });
    return answer(200, { output: { ok: true } });
  });
  const host = {
    interfaces: { resources: vi.fn(async () => [CONN]), call },
    ui: { open: vi.fn(async () => undefined), openExternal: vi.fn(async () => undefined) },
    files: { readText: vi.fn(async () => ({ text: '\uFEFFCode,Email\r\nC1,"a@x.jp"\r\nC2,"b, c@x.jp"\r\n' })) },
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
  it("the refresh token of the sign-in answer is kept by the host and goes with the sign-out (D566)", () => {
    const d = signInOf(ctxOf({}));
    expect(d.logins[0].capture).toEqual({ from: "json:/accessToken", also: { refresh: "json:/refreshToken" } });
    expect(d.logout.body).toEqual({ entry: "admin", refreshToken: "{{session.refresh|json}}" });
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
    expect(kids.nodes.map((n: any) => n.label)).toEqual(["To-dos", "Sales", "Find", "Data views", "Reports", "Access review", "Old admin page"]);
    expect(kids.nodes[6].external).toBe("https://staging.example.com/admin/");
    for (const n of kids.nodes) expect(onlyKeys(n, TREE_NODE_KEYS)).toEqual([]);
    const sales = await trees.jabiz.children(ctxOf(host), keyOf("g", "c1", "sales"), 0);
    // the detail page is opened from a row, not from the tree; controlled settings are drawn here
    expect(sales.nodes).toEqual([
      { key: keyOf("p", "c1", "so.orders"), label: "Sales orders", icon: "table", expandable: false },
      { key: keyOf("k", "c1", "so.freight"), label: "Freight", icon: "shield-check", expandable: false },
    ]);
    expect(await trees.jabiz.path(ctxOf(host), keyOf("k", "c1", "so.freight"))).toEqual([keyOf("c", "c1"), keyOf("g", "c1", "sales"), keyOf("k", "c1", "so.freight")]);
    expect(await trees.jabiz.path(ctxOf(host), keyOf("p", "c1", "so.orders"))).toEqual([keyOf("c", "c1"), keyOf("g", "c1", "sales"), keyOf("p", "c1", "so.orders")]);
  });

  it("a description in a format it does not know: not drawn, says to update, the old admin page still there", async () => {
    const { trees } = registry(plugin);
    const { host } = jabiz((req) => (req.path === "/api/meta/console" ? { data: { status: 200, headers: {}, body: JSON.stringify({ format: 2, pages: [] }) } } : undefined));
    const kids = await trees.jabiz.children(ctxOf(host), keyOf("c", "c1"), 0);
    expect(kids.nodes.map((n: any) => n.label)).toEqual(["To-dos", EN["error.format"], "Find", "Data views", "Reports", "Access review", "Old admin page"]);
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
    expect(out.actions).toEqual(["export", "download"]);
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

describe("jabiz: export (D566)", () => {
  it("CSV text, a text in every language, personal templates, a proposed change", () => {
    expect(parseCsv('﻿a,b\r\n1,"x, ""y"""\n\n2,\n')).toEqual([["a", "b"], ["1", 'x, "y"'], ["2", ""]]);
    expect(parseCsv("a\n1\n2\n3\n", 2)).toHaveLength(3);
    expect(localized({ en: "Order", zh: "订单" }, "zh-CN")).toBe("订单");
    expect(localized("plain", "ja-JP")).toBe("plain");
    expect(personalTemplate(QUERIES[2])).toBe(true);
    expect(personalTemplate(QUERIES[0])).toBe(false);
    expect(changeOf({ id: "ch-1", attributes: { changeValues: '{"paramKey":"k","value":"1"}', status: "PROPOSED" } })).toMatchObject({ id: "ch-1", key: "k", value: "1", status: "PROPOSED" });
  });

  it("the table on screen, whole: its filters and sorts go to jabiz's export; the file the connection got is the result", async () => {
    const { actions } = registry(plugin);
    const { host, sent } = jabiz();
    const q = JSON.stringify({ offset: 50, sorts: [{ column: "orderId", asc: false }], filters: [{ column: "customerCode", op: "eq", value: "C001" }] });
    const res = await actions.export(ctxOf(host, { ...node(keyOf("p", "c1", "so.orders")), params: { "view.q0": q } }), {});
    expect(checkActionResult(res)).toEqual([]);
    const asked = sent.find((x) => x.req.path?.endsWith("/export?format=csv"))!.req;
    expect(asked).toMatchObject({ method: "POST", path: "/api/queries/so.list/export?format=csv", toFile: true });
    // paging is not sent: jabiz exports every row
    expect(asked.body).toEqual({ params: { status: "PLACED" }, filters: [{ field: "customerCode", op: "eq", value: "C001" }], sorts: [{ field: "orderId", asc: false }] });
    expect(res.output).toEqual({ type: "table", file: "tmp/call-1.csv", header: true });
    expect(res.ephemeral).toBeUndefined();
  });

  it("a personal template: read here, shown and not kept", async () => {
    const { actions } = registry(plugin);
    const { host } = jabiz();
    const res = await actions.export(ctxOf(host, node(keyOf("q", "c1", "cu.list"))), {});
    expect(res.ephemeral).toBe(true);
    expect(res.output.file).toBeUndefined();
    expect(res.output.columns.map((c: any) => c.label)).toEqual(["Code", "Email"]);
    expect(res.output.rows).toEqual([["C1", "a@x.jp"], ["C2", "b, c@x.jp"]]);
    expect(res.summary.message).not.toContain("@");
  });

  it("a list page with tabs says which one the export takes", async () => {
    const { pages, actions } = registry(plugin);
    const two = { ...CONSOLE, pages: [{ ...CONSOLE.pages[0], tabs: [CONSOLE.pages[0].tabs![0], { id: "all", label: "All", source: { template: "so.list", params: {} } }] }, ...CONSOLE.pages.slice(1)] };
    const { host, sent } = jabiz((req) => (req.path === "/api/meta/console" ? { data: { status: 200, headers: {}, body: JSON.stringify(two) } } : undefined));
    const out = await pages.item.render(ctxOf(host, node(keyOf("p", "c1", "so.orders"))));
    expect(checkView(out.view)).toEqual([]);
    expect(out.view.find((n: any) => n.id === "export").fields[0]).toMatchObject({ name: "exportTab", kind: "enum", param: true, options: [{ value: "0", label: "Open" }, { value: "1", label: "All" }] });
    await actions.export(ctxOf(host, { ...node(keyOf("p", "c1", "so.orders")), params: { exportTab: "1" } }), {});
    expect(sent.find((x) => x.req.path?.endsWith("/export?format=csv"))!.req.body.params).toEqual({});
  });
});

describe("jabiz: finding an object", () => {
  it("search by the name it is shown by; a found object opens with its fields, related objects, changes and old page", async () => {
    const { pages } = registry(plugin);
    const { host, sent } = jabiz();
    const empty = await pages.item.render(ctxOf(host, node(keyOf("s", "c1"))));
    expect(checkView(empty.view)).toEqual([]);
    expect(empty.view[0].fields.map((f: any) => f.name)).toEqual(["dataset", "q"]);
    expect(empty.view[0].fields[0].options).toEqual([{ value: DATASETS[0].id, label: "Sales orders" }, { value: DATASETS[1].id, label: "Customers" }]);
    const found = await pages.item.render(ctxOf(host, { ...node(keyOf("s", "c1")), locale: "zh-CN", params: { dataset: DATASETS[0].id, q: "so-7" } }));
    expect(checkView(found.view)).toEqual([]);
    expect(sent.find((x) => x.req.path?.includes("/lookup"))!.req.path).toBe(`/api/datasets/${encodeURIComponent(DATASETS[0].id)}/lookup?q=so-7&limit=20`);
    const table = found.view.find((n: any) => n.id === "found");
    expect(table.rows).toEqual([["订单 SO-7"]]);
    expect(decodeURIComponent(table.rowTargets[0])).toBe(`node:org.onedesk.jabiz:jabiz/${keyOf("o", "c1", DATASETS[0].id, "o-7")}`);

    const obj = await pages.item.render(ctxOf(host, node(keyOf("o", "c1", DATASETS[0].id, "o-7"))));
    expect(checkView(obj.view)).toEqual([]);
    expect(obj.title).toBe("SO-7");
    expect(obj.view[0].rows).toEqual([["Order number", "SO-7"], ["Customer", "cu-1"]]);
    const related = obj.view.find((n: any) => n.id === "related");
    expect(decodeURIComponent(related.rowTargets[0])).toBe(`node:org.onedesk.jabiz:jabiz/${keyOf("o", "c1", DATASETS[1].id, "cu-1")}`);
    expect(obj.view.find((n: any) => n.id === "history").rows).toEqual([["1", "INSERT"], ["2", "UPDATE"]]);
    const legacy = obj.view.find((n: any) => n.id === "legacy");
    await pages.item.onEvent(ctxOf(host, { ...node(keyOf("o", "c1", DATASETS[0].id, "o-7")), row: legacy.rowKeys[0] }), "legacy");
    expect(host.ui.openExternal).toHaveBeenCalledWith(`https://staging.example.com/admin/data/${DATASETS[0].id}/o-7`);
  });
});

describe("jabiz: controlled settings", () => {
  it("the values now and what waits; a new value is proposed, another person publishes it", async () => {
    const { pages, actions } = registry(plugin);
    const { host, sent } = jabiz();
    const k = keyOf("k", "c1", "so.freight");
    const out = await pages.item.render(ctxOf(host, node(k)));
    expect(checkView(out.view)).toEqual([]);
    expect(out.actions).toEqual([]);
    const current = out.view.find((n: any) => n.id === "current");
    expect(current.rows).toEqual([["so.freight.rate", "0.10", "Freight rate"]]);
    const q = sent.find((x) => x.req.path === `/api/datasets/${encodeURIComponent(PARAMS_DATASET)}/query`)!.req;
    expect(q.body.filters).toEqual([{ field: "paramKey", op: "in", values: ["so.freight.rate"] }]);
    // only this page's settings wait here
    const waiting = out.view.find((n: any) => n.id === "waiting");
    expect(waiting.rows).toEqual([["so.freight.rate", "0.12", "When published", "Fuel", "ann"]]);
    expect(decodeURIComponent(waiting.rowTargets[0])).toBe(`node:org.onedesk.jabiz:jabiz/${keyOf("kc", "c1", "so.freight", "ch-1")}`);

    // "Propose a new value": the form starts from the value now
    await pages.item.onEvent(ctxOf(host, { ...node(k), row: current.rowKeys[0] }), "propose");
    const [to, opts] = host.ui.open.mock.calls[0];
    const kp = keyOf("kp", "c1", "so.freight.rate", "p-1", "0.10");
    expect(decodeURIComponent(to)).toBe(`node:org.onedesk.jabiz:jabiz/${kp}`);
    expect(opts).toEqual({ params: { value: "0.10" } });
    const form = await pages.item.render(ctxOf(host, node(kp)));
    expect(checkView(form.view)).toEqual([]);
    expect(form.actions).toEqual(["propose"]);
    await expect(actions.propose(ctxOf(host, { ...node(kp), params: { value: "0.11" } }), {})).rejects.toThrow(EN["controlled.reasonNeeded"]);
    const res = await actions.propose(ctxOf(host, { ...node(kp), params: { value: "0.11", reason: "Fuel", effectiveTime: "2027-01-01T00:00:00Z" } }), {});
    expect(res.output.text).toContain("so.freight.rate");
    expect(sent.at(-1)!.req).toMatchObject({
      method: "POST",
      path: "/api/processes/CONTROL_CHANGE_PROPOSE/latest",
      idempotent: true,
      body: { targetEntity: "SysParam", targetId: "p-1", values: { paramKey: "so.freight.rate", value: "0.11" }, effectiveTime: "2027-01-01T00:00:00Z", reason: "Fuel" },
    });

    // a change waiting: Publish and Withdraw
    const kc = keyOf("kc", "c1", "so.freight", "ch-1");
    const change = await pages.item.render(ctxOf(host, node(kc)));
    expect(checkView(change.view)).toEqual([]);
    expect(change.actions).toEqual(["publish", "withdraw"]);
    expect(change.view[0].rows[1]).toEqual(["New value", "0.12"]);
    await actions.publish(ctxOf(host, node(kc)), {});
    expect(sent.at(-1)!.req).toMatchObject({ path: "/api/processes/CONTROL_CHANGE_PUBLISH/latest", body: { changeId: "ch-1" }, idempotent: true });
    await actions.withdraw(ctxOf(host, node(kc)), {});
    expect(sent.at(-1)!.req).toMatchObject({ path: "/api/processes/CONTROL_CHANGE_WITHDRAW/latest", body: { changeId: "ch-1" } });
  });
});

describe("jabiz: files, reports, issued documents, the access review (D567)", () => {
  it("the table on screen as Excel or PDF, with its filters and sorts; personal information is held, not kept", async () => {
    const { actions } = registry(plugin);
    const { host, sent } = jabiz();
    const q = JSON.stringify({ offset: 0, sorts: [{ column: "orderId", asc: false }], filters: [] });
    const res = await actions.download(ctxOf(host, { ...node(keyOf("q", "c1", "so.list")), params: { "view.q0": q, exportFormat: "pdf" } }), {});
    expect(checkActionResult(res)).toEqual([]);
    expect(sent.at(-1)!.req).toMatchObject({ method: "POST", path: "/api/queries/so.list/export?format=pdf", toFile: true, body: { sorts: [{ field: "orderId", asc: false }] } });
    expect(res.output).toEqual({ type: "file", file: "tmp/call-2.bin", name: "Orders.pdf", mediaType: "application/pdf" });
    expect(res.ephemeral).toBeUndefined();
    // Excel unless said otherwise; a personal template is held in memory only
    const held = await actions.download(ctxOf(host, node(keyOf("q", "c1", "cu.list"))), {});
    expect(held.output).toMatchObject({ name: "Customers.xlsx", mediaType: FILE_FORMATS.xlsx.type });
    expect(held.ephemeral).toBe(true);
    expect(fileName("a/b: c?.", ".pdf")).toBe("a-b- c-.pdf");
    expect(fileName("..", ".pdf")).toBe("jabiz.pdf");
  });

  it("reports: issued (kept by jabiz) or downloaded now; the issued ones are listed, opened, downloaded and checked", async () => {
    const { trees, pages, actions } = registry(plugin);
    const { host, sent } = jabiz();
    const kids = await trees.jabiz.children(ctxOf(host), keyOf("reports", "c1"), 0);
    // the access report belongs to the access review
    expect(kids.nodes.map((n: any) => n.label)).toEqual(["Monthly sales", "Issued reports", "Issued documents"]);
    const r = keyOf("r", "c1", "fin.monthly");
    const page = await pages.item.render(ctxOf(host, node(r)));
    expect(checkView(page.view)).toEqual([]);
    expect(page.actions).toEqual(["issue", "download"]);
    expect(page.view.find((n: any) => n.id === "params").fields.map((f: any) => f.name)).toEqual(["month"]);
    const issued = await actions.issue(ctxOf(host, { ...node(r), params: { month: "2026-11" } }), {});
    expect(checkActionResult(issued)).toEqual([]);
    expect(sent.at(-1)!.req).toMatchObject({ path: "/api/processes/REPORT_ISSUE/latest", idempotent: true, body: { templateId: "fin.monthly", params: { month: "2026-11" } } });

    const list = await pages.item.render(ctxOf(host, node(keyOf("iR", "c1"))));
    expect(checkView(list.view)).toEqual([]);
    expect(list.view[0].rows[0].slice(0, 2)).toEqual(["Monthly sales", "2026-11"]);
    const ir = keyOf("ir", "c1", "rr-1");
    expect(decodeURIComponent(list.view[0].rowTargets[0])).toBe(`node:org.onedesk.jabiz:jabiz/${ir}`);
    const run = await pages.item.render(ctxOf(host, node(ir)));
    expect(checkView(run.view)).toEqual([]);
    expect(run.actions).toEqual(["download", "verify", "keep"]);
    expect(run.view.find((n: any) => n.id === "params").rows).toEqual([["Month", "November 2026"]]);
    const file = await actions.download(ctxOf(host, { ...node(ir), params: { exportFormat: "xlsx" } }), {});
    expect(sent.find((x) => x.req.path === "/api/reports/runs/rr-1/export?format=xlsx")!.req.toFile).toBe(true);
    expect(file.output.name).toBe("Monthly sales.xlsx");
    const v = await actions.verify(ctxOf(host, node(ir)), {});
    expect(v.output.text).toBe(EN["verify.identical"]);
    expect(await trees.jabiz.path(ctxOf(host), ir)).toEqual([keyOf("c", "c1"), keyOf("reports", "c1"), keyOf("iR", "c1"), ir]);

    // an issued document: its data, where it was sent, its PDF as kept
    const docs = await pages.item.render(ctxOf(host, node(keyOf("iD", "c1"))));
    expect(checkView(docs.view)).toEqual([]);
    const dd = keyOf("dd", "c1", "dr-1");
    const doc = await pages.item.render(ctxOf(host, node(dd)));
    expect(checkView(doc.view)).toEqual([]);
    expect(doc.view.find((n: any) => n.id === "source-0").rows).toEqual([["Box"]]);
    expect(doc.view.find((n: any) => n.id === "deliveries").rows[0][2]).toBe("SENT");
    const pdf = await actions.download(ctxOf(host, node(dd)), {});
    expect(sent.at(-2)!.req).toMatchObject({ path: "/api/documents/runs/dr-1/pdf", toFile: true });
    expect(pdf.output).toMatchObject({ name: "Invoice INV-9.pdf", mediaType: "application/pdf" });
  });

  it("the access review: the period, the access report as of its end, the changes and conflicts, the signature", async () => {
    const { pages, actions } = registry(plugin);
    const { host, sent } = jabiz();
    expect(periodOf({ periodFrom: "2026-11-01", periodTo: "2026-11-30" })).toEqual({ from: "2026-11-01T00:00:00Z", to: "2026-12-01T00:00:00Z" });
    expect(periodOf({ periodFrom: "2026-11-30", periodTo: "2026-11-01" })).toBeNull();
    const ar = keyOf("ar", "c1");
    const params = { periodFrom: "2026-11-01", periodTo: "2026-11-30" };
    const page = await pages.item.render(ctxOf(host, { ...node(ar), params }));
    expect(checkView(page.view)).toEqual([]);
    expect(page.actions).toEqual(["issueAccess", "signOff"]);
    expect(page.view.find((n: any) => n.id === "changes").rows[0][4]).toBe("roleId:  → admin");
    expect(page.view.find((n: any) => n.id === "conflicts").rows).toEqual([["Ann", "PAY-APPROVE", "payer, approver"]]);
    expect(sent.some((x) => x.req.path === "/api/security/access-reviews/changes?from=2026-11-01T00%3A00%3A00Z&to=2026-12-01T00%3A00%3A00Z")).toBe(true);

    await actions.issueAccess(ctxOf(host, { ...node(ar), params }), {});
    expect(sent.at(-1)!.req).toMatchObject({ path: "/api/processes/REPORT_ISSUE/latest", body: { templateId: ACCESS_TEMPLATE, params: { asOf: "2026-12-01T00:00:00Z" } } });
    await expect(actions.issueAccess(ctxOf(host, { ...node(ar), params: { periodFrom: "2026-11-01", periodTo: "2999-01-01" } }), {})).rejects.toThrow(EN["review.notEnded"]);
    await expect(actions.signOff(ctxOf(host, { ...node(ar), params }), {})).rejects.toThrow(EN["review.commentNeeded"]);
    await actions.signOff(ctxOf(host, { ...node(ar), params: { ...params, reviewComment: "No findings." } }), {});
    expect(sent.at(-1)!.req).toMatchObject({
      path: "/api/processes/ACCESS_REVIEW_SIGN_OFF/latest",
      body: { periodFrom: "2026-11-01T00:00:00Z", periodTo: "2026-12-01T00:00:00Z", reportRunId: "ra-1", reviewComment: "No findings." },
    });
    // no access report for that period: say to issue it first
    await expect(actions.signOff(ctxOf(host, { ...node(ar), params: { periodFrom: "2026-10-01", periodTo: "2026-10-31", reviewComment: "x" } }), {})).rejects.toThrow(EN["review.reportMissing"]);
  });
});

describe("jabiz: kept in the inbox (stage 6 §8.5, D574)", () => {
  function withLetters(answer: (o: any) => any = () => ({ letter: "L1", refreshed: false })) {
    const j = jabiz();
    const filed: any[] = [];
    (j.host as any).letters = {
      file: vi.fn(async (o: any) => {
        filed.push(o);
        return answer(o);
      }),
    };
    return { ...j, filed };
  }

  it("an issued report: filed as an outside voucher from jabiz with its facts and PDF; again refreshes it", async () => {
    const { actions } = registry(plugin);
    let n = 0;
    const { host, sent, filed } = withLetters(() => ({ letter: "L1", refreshed: n++ > 0 }));
    const ir = keyOf("ir", "c1", "rr-1");
    const r = await actions.keep(ctxOf(host, node(ir)), {});
    expect(checkActionResult(r)).toEqual([]);
    expect(sent.find((x) => x.req.path === "/api/reports/runs/rr-1/export?format=pdf")!.req.toFile).toBe(true);
    expect(filed[0]).toEqual({
      subject: "Monthly sales",
      source: { system: "jabiz", ref: "report:rr-1" },
      pages: [{ name: "Monthly sales", body: { issuer: "QuizBuks staging", number: "rr-1", date: "2026-12-02", note: "Period: 2026-11\nRows: 12" }, files: [{ path: "tmp/call-2.bin", name: "Monthly sales.pdf" }] }],
    });
    expect(r.output).toMatchObject({ type: "link", target: "resource:L1" });
    expect(r.output.label).toContain("kept in the inbox");
    const again = await actions.keep(ctxOf(host, node(ir)), {});
    expect(filed[1].source).toEqual(filed[0].source);
    expect(again.output.label).toContain("refreshed");
  });

  it("an issued document: its number and subject; the PDF jabiz kept", async () => {
    const { actions } = registry(plugin);
    const { host, filed } = withLetters();
    await actions.keep(ctxOf(host, node(keyOf("dd", "c1", "dr-1"))), {});
    expect(filed[0]).toMatchObject({
      subject: "Invoice INV-9",
      source: { system: "jabiz", ref: "document:dr-1" },
      pages: [{ name: "Invoice INV-9", body: { issuer: "QuizBuks staging", number: "INV-9", date: "2026-12-02", note: "About: SalesOrder SO-7" } }],
    });
  });

  it("not kept: a personal template's report; no register says what to do; elsewhere it is not offered", async () => {
    const { actions } = registry(plugin);
    const personal = jabiz((req) =>
      req.path === "/api/reports/runs/rr-1" ? { data: { status: 200, headers: {}, body: JSON.stringify({ run: { ...REPORT_RUN, templateId: "cu.list" } }) } } : undefined,
    );
    const file = vi.fn();
    (personal.host as any).letters = { file };
    await expect(actions.keep(ctxOf(personal.host, node(keyOf("ir", "c1", "rr-1"))), {})).rejects.toThrow(EN["keep.personal"]);
    expect(file).not.toHaveBeenCalled();
    const none = withLetters(() => {
      throw Object.assign(new Error("invalid"), { code: "invalid", params: { reason: "noInbox" } });
    });
    await expect(actions.keep(ctxOf(none.host, node(keyOf("dd", "c1", "dr-1"))), {})).rejects.toThrow(EN["keep.noInbox"]);
    await expect(actions.keep(ctxOf(none.host, node(keyOf("q", "c1", "so.list"))), {})).rejects.toThrow(EN["error.openFile"]);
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
