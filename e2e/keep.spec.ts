/**
 * Stage 6 §7 (D573) against the REAL kernel and the real ledger, letters and folder-mailbox plugins, two workspaces (two
 * devhosts) sharing a mailbox: the shop issues goods on an issue note, posts it and "sends it to the other party"; the
 * customer's register files it into a book by a rule and says it arrived by itself; the shop sees it arrived. The
 * shop reverses the issue and sends the red note; the customer's register marks the first one reversed. With the
 * ledger plugin turned off on the customer's side, the slip still reads (its facts and text) and the shop's stamp
 * still checks.
 * Screenshots (not checked in): test-results/screenshots/keep-*.png.
 */
import { existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { DEVHOST, OUT, openKernel, rpc, startHost, stopHost, type Host } from "./kernel-host";

test.use({ viewport: { width: 1440, height: 900 }, locale: "en-US" });
test.describe.configure({ mode: "serial" });
test.setTimeout(240_000);
test.use({ actionTimeout: 20_000 });

let a: Host;
let b: Host;
let base: string;
let shared: string;

test.beforeAll(async () => {
  test.skip(!existsSync(DEVHOST), `onedesk-devhost not built at ${DEVHOST}`);
  base = realpathSync(mkdtempSync(path.join(tmpdir(), "od-keep-")));
  a = await startHost(path.join(base, "a"));
  b = await startHost(path.join(base, "b"));
  shared = path.join(base, "shared");
  mkdirSync(shared, { recursive: true });
});
test.afterAll(async () => {
  if (a) await stopHost(a);
  if (b) await stopHost(b);
  if (base) rmSync(base, { recursive: true, force: true });
});

const F = "org.onedesk.box.folder";
const I = "org.onedesk.inbox";
const L = "org.onedesk.ledger";
type Node = { key: string; label: string };
const shot = (page: Page, name: string) => page.screenshot({ path: path.join(OUT, `keep-${name}.png`) });
/** The stage 6 report's pictures, in the order of the design's §1 (not checked in). */
const s6 = (page: Page, name: string) => page.screenshot({ path: path.join(OUT, `s6-${name}.png`) });
const action = (page: Page, name: string) => page.locator(".od-titlebar__actions").getByRole("button", { name, exact: true });
async function make(page: Page, h: Host, kind: string, parent: string | null, changes: Record<string, unknown>): Promise<string> {
  const target = parent ? `new:${kind}?parent=${parent}` : `new:${kind}`;
  return (await rpc<{ page: { resourceId: string } }>(page, h, "page.save", { target, changes })).page.resourceId;
}
async function open(page: Page, name: string) {
  await page.getByRole("button", { name: "Expand all" }).first().click();
  await page.getByRole("treeitem", { name, exact: true }).first().click();
  await expect(page.getByRole("heading", { level: 1, name })).toBeVisible({ timeout: 15_000 });
}
const kids = async (page: Page, h: Host, parent: string) => (await rpc<{ nodes: Node[] }>(page, h, "tree.children", { tree: "resources", parent })).nodes;
const mailbox = async (page: Page, h: Host) => (await rpc<{ mailboxes: { id: string }[] }>(page, h, "post.status", {})).mailboxes[0]!.id;
const look = async (page: Page, h: Host) => rpc(page, h, "post.now", { id: await mailbox(page, h) });

let shopContact = "";
let customer = "";
let issue = "";
let paperId = "";
let vouchersId = "";

test("set up: identities, one mailbox, each other's cards, the shop's ledger, the customer's register and its rule", async ({ page }) => {
  for (const [h, name] of [[a, "Corner Shop"], [b, "Li Ming"]] as const) {
    await openKernel(page, h);
    await rpc(page, h, "app.identityCreate", { name });
    await rpc(page, h, "plugin.grantFolder", { plugin: F, path: shared });
    const mb = await make(page, h, `${F}:mailbox`, null, { name: "Shop and Li", "body.folder": shared });
    await rpc(page, h, "post.setup", { id: mb });
  }
  for (const [h] of [[a], [b]] as const) {
    await openKernel(page, h);
    const id = await mailbox(page, h);
    for (const c of await rpc<{ fingerprint: string }[]>(page, h, "post.cards", { id })) {
      const r = await rpc<{ id: string }>(page, h, "post.addCard", { id, fingerprint: c.fingerprint, checked: true });
      if (h === a) customer = r.id;
      else shopContact = r.id;
    }
  }
  expect(customer && shopContact).toBeTruthy();

  // The customer: a register of letters received that files the shop's slips into “Receipts”, saying they arrived.
  await openKernel(page, b);
  const receipts = await make(page, b, "org.onedesk.book:book", null, { name: "Receipts" });
  await make(page, b, `${I}:inbox`, null, { name: "Letters received", "body.rules": [{ from: shopContact, issuer: "", subject: "", to: receipts }] });

  // The shop: a stock ledger with an item and a register of vouchers; an issue to the customer, audited and posted.
  await openKernel(page, a);
  const env = (await rpc<{ nodes: Node[] }>(page, a, "tree.children", { tree: "env" })).nodes.find((n) => n.label === "core:env.default")!.key;
  await rpc(page, a, "params.set", { node: env, name: "Signer", value: "Wang" });
  const book = await make(page, a, "org.onedesk.book:book", null, { name: "Stock ledger" });
  await make(page, a, `${L}:setup`, book, { name: "Setup", "body.method": "moving", "body.started": "2026-11-01", "body.unitName": "Corner Shop" });
  const paper = await make(page, a, `${L}:item`, book, { name: "Paper A4", "body.code": "P-A4", "body.unit": "box", "body.openQty": 100, "body.openPrice": 32 });
  const reg = await make(page, a, `${L}:vouchers`, book, { name: "Vouchers" });
  paperId = paper;
  vouchersId = reg;
  issue = await make(page, a, `${L}:issue`, reg, { name: "Issue to Li", "body.date": "2026-12-03", "body.lines": [{ item: paper, qty: 2 }], "body.partner": customer });
  await make(page, a, `${I}:outbox`, null, { name: "Letters sent" });
});

test("the shop sends the posted issue note to keep; the customer's side files it and says it arrived", async ({ page }) => {
  await openKernel(page, a);
  await open(page, "Issue to Li");
  await action(page, "Audit").click();
  await expect(page.getByText("Audited by Wang").first()).toBeVisible({ timeout: 15_000 });
  await action(page, "Post").click();
  await expect.poll(async () => (await rpc<{ stamps: { label: string }[] }>(page, a, "resource.get", { id: issue })).stamps.length, { timeout: 30_000 }).toBeGreaterThan(1);
  await page.reload();
  await open(page, "Issue to Li");
  await expect(action(page, "Send to the other party")).toBeVisible({ timeout: 15_000 });
  await s6(page, "3-send");
  await action(page, "Send to the other party").click();
  await expect(page.getByRole("combobox", { name: "Send through" })).toBeVisible({ timeout: 15_000 });
  await expect(page.getByRole("switch", { name: "Ask to be told it arrived" }).or(page.getByRole("checkbox", { name: "Ask to be told it arrived" }))).toBeChecked();
  await shot(page, "compose");
  await action(page, "Send…").click();
  await expect(page.getByText(/Answers: 0 of 1/).first()).toBeVisible({ timeout: 15_000 });

  // The customer looks at the mailbox: the slip is taken, filed into “Receipts” by the rule, and a receipt goes back.
  await openKernel(page, b);
  await expect.poll(async () => {
    await look(page, b);
    const books = (await rpc<{ nodes: Node[] }>(page, b, "tree.children", { tree: "resources" })).nodes;
    const receipts = books.find((n) => n.label === "Receipts")!.key;
    return (await kids(page, b, receipts)).map((n) => n.label);
  }, { timeout: 20_000 }).toContain("Issue to Li");
  await page.reload();
  await open(page, "Letters received");
  await expect(page.getByRole("row", { name: /Corner Shop .*Kept/ })).toBeVisible({ timeout: 15_000 });
  await shot(page, "register");
  await s6(page, "4-register");
  // The letter (the slip itself sits in “Receipts” now).
  await page.getByRole("treeitem", { name: "Issue to Li", exact: true }).last().click();
  await expect(page.getByText(/Issuer's stamp \(.*\): valid/).first()).toBeVisible({ timeout: 15_000 });
  await expect(page.getByText(/Filed into “Receipts” by a rule/)).toBeVisible();
  await expect(page.getByText(/You said it arrived/)).toBeVisible();
  await shot(page, "letter");
  await s6(page, "5-filed");

  // The shop sees it arrived.
  await openKernel(page, a);
  await expect.poll(async () => {
    await look(page, a);
    const info = await rpc<{ nodes: Node[] }>(page, a, "tree.children", { tree: "resources" });
    return info.nodes.length > 0;
  }, { timeout: 30_000 }).toBe(true);
  await page.reload();
  await open(page, "Issue to Li");
  await expect.poll(async () => {
    await look(page, a);
    await page.reload();
    await page.getByRole("button", { name: "Expand all" }).first().click();
    await page.getByRole("treeitem", { name: "Issue to Li", exact: true }).last().click();
    return page.getByText(/Arrived 20/).count();
  }, { timeout: 60_000 }).toBeGreaterThan(0);
  await shot(page, "arrived");
  await s6(page, "6-arrived");
});

test("a reversal sent too: the first slip is marked reversed; without the ledger plugin the slip still reads", async ({ page }) => {
  await openKernel(page, a);
  await open(page, "Issue to Li");
  await action(page, "Reverse").click();
  await expect(page.getByRole("heading", { level: 1, name: "Reversal of Issue to Li" })).toBeVisible({ timeout: 15_000 });
  await action(page, "Audit").click();
  await expect(page.getByText("Audited by Wang").first()).toBeVisible({ timeout: 15_000 });
  await action(page, "Post").click();
  await expect(page.getByText(/Posted/).first()).toBeVisible({ timeout: 30_000 });
  await action(page, "Send to the other party").click();
  await expect(page.getByRole("combobox", { name: "Send through" })).toBeVisible({ timeout: 15_000 });
  await action(page, "Send…").click();
  await expect(page.getByText(/Answers: 0 of 1/).first()).toBeVisible({ timeout: 15_000 });

  await openKernel(page, b);
  await expect.poll(async () => {
    await look(page, b);
    return (await rpc<{ nodes: Node[] }>(page, b, "tree.children", { tree: "resources" })).nodes.length;
  }, { timeout: 30_000 }).toBeGreaterThan(0);
  await expect.poll(async () => {
    await look(page, b);
    await page.reload();
    await open(page, "Letters received");
    return page.getByRole("row", { name: /Reversed by/ }).count();
  }, { timeout: 60_000 }).toBe(1);
  await expect(page.getByRole("row", { name: /Reverses/ })).toHaveCount(1);
  await shot(page, "reversed");

  // §1: then a correct new note, sent too: the customer's “Receipts” holds all three, the first marked reversed.
  await openKernel(page, a);
  await make(page, a, `${L}:issue`, vouchersId, { name: "Issue to Li (corrected)", "body.date": "2026-12-03", "body.lines": [{ item: paperId, qty: 1 }], "body.partner": customer });
  await page.reload();
  await open(page, "Issue to Li (corrected)");
  await action(page, "Audit").click();
  await expect(page.getByText("Audited by Wang").first()).toBeVisible({ timeout: 15_000 });
  await action(page, "Post").click();
  await expect(page.getByText(/Posted/).first()).toBeVisible({ timeout: 30_000 });
  await action(page, "Send to the other party").click();
  await expect(page.getByRole("combobox", { name: "Send through" })).toBeVisible({ timeout: 15_000 });
  await action(page, "Send…").click();
  await expect(page.getByText(/Answers: 0 of 1/).first()).toBeVisible({ timeout: 15_000 });
  await openKernel(page, b);
  const receipts = (await rpc<{ nodes: Node[] }>(page, b, "tree.children", { tree: "resources" })).nodes.find((n) => n.label === "Receipts")!.key;
  await expect.poll(async () => {
    await look(page, b);
    return (await kids(page, b, receipts)).filter((n) => /^(Reversal of )?Issue to Li/.test(n.label)).length;
  }, { timeout: 60_000 }).toBe(3);
  await page.reload();
  await open(page, "Letters received");
  await expect(page.getByRole("row", { name: /Reversed by/ })).toHaveCount(1);
  // Wide enough for every column of the register.
  await page.setViewportSize({ width: 2000, height: 900 });
  await page.getByRole("button", { name: "Hide info panel" }).first().click();
  await expect(page.getByRole("cell", { name: /Reversed by/ })).toBeInViewport();
  await s6(page, "7-reversed");
  await page.getByRole("button", { name: "Show info panel" }).first().click();
  await page.setViewportSize({ width: 1440, height: 900 });

  // The ledger plugin turned off here: the slip still says what it is, and the shop's stamp still checks.
  await rpc(page, b, "plugin.setEnabled", { plugin: L, enabled: false });
  await page.reload();
  await open(page, "Letters received");
  await page.getByRole("treeitem", { name: "Issue to Li", exact: true }).last().click();
  await expect(page.getByText(/Issuer's stamp \(.*\): valid/).first()).toBeVisible({ timeout: 15_000 });
  await expect(page.getByText(/Paper A4/).first()).toBeVisible();
  await shot(page, "without-ledger");
});
