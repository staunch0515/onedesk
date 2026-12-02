/**
 * Stage 4.5c (docs/blueprint/stages/4-5-web.md §13; D565) against the real kernel: the jabiz connector
 * (plugins-external/org.onedesk.jabiz) on a fake jabiz that answers in jabiz's own formats
 * (docs/handoff/jabiz-console-api.md and jabiz's OpenAPI: `/api/auth/login` with a code asked at sign-in,
 * `/api/auth/step-up`, 403 problems whose violation says `MFA_REQUIRED`, `/api/meta/console|queries|processes` with
 * ETags, `/api/queries/{id}` paging with lower-case row keys, `/api/tasks/mine`, `APPROVAL_DECIDE`).
 *
 * From “New → API connection”: sign in (password, then a code), the approval from “To do” decided with a fresh code,
 * the tree grown from jabiz's description, a list jabiz pages, a row's detail, a row's process form filled in, the
 * controlled settings on the old admin page in one click, sign out. At the end no password, code or token is in
 * the data folder. Nothing real is contacted.
 */
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync } from "node:fs";
import http from "node:http";
import { tmpdir } from "node:os";
import path from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { DEVHOST, OUT, linkAllPlugins, openKernel, startHost, stopHost, type Host } from "./kernel-host";

test.describe.configure({ mode: "serial" });
test.setTimeout(120_000);

const PASSWORD = "pw-ODTEST-5c1d";
const SIGN_IN_CODE = "271828";
const STEP_CODE = "161803";
const TOKEN = "TOK-ODTEST-c3b0";
const STEPPED = "TOK2-ODTEST-e912";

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
];
const PROCESSES = [{ name: "SO_SHIP", version: 1, latest: true, label: "Ship the order", requiresMfa: false, input: { type: "object", required: ["orderId"], properties: { orderId: { type: "string", title: "Order" }, note: { type: "string", title: "Note", maxLength: 100 }, boxes: { type: "integer", title: "Boxes" } } } }];
const ORDERS = Array.from({ length: 57 }, (_, i) => ({ orderid: `SO-${String(i + 1).padStart(3, "0")}`, customercode: `C${String((i % 9) + 1).padStart(3, "0")}`, status: i % 3 === 0 ? "SHIPPED" : "PLACED" }));

type Seen = { method: string; url: string; headers: http.IncomingHttpHeaders; body: string };
const seen: Seen[] = [];
let jabiz: http.Server;
let jabizUrl = "";
let base = "";
let host: Host;
let decided = false;

function problem(res: http.ServerResponse, status: number, ruleCode: string, message: string) {
  res.writeHead(status, { "content-type": "application/problem+json" });
  res.end(JSON.stringify({ title: "Refused", detail: message, violations: [{ field: null, ruleCode, message }] }));
}

function startJabiz(): Promise<void> {
  jabiz = http.createServer((req, res) => {
    let body = "";
    req.on("data", (c) => (body += c));
    req.on("end", () => {
      const url = req.url ?? "";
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
        return json(200, { status: "SIGNED_IN", accessToken: TOKEN, tokenType: "Bearer", refreshToken: "R-1", userId: "u1" });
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

  // The controlled settings: one click on the tree opens the old admin page.
  const freight = context.waitForEvent("page");
  await treeItem(page, "Freight").click();
  const f = await freight;
  await f.waitForLoadState();
  expect(f.url()).toBe(`${jabizUrl}/admin/settings/freight`);
  await f.close();

  // Sign out: jabiz is told with the latest token.
  await showView(page, "Resources");
  await treeItem(page, "QuizBuks (staging)").dblclick();
  await page.getByRole("button", { name: "Sign out", exact: true }).click();
  await expect(page.getByText("Not signed in. Use “Sign in” above.")).toBeVisible({ timeout: 15_000 });
  expect(seen.filter((s) => s.url === "/api/auth/logout").at(-1)!.headers.authorization).toBe(`Bearer ${STEPPED}`);

  for (const word of [PASSWORD, SIGN_IN_CODE, STEP_CODE, TOKEN, STEPPED]) expect(grepData(word), `${word} is in the data folder`).toBe("");
});
