/**
 * Stage 4.5b step 3 (docs/blueprint/stages/4-5-web.md §9, §10, §12; D562–D564) against the real kernel, from
 * “New → API connection”: a connection to a fake ERP through its connector (e2e/fixtures/s45-plugins), signing in
 * with a password typed once, the ERP's approvals in “To do”, an approval that needs a verification code done where
 * the ERP keeps it, the ERP's orders as a table it pages, sorts and filters, its old admin page in a new tab, and
 * signing out. At the end neither the password, the tokens nor the value shown but not kept is in the data folder.
 *
 * The fake ERP is a local HTTP server started here; nothing real is contacted.
 */
import { execFileSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync } from "node:fs";
import http from "node:http";
import { tmpdir } from "node:os";
import path from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { DEVHOST, OUT, ROOT, linkAllPlugins, openKernel, rpc, startHost, stopHost, type Host } from "./kernel-host";

test.describe.configure({ mode: "serial" });
// The interface follows the browser's language (D591); this walk reads the English words.
test.use({ locale: "en-US" });
test.setTimeout(120_000);

const PASSWORD = "pw-ODTEST-81c2";
const TOKEN = "TOK-ODTEST-a9e1";
const STEPPED = "TOK2-ODTEST-77f0";
const CODE = "314159";
const PHONE = "+1 555 0100 ODTEST";

type Seen = { method: string; url: string; headers: http.IncomingHttpHeaders; body: string };
const seen: Seen[] = [];
let erp: http.Server;
let erpUrl = "";
let base = "";
let host: Host;
const ORDERS = Array.from({ length: 57 }, (_, i) => ({ no: `SO-${String(i + 1).padStart(3, "0")}`, customer: `Customer ${String.fromCharCode(65 + (i % 26))}`, state: i % 4 === 0 ? "shipped" : "open" }));

function startErp(): Promise<void> {
  erp = http.createServer((req, res) => {
    let body = "";
    req.on("data", (c) => (body += c));
    req.on("end", () => {
      seen.push({ method: req.method ?? "", url: req.url ?? "", headers: req.headers, body });
      const send = (status: number, data: unknown) => {
        res.writeHead(status, { "content-type": "application/json" });
        res.end(JSON.stringify(data));
      };
      const auth = req.headers.authorization ?? "";
      const signedIn = auth === `Bearer ${TOKEN}` || auth === `Bearer ${STEPPED}`;
      const url = req.url ?? "";
      if (url === "/api/auth/login") {
        const b = JSON.parse(body || "{}");
        return b.user === "ann" && b.password === PASSWORD ? send(200, { accessToken: TOKEN, expiresIn: 3600 }) : send(401, { code: "BAD_LOGIN" });
      }
      if (url === "/admin/reports") {
        res.writeHead(200, { "content-type": "text/html" });
        return res.end("<title>Old reports</title><h1>Old reports</h1>");
      }
      if (!signedIn) return send(401, { code: "UNAUTHENTICATED" });
      if (url === "/api/auth/logout") return send(200, {});
      if (url === "/api/auth/step-up") return JSON.parse(body || "{}").code === CODE ? send(200, { accessToken: STEPPED }) : send(403, { code: "BAD_CODE" });
      if (url === "/api/tasks") return send(200, { tasks: [{ id: "7", title: "Approve order SO-007", at: "2026-12-02T09:00:00Z" }] });
      if (url === "/api/tasks/7") return send(200, { title: "Approve order SO-007", detail: "3 items, 1,240.00", phone: PHONE });
      if (url === "/api/tasks/7/approve") return auth === `Bearer ${STEPPED}` ? send(200, { ok: true }) : send(403, { code: "MFA_REQUIRED" });
      if (url === "/api/orders/query") {
        const q = JSON.parse(body || "{}");
        let rows = ORDERS.slice();
        for (const f of q.filters ?? []) rows = rows.filter((r) => (f.op === "eq" ? r[f.column as "state"] === f.value : f.op === "ne" ? r[f.column as "state"] !== f.value : true));
        for (const s of [...(q.sorts ?? [])].reverse()) rows.sort((a, b) => (a[s.column as "no"] < b[s.column as "no"] ? -1 : a[s.column as "no"] > b[s.column as "no"] ? 1 : 0) * (s.asc ? 1 : -1));
        return send(200, { rows: rows.slice(q.offset, q.offset + q.limit), total: rows.length });
      }
      send(404, { code: "NOT_FOUND" });
    });
  });
  return new Promise((resolve) =>
    erp.listen(0, "127.0.0.1", () => {
      erpUrl = `http://127.0.0.1:${(erp.address() as { port: number }).port}`;
      resolve();
    }),
  );
}

test.beforeAll(async () => {
  if (process.env.ONEDESK_E2E_REQUIRE_DEVHOST === "1") expect(existsSync(DEVHOST), `onedesk-devhost not built at ${DEVHOST}`).toBe(true);
  else test.skip(!existsSync(DEVHOST), `onedesk-devhost not built (${DEVHOST})`);
  await startErp();
  base = realpathSync(mkdtempSync(path.join(tmpdir(), "od-s45-")));
  const plugins = path.join(base, "plugins");
  mkdirSync(plugins);
  linkAllPlugins(plugins);
  cpSync(path.join(ROOT, "e2e/fixtures/s45-plugins/org.test.fakesys"), path.join(plugins, "org.test.fakesys"), { recursive: true });
  host = await startHost(path.join(base, "data"), {}, plugins);
});
test.afterAll(async () => {
  if (host) await stopHost(host);
  erp?.close();
  if (base) rmSync(base, { recursive: true, force: true });
});

const tb = (page: Page, n: string) => page.getByRole("textbox", { name: n, exact: true });
const treeItem = (page: Page, name: string | RegExp) => page.getByRole("treeitem", { name });
const view = (page: Page, name: string) => page.getByRole("navigation", { name: "Views" }).getByRole("button", { name, exact: true });
const showView = async (page: Page, name: string) => {
  const b = view(page, name);
  if ((await b.getAttribute("aria-pressed")) !== "true") await b.click();
};
const grepData = (word: string): string => {
  try {
    return execFileSync("/usr/bin/grep", ["-rl", "--binary-files=text", word, path.join(base, "data")], { encoding: "utf8" });
  } catch {
    return "";
  }
};

test("from New connection: sign in, approve a to-do with a verification code, page through orders, the old admin page, sign out", async ({ page, context }) => {
  await openKernel(page, host);

  // New → API connection; the fake ERP's connector is one of the systems; the password is typed once, in a dialog.
  await page.getByRole("button", { name: "New", exact: true }).first().click();
  await page.getByRole("menuitem", { name: "API connection", exact: true }).click();
  await tb(page, "Address").fill(erpUrl);
  await page.getByRole("combobox", { name: "System" }).click();
  await page.getByRole("option", { name: "Fake ERP", exact: true }).click();
  await tb(page, "Name").fill("Fake ERP (staging)");
  await tb(page, "Name").press("Enter");
  await page.keyboard.press("Meta+s");
  await expect(page.getByText("Not signed in. Use “Sign in” above.")).toBeVisible();
  await expect(page.getByRole("combobox", { name: "Authentication" }), "the connector signs in: no authentication method of our own").toHaveCount(0);
  await page.getByRole("button", { name: "Sign in", exact: true }).click();
  const signIn = page.getByRole("dialog", { name: "Sign in to Fake ERP" });
  await expect(signIn).toBeVisible();
  await signIn.getByLabel("User name").fill("ann");
  await signIn.getByLabel("Password").fill(PASSWORD);
  await signIn.getByRole("button", { name: "Continue" }).click();
  await expect(page.getByText("Signed in. The sign-in is kept in memory only, until you sign out.")).toBeVisible({ timeout: 15_000 });
  const login = seen.find((s) => s.url === "/api/auth/login")!;
  expect(JSON.parse(login.body)).toEqual({ user: "ann", password: PASSWORD });
  await page.screenshot({ path: path.join(OUT, "s45-connection-signed-in.png") });

  // To do: the ERP's approval, opened where the ERP keeps it; the phone number is shown, not kept.
  await showView(page, "To do");
  await expect(treeItem(page, /^Fake ERP/)).toBeVisible();
  await treeItem(page, /^Fake ERP/).click();
  await page.keyboard.press("ArrowRight");
  const task = treeItem(page, /Approve order SO-007 · Fake ERP \(staging\)/);
  await expect(task).toBeVisible();
  await task.dblclick();
  await expect(page.getByText("3 items, 1,240.00")).toBeVisible();
  await expect(page.getByRole("textbox", { name: "Customer phone" })).toHaveValue(PHONE);
  await expect(page.getByText("Shown only now; not kept.")).toBeVisible();
  // Approving needs a verification code: asked, then the approval is sent again with the same idempotency key.
  await page.getByRole("button", { name: "Approve", exact: true }).click();
  const verify = page.getByRole("dialog", { name: "Fake ERP wants a verification code" });
  await expect(verify).toBeVisible({ timeout: 15_000 });
  await verify.getByLabel("Code from your authenticator").fill(CODE);
  await verify.getByRole("button", { name: "Continue" }).click();
  await expect(page.getByText("Approved 7 after the verification.").first()).toBeVisible({ timeout: 15_000 });
  const approvals = seen.filter((s) => s.url === "/api/tasks/7/approve");
  expect(approvals).toHaveLength(2);
  expect(approvals[0]!.headers["idempotency-key"]).toBeTruthy();
  expect(approvals[1]!.headers["idempotency-key"]).toBe(approvals[0]!.headers["idempotency-key"]);
  expect(approvals[1]!.headers.authorization).toBe(`Bearer ${STEPPED}`);
  await page.screenshot({ path: path.join(OUT, "s45-approved.png") });

  // The ERP's orders: the ERP pages, sorts and filters; the shell asks.
  await showView(page, "Fake ERP");
  await treeItem(page, "Fake ERP (staging)").click();
  await page.keyboard.press("ArrowRight");
  await treeItem(page, "Orders").dblclick();
  await expect(page.getByText("1–10 of 57")).toBeVisible();
  await page.getByRole("button", { name: "Next page" }).click();
  await expect(page.getByText("11–20 of 57")).toBeVisible();
  await expect(page.getByText("SO-011")).toBeVisible();
  await page.getByRole("button", { name: "Add filter" }).click();
  const filter = page.getByRole("dialog");
  await filter.getByRole("combobox", { name: "Value" }).click();
  await page.getByRole("option", { name: "Shipped" }).click();
  await filter.getByRole("button", { name: "Apply" }).click();
  await expect(page.getByText("State is Shipped")).toBeVisible();
  await expect(page.getByText("1–10 of 15")).toBeVisible();
  await page.getByRole("columnheader", { name: /Order/ }).click();
  await expect(page.getByRole("columnheader", { name: /Order/ })).toHaveAttribute("aria-sort", "ascending");
  await page.getByRole("columnheader", { name: /Order/ }).click();
  await expect(page.getByText("SO-057")).toBeVisible();
  const lastQuery = JSON.parse(seen.filter((s) => s.url === "/api/orders/query").at(-1)!.body);
  expect(lastQuery).toEqual({ offset: 0, limit: 10, sorts: [{ column: "no", asc: false }], filters: [{ column: "state", op: "eq", value: "shipped" }] });
  await page.screenshot({ path: path.join(OUT, "s45-orders.png") });

  // The old admin page opens in a new browser tab.
  await treeItem(page, "Reports (old admin page)").dblclick();
  const popup = context.waitForEvent("page");
  await page.getByRole("button", { name: "Open in a new tab" }).click();
  const tab = await popup;
  await tab.waitForLoadState();
  expect(tab.url()).toBe(`${erpUrl}/admin/reports`);
  await tab.close();

  // Signing out: the ERP is told; the to-do list now asks to sign in.
  await showView(page, "Resources");
  await treeItem(page, "Fake ERP (staging)").dblclick();
  await page.getByRole("button", { name: "Sign out", exact: true }).click();
  await expect(page.getByText("Not signed in. Use “Sign in” above.")).toBeVisible({ timeout: 15_000 });
  expect(seen.filter((s) => s.url === "/api/auth/logout").at(-1)!.headers.authorization).toBe(`Bearer ${STEPPED}`);

  // Nothing secret or personal was kept.
  const all = await rpc(page, host, "tree.children", { tree: "org.onedesk.tasks:tasks" });
  expect(JSON.stringify(all)).toContain("Fake ERP");
  for (const word of [PASSWORD, TOKEN, STEPPED, CODE, PHONE]) expect(grepData(word), `${word} is in the data folder`).toBe("");
});
