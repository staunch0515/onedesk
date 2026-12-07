/**
 * Stage 4.5c (docs/blueprint/stages/4-5-web.md §13; D565) against the real kernel: the jabiz connector
 * (plugins-external/org.onedesk.jabiz) on a fake jabiz that answers in jabiz's own formats
 * (docs/handoff/jabiz-console-api.md and jabiz's OpenAPI: `/api/auth/login` with a code asked at sign-in,
 * `/api/auth/step-up`, 403 problems whose violation says `MFA_REQUIRED`, `/api/meta/console|queries|processes` with
 * ETags, `/api/queries/{id}` paging with lower-case row keys, `/api/tasks/mine`, `APPROVAL_DECIDE`).
 *
 * From “New → API connection”: sign in (password, then a code), the approval from “To do” decided with a fresh code,
 * the tree grown from jabiz's description, a list jabiz pages, a row's detail, a row's process form filled in, the
 * table exported whole with its sort (D566), the list downloaded as Excel and saved, a report issued and checked, the
 * access review signed (D567), an object found by its name, a controlled setting proposed and
 * published, the old admin page in one click, sign out with the refresh token. At the end no password, code or
 * token is in the data folder. Nothing real is contacted.
 */
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync } from "node:fs";
import http from "node:http";
import { tmpdir } from "node:os";
import path from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { DEVHOST, OUT, linkAllPlugins, openKernel, rpc, startHost, stopHost, type Host } from "./kernel-host";

test.describe.configure({ mode: "serial" });
// The interface follows the browser's language (D591); this walk reads the English words.
test.use({ locale: "en-US" });
test.setTimeout(120_000);

const PASSWORD = "pw-ODTEST-5c1d";
const SIGN_IN_CODE = "271828";
const STEP_CODE = "161803";
const TOKEN = "TOK-ODTEST-c3b0";
const STEPPED = "TOK2-ODTEST-e912";
const REFRESH = "REF-ODTEST-4a7b";
const ORDER_DS = "urn:jabiz:dataset:default:SalesOrder";
const PARAMS_DS = "urn:jabiz:dataset:platform:SysParam";
const CHANGES_DS = "urn:jabiz:dataset:platform:SysControlChange";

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
      source: { template: "so.list", params: {} },
      tabs: [],
      opens: { page: "so.order", column: "orderId" },
      rowActions: [{ process: "SO_SHIP", version: 1, label: "Ship", inputs: { orderId: { column: "orderId", fixed: true }, note: { column: "customerCode", fixed: false } }, when: { column: "status", values: ["PLACED"] } }],
      pageActions: [],
    },
    { id: "so.order", kind: "detail", label: "Order", group: "sales", key: "orderId", legacy: "/orders/{orderId}", summary: { template: "so.summary" }, sections: [{ id: "history", label: "Changes", legacy: "/orders/{orderId}/history" }], actions: [], approval: { column: "approvalRequestId" } },
    { id: "so.freight", kind: "controlled", label: "Freight", group: "sales", legacy: "/settings/freight", params: ["so.freight.rate"] },
  ],
};
const QUERIES = [
  { id: "so.list", title: "Orders", results: [{ name: "orderId", label: "Order", operators: ["eq", "in"] }, { name: "customerCode", label: "Customer", operators: ["eq", "like"] }, { name: "status", label: "Status", operators: ["eq", "ne"] }], sorts: ["orderId"], filters: ["customerCode", "status"], defaultSort: { field: "orderId", asc: true } },
  { id: "so.summary", title: "Order", results: [{ name: "orderId", label: "Order" }, { name: "customerCode", label: "Customer" }, { name: "approvalRequestId", label: "Approval" }] },
  { id: "fin.monthly", title: "Monthly sales", report: { period: null, landscape: false }, params: { type: "object", properties: { month: { type: "string", title: "Month", maxLength: 7 } } }, results: [], sorts: [], filters: [] },
  { id: "jabiz.security.access_review", title: "Access", report: { period: { from: null, to: "asOf" }, landscape: true }, params: { type: "object", required: ["asOf"], properties: { asOf: { type: "string", format: "date-time" } } }, results: [], sorts: [], filters: [] },
];
// D567: what jabiz's files start with (the kernel looks at the content before it keeps a file).
const XLSX = Buffer.concat([Buffer.from([0x50, 0x4b, 0x03, 0x04]), Buffer.from("fake workbook")]);
const PDF = Buffer.from("%PDF-1.4 fake report\n");
type ReportRun = { runId: string; templateId: string; title: string; period: string; asOf: string; rowCount: number; issuedBy: string; issuedTime: string; supersededBy: null };
const reportRuns: ReportRun[] = [];
let signed: Record<string, unknown> | null = null;
const PROCESSES = [{ name: "SO_SHIP", version: 1, latest: true, label: "Ship the order", requiresMfa: false, input: { type: "object", required: ["orderId"], properties: { orderId: { type: "string", title: "Order" }, note: { type: "string", title: "Note", maxLength: 100 }, boxes: { type: "integer", title: "Boxes" } } } }];
const ORDERS = Array.from({ length: 57 }, (_, i) => ({ orderid: `SO-${String(i + 1).padStart(3, "0")}`, customercode: `C${String((i % 9) + 1).padStart(3, "0")}`, status: i % 3 === 0 ? "SHIPPED" : "PLACED" }));

type Seen = { method: string; url: string; headers: http.IncomingHttpHeaders; body: string };
const seen: Seen[] = [];
let jabiz: http.Server;
let jabizUrl = "";
let base = "";
let host: Host;
let decided = false;
let freightRate = "0.10";
const changes: { id: string; value: string; reason: string; status: string; by: string }[] = [];

function problem(res: http.ServerResponse, status: number, ruleCode: string, message: string) {
  res.writeHead(status, { "content-type": "application/problem+json" });
  res.end(JSON.stringify({ title: "Refused", detail: message, violations: [{ field: null, ruleCode, message }] }));
}

function startJabiz(): Promise<void> {
  jabiz = http.createServer((req, res) => {
    let body = "";
    req.on("data", (c) => (body += c));
    req.on("end", () => {
      const url = decodeURIComponent(req.url ?? "");
      seen.push({ method: req.method ?? "", url, headers: req.headers, body });
      const json = (status: number, v: unknown, headers: Record<string, string> = {}) => {
        res.writeHead(status, { "content-type": "application/json", ...headers });
        res.end(JSON.stringify(v));
      };
      if (url.startsWith("/admin")) {
        res.writeHead(200, { "content-type": "text/html" });
        res.end("<title>jabiz admin</title>");
        return;
      }
      if (url === "/api/auth/login") {
        const b = JSON.parse(body || "{}");
        if (b.userName !== "ann" || b.password !== PASSWORD || b.entry !== "admin") return problem(res, 401, "BAD_CREDENTIALS", "Wrong user name or password.");
        return json(200, { status: "MFA_REQUIRED", challenge: "CH-1", challengeExpiresAt: "2026-12-03T10:05:00Z" });
      }
      if (url === "/api/auth/challenge/verify") {
        const b = JSON.parse(body || "{}");
        if (b.challenge !== "CH-1" || b.code !== SIGN_IN_CODE) return problem(res, 400, "BAD_CODE", "Wrong code.");
        return json(200, { status: "SIGNED_IN", accessToken: TOKEN, tokenType: "Bearer", refreshToken: REFRESH, userId: "u1" });
      }
      const auth = req.headers.authorization ?? "";
      if (auth !== `Bearer ${TOKEN}` && auth !== `Bearer ${STEPPED}`) return problem(res, 401, "UNAUTHENTICATED", "Sign in first.");
      if (url === "/api/auth/step-up") {
        if (JSON.parse(body || "{}").code !== STEP_CODE) return problem(res, 400, "BAD_CODE", "Wrong code.");
        return json(200, { accessToken: STEPPED, mfaAt: "2026-12-03T10:00:00Z" });
      }
      if (url === "/api/auth/logout") return json(200, {});
      if (url === "/api/meta/console") return req.headers["if-none-match"] === '"c1"' ? (res.writeHead(304), res.end()) : json(200, CONSOLE, { etag: '"c1"' });
      if (url === "/api/meta/queries") return json(200, QUERIES, { etag: '"q1"' });
      if (url === "/api/meta/processes") return json(200, PROCESSES, { etag: '"p1"' });
      if (url.startsWith("/api/tasks/mine")) {
        const tasks = [{ taskId: "T-1", type: "fin.invoice", title: "Send the invoice for SO-002", createdTime: "2026-12-01T09:00:00Z", link: "/invoices/SO-002" }];
        if (!decided) tasks.unshift({ taskId: "T-9", type: "approval", subjectId: "R-9", title: "Approve order SO-007", createdTime: "2026-12-02T09:00:00Z" } as never);
        return json(200, { tasks, total: tasks.length });
      }
      if (url === "/api/queries/so.list") {
        const q = JSON.parse(body || "{}");
        let rows = ORDERS.slice();
        for (const f of q.filters ?? []) rows = rows.filter((r) => (f.op === "eq" ? r[f.field.toLowerCase() as "status"] === f.value : f.op === "ne" ? r[f.field.toLowerCase() as "status"] !== f.value : true));
        const s = q.sorts?.[0];
        if (s) rows.sort((a, b) => (a.orderid < b.orderid ? -1 : 1) * (s.asc ? 1 : -1));
        const limit = Math.min(q.limit ?? 50, 20); // this data view's maxQueryBatchSize
        return json(200, { items: rows.slice(q.offset, q.offset + limit), total: rows.length, offset: q.offset, limit });
      }
      if (url === "/api/queries/so.list/export?format=csv") {
        // jabiz's export: every row, with the filters and sorts (paging ignored)
        const q = JSON.parse(body || "{}");
        const rows = ORDERS.slice();
        const s = q.sorts?.[0];
        if (s) rows.sort((a, b) => (a.orderid < b.orderid ? -1 : 1) * (s.asc ? 1 : -1));
        res.writeHead(200, { "content-type": "text/csv" });
        res.end(["Order,Customer,Status", ...rows.map((r) => `${r.orderid},${r.customercode},${r.status}`)].join("\r\n") + "\r\n");
        return;
      }
      if (url === "/api/meta/datasets") return json(200, [{ id: ORDER_DS, entity: "SalesOrder", label: "Sales orders", isDefault: true }]);
      if (url === "/api/meta/entities/SalesOrder") return json(200, { entity: "SalesOrder", display: "orderNo", fields: [{ name: "orderNo", label: "Order number" }, { name: "customerCode", label: "Customer" }], references: [] });
      if (url.startsWith(`/api/datasets/${ORDER_DS}/lookup?`)) {
        const q = (new URL(`http://x${url}`).searchParams.get("q") ?? "").toLowerCase();
        return json(200, ORDERS.filter((o) => o.orderid.toLowerCase().includes(q)).slice(0, 20).map((o) => ({ id: `id-${o.orderid}`, label: o.orderid })));
      }
      const obj = /^\/api\/datasets\/urn:jabiz:dataset:default:SalesOrder\/entities\/id-(SO-\d+)(\/history)?$/.exec(url);
      if (obj) {
        const o = ORDERS.find((x) => x.orderid === obj[1]);
        if (!o) return problem(res, 404, "NOT_FOUND", "No such order.");
        return obj[2] ? json(200, [{ version: 1, action: "INSERT", actor: "u2" }]) : json(200, { id: `id-${o.orderid}`, entityType: "SalesOrder", attributes: { orderNo: o.orderid, customerCode: o.customercode } });
      }
      if (url === `/api/datasets/${PARAMS_DS}/query`) return json(200, { items: [{ id: "p-1", attributes: { paramKey: "so.freight.rate", value: freightRate, description: "Freight rate" } }], total: 1, offset: 0, limit: 100 });
      const toItem = (c: (typeof changes)[number]) => ({ id: c.id, attributes: { targetEntity: "SysParam", targetId: "p-1", changeAction: "UPSERT", changeValues: JSON.stringify({ paramKey: "so.freight.rate", value: c.value }), reason: c.reason, status: c.status, proposedBy: c.by } });
      if (url === `/api/datasets/${CHANGES_DS}/query`) return json(200, { items: changes.filter((c) => c.status === "PROPOSED").map(toItem), total: 0, offset: 0, limit: 100 });
      const ch = new RegExp(`^/api/datasets/${CHANGES_DS}/entities/(.+)$`).exec(url);
      if (ch) {
        const c = changes.find((x) => x.id === ch[1]);
        return c ? json(200, toItem(c)) : problem(res, 404, "NOT_FOUND", "No such change.");
      }
      if (url === "/api/processes/CONTROL_CHANGE_PROPOSE/latest") {
        const b = JSON.parse(body || "{}");
        // ann proposes; in this fake a colleague's change is already waiting to be published by her
        changes.push({ id: `ch-${changes.length + 1}`, value: b.values.value, reason: b.reason, status: "PROPOSED", by: "ann" });
        return json(200, { output: { changeId: `ch-${changes.length}`, status: "PROPOSED", targetId: "p-1" } });
      }
      if (url === "/api/processes/CONTROL_CHANGE_PUBLISH/latest") {
        const c = changes.find((x) => x.id === JSON.parse(body || "{}").changeId);
        if (!c) return problem(res, 404, "NOT_FOUND", "No such change.");
        if (c.by === "ann") return problem(res, 422, "CONTROL_SAME_PERSON", "The person who proposed a change cannot publish it.");
        c.status = "PUBLISHED";
        freightRate = c.value;
        return json(200, { output: { changeId: c.id, status: "PUBLISHED", targetId: "p-1" } });
      }
      if (url === "/api/queries/so.summary") {
        const id = JSON.parse(body || "{}").params?.orderId;
        const o = ORDERS.find((x) => x.orderid === id);
        return json(200, { items: o ? [{ ...o, approvalrequestid: id === "SO-007" && !decided ? "R-9" : null }] : [], offset: 0, limit: 1 });
      }
      if (url === "/api/processes/APPROVAL_DECIDE/latest") {
        if (auth !== `Bearer ${STEPPED}`) return problem(res, 403, "MFA_REQUIRED", "A recent verification is needed.");
        decided = true;
        return json(200, { output: { status: "APPROVED" } });
      }
      if (url === "/api/processes/SO_SHIP/1") return json(200, { output: { shipped: JSON.parse(body || "{}").orderId } });
      // D567: files, reports and the access review
      const file = (bytes: Buffer, type: string) => (res.writeHead(200, { "content-type": type }), res.end(bytes));
      if (url === "/api/queries/so.list/export?format=xlsx") return file(XLSX, "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet");
      if (url === "/api/processes/REPORT_ISSUE/latest") {
        const b = JSON.parse(body || "{}");
        const access = b.templateId === "jabiz.security.access_review";
        const run: ReportRun = { runId: `rr-${reportRuns.length + 1}`, templateId: b.templateId, title: access ? "Access" : "Monthly sales", period: access ? "" : String(b.params?.month ?? ""), asOf: access ? b.params.asOf : new Date().toISOString(), rowCount: access ? 7 : 12, issuedBy: "ann", issuedTime: new Date().toISOString(), supersededBy: null };
        reportRuns.push(run);
        return json(200, { processSeqId: reportRuns.length, output: { runId: run.runId, rowCount: run.rowCount, contentHash: "h", templateVersion: "1", recomputable: true } });
      }
      if (url.startsWith("/api/reports/runs?")) {
        const t = new URL(`http://x${url}`).searchParams.get("template");
        return json(200, reportRuns.filter((r) => !t || r.templateId === t).slice().reverse());
      }
      const rr = /^\/api\/reports\/runs\/([^/?]+)(\/verify|\/export\?format=(\w+))?$/.exec(url);
      if (rr) {
        const run = reportRuns.find((r) => r.runId === rr[1]);
        if (!run) return problem(res, 404, "NOT_FOUND", "Unknown report run.");
        if (rr[2] === "/verify") return json(200, { verdict: "identical", recomputable: true, contentHash: "h", currentHash: "h" });
        if (rr[3]) return rr[3] === "pdf" ? file(PDF, "application/pdf") : file(XLSX, "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet");
        return json(200, { run, params: {}, parameters: [{ label: "Month", value: run.period }], columns: [] });
      }
      if (url.startsWith("/api/documents/runs?")) return json(200, []);
      if (url.startsWith("/api/security/access-reviews/changes?")) return json(200, { hash: "h", items: [{ recordNo: 1, recordedTime: "2026-11-05T10:00:00Z", actorId: "root", entityType: "SecUserRole", entityId: "bob", action: "INSERT", changes: { roleId: { before: null, after: "payer" } } }] });
      if (url === "/api/security/access-reviews/conflicts") return json(200, { hash: "h", items: [{ userId: "bob", userName: "Bob", ruleCode: "PAY-APPROVE", left: [], right: [], roles: ["payer", "approver"], wildcard: false }] });
      if (url === "/api/security/access-reviews") return json(200, signed ? [signed] : []);
      if (url === "/api/processes/ACCESS_REVIEW_SIGN_OFF/latest") {
        if (auth !== `Bearer ${STEPPED}`) return problem(res, 403, "MFA_REQUIRED", "A recent verification is needed.");
        const b = JSON.parse(body || "{}");
        const run = reportRuns.find((r) => r.runId === b.reportRunId);
        if (!run || run.asOf !== b.periodTo) return problem(res, 422, "ACCESS_REVIEW_REPORT", "Not the access report of this period.");
        signed = { reviewId: "rv-1", periodFrom: b.periodFrom, periodTo: b.periodTo, reviewer: "ann", signedAt: new Date().toISOString(), comment: b.reviewComment, conflicts: [] };
        return json(200, { output: { reviewId: "rv-1", changesCount: 1, conflictsCount: 1 } });
      }
      res.writeHead(404);
      res.end();
    });
  });
  return new Promise((r) =>
    jabiz.listen(0, "127.0.0.1", () => {
      jabizUrl = `http://127.0.0.1:${(jabiz.address() as { port: number }).port}`;
      r();
    }),
  );
}

test.beforeAll(async () => {
  if (process.env.ONEDESK_E2E_REQUIRE_DEVHOST === "1") expect(existsSync(DEVHOST), `onedesk-devhost not built at ${DEVHOST}`).toBe(true);
  else test.skip(!existsSync(DEVHOST), `onedesk-devhost not built (${DEVHOST})`);
  await startJabiz();
  changes.push({ id: "ch-0", value: "0.12", reason: "Fuel costs", status: "PROPOSED", by: "bob" });
  base = realpathSync(mkdtempSync(path.join(tmpdir(), "od-s45c-")));
  const plugins = path.join(base, "plugins");
  mkdirSync(plugins);
  linkAllPlugins(plugins);
  host = await startHost(path.join(base, "data"), {}, plugins);
});
test.afterAll(async () => {
  if (host) await stopHost(host);
  jabiz?.close();
  if (base) rmSync(base, { recursive: true, force: true });
});

const tb = (page: Page, n: string) => page.getByRole("textbox", { name: n, exact: true });
const treeItem = (page: Page, name: string | RegExp) => page.getByRole("treeitem", { name });
const showView = async (page: Page, name: string) => {
  const b = page.getByRole("navigation", { name: "Views" }).getByRole("button", { name, exact: true });
  if ((await b.getAttribute("aria-pressed")) !== "true") await b.click();
};
const grepData = (word: string): string => {
  try {
    return execFileSync("/usr/bin/grep", ["-rl", "--binary-files=text", word, path.join(base, "data")], { encoding: "utf8" });
  } catch {
    return "";
  }
};

test("jabiz: sign in with a code, approve with a fresh code, the pages jabiz describes, the old admin page in one click", async ({ page, context }) => {
  await openKernel(page, host);

  // New → API connection, system jabiz; the password and then a code, each typed once in a dialog.
  await page.getByRole("button", { name: "New", exact: true }).first().click();
  await page.getByRole("menuitem", { name: "API connection", exact: true }).click();
  await tb(page, "Address").fill(jabizUrl);
  await page.getByRole("combobox", { name: "System" }).click();
  await page.getByRole("option", { name: "jabiz", exact: true }).click();
  await tb(page, "Name").fill("QuizBuks (staging)");
  await tb(page, "Name").press("Enter");
  await page.keyboard.press("Meta+s");
  await page.getByRole("button", { name: "Sign in", exact: true }).click();
  const signIn = page.getByRole("dialog", { name: "Sign in to jabiz" });
  await expect(signIn).toBeVisible();
  await signIn.getByLabel("User name").fill("ann");
  await signIn.getByLabel("Password").fill(PASSWORD);
  await signIn.getByRole("button", { name: "Continue" }).click();
  const code = page.getByRole("dialog", { name: "Sign in to jabiz" });
  await expect(code.getByLabel("Verification code")).toBeVisible({ timeout: 15_000 });
  await code.getByLabel("Verification code").fill(SIGN_IN_CODE);
  await code.getByRole("button", { name: "Continue" }).click();
  await expect(page.getByText("Signed in. The sign-in is kept in memory only, until you sign out.")).toBeVisible({ timeout: 15_000 });
  expect(JSON.parse(seen.find((s) => s.url === "/api/auth/challenge/verify")!.body)).toEqual({ challenge: "CH-1", code: SIGN_IN_CODE });
  await page.screenshot({ path: path.join(OUT, "s45c-signed-in.png") });

  // To do: OneDesk's own changes to review, then jabiz's to-dos; the approval is decided here with a fresh code.
  await showView(page, "To do");
  await expect(treeItem(page, /^Changes to review/)).toBeVisible();
  await treeItem(page, /^jabiz/).click();
  await page.keyboard.press("ArrowRight");
  const task = treeItem(page, /Approve order SO-007 · QuizBuks \(staging\)/);
  await expect(task).toBeVisible();
  await task.click();
  await expect(page.getByRole("heading", { name: "Approve order SO-007" }).first()).toBeVisible();
  await expect(page.getByRole("button", { name: "Run", exact: true }), "only an approval's buttons").toHaveCount(0);
  await page.getByRole("textbox", { name: "Reason" }).fill("Price checked");
  await page.getByRole("button", { name: "Approve", exact: true }).click();
  const verify = page.getByRole("dialog", { name: "jabiz wants a verification code" });
  await expect(verify).toBeVisible({ timeout: 15_000 });
  await verify.getByLabel("Verification code").fill(STEP_CODE);
  await verify.getByRole("button", { name: "Continue" }).click();
  await expect(page.getByText("Approved.").first()).toBeVisible({ timeout: 15_000 });
  const decisions = seen.filter((s) => s.url === "/api/processes/APPROVAL_DECIDE/latest");
  expect(decisions).toHaveLength(2);
  expect(JSON.parse(decisions[1]!.body)).toEqual({ requestId: "R-9", decision: "APPROVE", reason: "Price checked" });
  expect(decisions[1]!.headers["idempotency-key"]).toBe(decisions[0]!.headers["idempotency-key"]);
  expect(decisions[1]!.headers["accept-language"]).toBe("en-US");
  await page.screenshot({ path: path.join(OUT, "s45c-approved.png") });

  // The tree jabiz describes: a group, a list jabiz pages (20 rows at a time, its own limit), a row's detail.
  await showView(page, "jabiz");
  await treeItem(page, "QuizBuks (staging)").click();
  await page.keyboard.press("ArrowRight");
  await treeItem(page, "Sales").click();
  await page.keyboard.press("ArrowRight");
  await treeItem(page, "Sales orders").click();
  await expect(page.getByText("1–20 of 57")).toBeVisible({ timeout: 15_000 });
  await page.getByRole("button", { name: "Next page" }).click();
  await expect(page.getByText("21–40 of 57")).toBeVisible();
  await page.getByRole("button", { name: "Previous page" }).click();
  await expect(page.getByText("1–20 of 57")).toBeVisible();
  await page.screenshot({ path: path.join(OUT, "s45c-orders.png") });
  const metaAsks = seen.filter((s) => s.url === "/api/meta/console");
  expect(metaAsks.some((s) => s.headers["if-none-match"] === '"c1"'), "the description is asked again with its ETag").toBe(true);

  // A row's button opens the process's form with the row's values in it; Run sends it.
  await page.getByRole("row", { name: /SO-002/ }).getByRole("button", { name: "Ship" }).click();
  await expect(page.getByRole("textbox", { name: "Note" })).toHaveValue("C002");
  await page.getByRole("textbox", { name: "Boxes" }).fill("2");
  await page.getByRole("button", { name: "Run", exact: true }).click();
  await expect(page.getByText("Ship the order: done.").first()).toBeVisible({ timeout: 15_000 });
  expect(JSON.parse(seen.filter((s) => s.url === "/api/processes/SO_SHIP/1").at(-1)!.body)).toEqual({ orderId: "SO-002", note: "C002", boxes: 2 });

  // A row opens its detail page; what stays on the old admin page opens there.
  await treeItem(page, "Sales orders").click();
  await page.getByRole("row", { name: /SO-007/ }).dblclick();
  await expect(page.getByRole("cell", { name: "C007" })).toBeVisible({ timeout: 15_000 });
  const history = context.waitForEvent("page");
  await page.getByRole("row", { name: /Changes/ }).getByRole("button", { name: "Open in a new tab" }).click();
  const h = await history;
  await h.waitForLoadState();
  expect(h.url()).toBe(`${jabizUrl}/admin/orders/SO-007/history`);
  await h.close();

  // Export: the whole table as jabiz exports it, sorted as on screen (D566); kept, and saved from the result area.
  await treeItem(page, "Sales orders").click();
  await expect(page.getByText("1–20 of 57")).toBeVisible({ timeout: 15_000 });
  await page.getByRole("columnheader", { name: /Order/ }).click();
  await expect(page.getByRole("columnheader", { name: /Order/ })).toHaveAttribute("aria-sort", "ascending");
  await page.getByRole("columnheader", { name: /Order/ }).click();
  await expect(page.getByRole("columnheader", { name: /Order/ })).toHaveAttribute("aria-sort", "descending");
  await page.getByRole("button", { name: "Export", exact: true }).click();
  // The result area only: a slow query also shows "#4 · 57 rows · 925 ms" in the status bar (D797).
  await expect(page.getByRole("region", { name: "Result area" }).getByText(/57 rows/).first()).toBeVisible({ timeout: 15_000 });
  const exported = seen.filter((s) => s.url === "/api/queries/so.list/export?format=csv").at(-1)!;
  expect(JSON.parse(exported.body)).toEqual({ params: {}, filters: [], sorts: [{ field: "orderId", asc: false }] });
  await expect(page.getByRole("region", { name: "Result area" }).getByRole("row").nth(1)).toContainText("SO-057");
  await expect(page.getByRole("button", { name: "Export CSV" })).toBeEnabled();
  await page.screenshot({ path: path.join(OUT, "s45c-export.png") });

  // Find: an object by the name it is shown by; it opens with its fields and changes.
  await treeItem(page, "Find").click();
  await page.getByRole("textbox", { name: "Name contains" }).fill("so-04");
  await page.getByRole("textbox", { name: "Name contains" }).press("Enter");
  await expect(page.getByRole("row", { name: /SO-041/ })).toBeVisible({ timeout: 15_000 });
  await page.getByRole("row", { name: /SO-041/ }).dblclick();
  await expect(page.getByRole("cell", { name: "Order number" })).toBeVisible({ timeout: 15_000 });
  await expect(page.getByRole("cell", { name: "INSERT" })).toBeVisible();
  await page.screenshot({ path: path.join(OUT, "s45c-find.png") });

  // A controlled setting: the value now, a colleague's change to publish (a fresh code), ann's own proposal.
  await treeItem(page, "Freight").click();
  await expect(page.getByRole("row", { name: /so\.freight\.rate.*0\.10/ })).toBeVisible({ timeout: 15_000 });
  await page.getByRole("row", { name: /Fuel costs/ }).dblclick();
  await expect(page.getByRole("button", { name: "Publish", exact: true })).toBeVisible({ timeout: 15_000 });
  await page.getByRole("button", { name: "Publish", exact: true }).click();
  await expect(page.getByText("Published.").first()).toBeVisible({ timeout: 15_000 });
  expect(freightRate).toBe("0.12");
  await treeItem(page, "Freight").click();
  await expect(page.getByRole("row", { name: /so\.freight\.rate.*0\.12/ })).toBeVisible({ timeout: 15_000 });
  await page.getByRole("row", { name: /so\.freight\.rate/ }).getByRole("button", { name: "Propose a new value" }).click();
  await expect(page.getByRole("textbox", { name: "New value" })).toHaveValue("0.12", { timeout: 15_000 });
  await page.getByRole("textbox", { name: "New value" }).fill("0.15");
  await page.getByRole("textbox", { name: "Reason" }).fill("Winter rates");
  await page.getByRole("button", { name: "Propose", exact: true }).click();
  await expect(page.getByText("Proposed a new value for so.freight.rate. Another person must publish it.").first()).toBeVisible({ timeout: 15_000 });
  expect(JSON.parse(seen.filter((s) => s.url === "/api/processes/CONTROL_CHANGE_PROPOSE/latest").at(-1)!.body)).toEqual({
    targetEntity: "SysParam",
    targetId: "p-1",
    values: { paramKey: "so.freight.rate", value: "0.15" },
    reason: "Winter rates",
  });
  await page.screenshot({ path: path.join(OUT, "s45c-controlled.png") });

  // D567: the list as Excel: a file kept beside the run, saved where the person says (a path box in the browser).
  await treeItem(page, "Sales orders").click();
  await expect(page.getByText(/of 57/)).toBeVisible({ timeout: 15_000 });
  await page.getByRole("button", { name: "Download", exact: true }).click();
  const result = page.getByRole("region", { name: "Result area" });
  await expect(result.getByText("Orders.xlsx", { exact: true })).toBeVisible({ timeout: 15_000 });
  await result.getByRole("button", { name: "Save the file" }).last().click();
  const saved = path.join(base, "Orders.xlsx");
  await page.getByRole("textbox", { name: "File path" }).fill(saved);
  await page.getByRole("button", { name: "Export", exact: true }).last().click();
  await expect.poll(() => existsSync(saved), { timeout: 15_000 }).toBe(true);
  expect(readFileSync(saved).equals(XLSX)).toBe(true);
  await page.screenshot({ path: path.join(OUT, "s45c-download.png") });

  // A report: issued (jabiz keeps it), opened from the result, checked, downloaded as PDF.
  await treeItem(page, "Reports").click();
  await treeItem(page, "Monthly sales").click();
  await page.getByRole("textbox", { name: "Month" }).fill("2026-11");
  await page.getByRole("button", { name: "Issue", exact: true }).click();
  await page.getByRole("region", { name: "Result area" }).getByRole("button", { name: "Monthly sales: issued (12 rows). Open it." }).first().click();
  await expect(page.getByRole("cell", { name: "Data as of" })).toBeVisible({ timeout: 15_000 });
  await page.getByRole("button", { name: "Check it still matches", exact: true }).click();
  await expect(page.getByText(/It matches/).first()).toBeVisible({ timeout: 15_000 });
  await page.screenshot({ path: path.join(OUT, "s45c-report.png") });

  // Stage 6 §8.5 (D574): the issued report kept in the register of letters received, as an outside voucher from jabiz;
  // kept again after jabiz changed it, the same one is refreshed and the old stays in its history.
  type Kid = { key: string; label: string };
  const kids = async (parent: string) => (await rpc<{ nodes: Kid[] }>(page, host, "tree.children", { tree: "resources", parent })).nodes;
  const inbox = (await rpc<{ page: { resourceId: string } }>(page, host, "page.save", { target: "new:org.onedesk.inbox:inbox", changes: { name: "Letters received" } })).page.resourceId;
  const results = page.getByRole("region", { name: "Result area" });
  await page.getByRole("button", { name: "Keep in the inbox", exact: true }).click();
  await expect(results.getByRole("button", { name: /Monthly sales: kept in the inbox/ }).first()).toBeVisible({ timeout: 15_000 });
  await page.screenshot({ path: path.join(OUT, "s6-jabiz-kept.png") });
  const filings = await kids(inbox);
  expect(filings.map((n) => n.label)).toEqual(["Monthly sales"]);
  const voucher = (await kids(filings[0]!.key))[0]!.key;
  const before = (await rpc<unknown[]>(page, host, "resource.history", { id: voucher })).length;
  reportRuns[0]!.rowCount = 13;
  await page.getByRole("button", { name: "Keep in the inbox", exact: true }).click();
  await expect(results.getByRole("button", { name: /Monthly sales: refreshed in the inbox/ }).first()).toBeVisible({ timeout: 15_000 });
  expect((await kids(inbox)).length).toBe(1);
  expect((await rpc<unknown[]>(page, host, "resource.history", { id: voucher })).length).toBeGreaterThan(before);
  const kept = await rpc<{ body: Record<string, unknown> }>(page, host, "resource.get", { id: voucher });
  expect(kept.body.note).toContain("13");
  expect((kept.body.original as { name: string; type: string }[])[0]).toMatchObject({ name: "Monthly sales.pdf", type: "application/pdf" });
  // Opened from the result: the filing says it is not signed and came from jabiz.
  await results.getByRole("button", { name: /Monthly sales: refreshed in the inbox/ }).first().click();
  await expect(page.getByText(/Not signed · Fetched from jabiz/).first()).toBeVisible({ timeout: 15_000 });
  await page.screenshot({ path: path.join(OUT, "s6-jabiz-filing.png") });

  // The access review: the period, the access report as of its end, the changes and conflicts, the signature
  // (jabiz always asks for a recent code; the token from the approval above is still fresh in this fake).
  await treeItem(page, "Access review").click();
  await page.getByLabel("First day").fill("2026-11-01");
  await page.getByLabel("Last day").fill("2026-11-30");
  await expect(page.getByRole("cell", { name: "PAY-APPROVE" })).toBeVisible({ timeout: 15_000 });
  await expect(page.getByText("roleId:  → payer")).toBeVisible({ timeout: 15_000 });
  await page.getByRole("button", { name: "Issue the access report", exact: true }).click();
  await expect(page.getByText(/The access report is issued \(7 rows\)/).first()).toBeVisible({ timeout: 15_000 });
  expect(JSON.parse(seen.filter((s) => s.url === "/api/processes/REPORT_ISSUE/latest").at(-1)!.body)).toEqual({ templateId: "jabiz.security.access_review", params: { asOf: "2026-12-01T00:00:00Z" } });
  await page.getByRole("textbox", { name: "Conclusion" }).fill("Bob's payer role was approved by finance.");
  await page.getByRole("button", { name: "Sign the review", exact: true }).click();
  await expect(page.getByText("Signed: 1 changes and 1 conflicts reviewed.").first()).toBeVisible({ timeout: 15_000 });
  expect(JSON.parse(seen.filter((s) => s.url === "/api/processes/ACCESS_REVIEW_SIGN_OFF/latest").at(-1)!.body)).toEqual({
    periodFrom: "2026-11-01T00:00:00Z",
    periodTo: "2026-12-01T00:00:00Z",
    reportRunId: "rr-2",
    reviewComment: "Bob's payer role was approved by finance.",
  });
  await expect(page.getByRole("cell", { name: "Bob's payer role was approved by finance." })).toBeVisible({ timeout: 15_000 });
  await page.screenshot({ path: path.join(OUT, "s45c-access-review.png") });

  // The old admin page: one click on the tree.
  const admin = context.waitForEvent("page");
  await treeItem(page, "Old admin page").click();
  const f = await admin;
  await f.waitForLoadState();
  expect(f.url()).toBe(`${jabizUrl}/admin/`);
  await f.close();

  // Sign out: jabiz is told with the latest token.
  await showView(page, "Resources");
  await treeItem(page, "QuizBuks (staging)").dblclick();
  await page.getByRole("button", { name: "Sign out", exact: true }).click();
  await expect(page.getByText("Not signed in. Use “Sign in” above.")).toBeVisible({ timeout: 15_000 });
  const logout = seen.filter((s) => s.url === "/api/auth/logout").at(-1)!;
  expect(logout.headers.authorization).toBe(`Bearer ${STEPPED}`);
  // D566: jabiz's sign-out gets the refresh token the sign-in answer gave.
  expect(JSON.parse(logout.body)).toEqual({ entry: "admin", refreshToken: REFRESH });

  for (const word of [PASSWORD, SIGN_IN_CODE, STEP_CODE, TOKEN, STEPPED, REFRESH]) expect(grepData(word), `${word} is in the data folder`).toBe("");

  // D574: with the jabiz plugin turned off, the outside voucher still shows (it is the letters plugin's page).
  await rpc(page, host, "plugin.setEnabled", { plugin: "org.onedesk.jabiz", enabled: false });
  await page.reload();
  await showView(page, "Resources");
  await page.getByRole("button", { name: "Expand all" }).first().click();
  await page.getByRole("treeitem", { name: "Monthly sales", exact: true }).last().click();
  await expect(page.getByText("Not signed", { exact: true })).toBeVisible({ timeout: 15_000 });
  await expect(page.getByText("Monthly sales.pdf", { exact: true })).toBeVisible();
  await page.screenshot({ path: path.join(OUT, "s6-jabiz-off.png") });
});
