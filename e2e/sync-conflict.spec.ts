/**
 * Stage 4 §12.3 (同-38) against the REAL kernel: what a change from another device that met one made here looks like
 * under “Proposals to review”. This stage has no second device yet (that is stage 5), so the other device's version
 * of the text is planted where the kernel keeps it — as a second head of the field, older than the one shown, with
 * sqlite3 — and the next save here makes the kernel derive the proposal exactly as it does after taking in another
 * device's changes. The user compares the two versions and takes the other device's.
 * Screenshots (not checked in): test-results/screenshots/sync-conflict-*.png.
 */
import { execFileSync } from "node:child_process";
import { existsSync, mkdtempSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { DEVHOST, OUT, openKernel, rpc, startHost, stopHost, ui, type Host } from "./kernel-host";

test.use({ viewport: { width: 1440, height: 900 }, locale: "en-US" });
test.setTimeout(120_000);

let h: Host;
let base: string;

test.beforeAll(async () => {
  test.skip(!existsSync(DEVHOST), `onedesk-devhost not built at ${DEVHOST}`);
  base = realpathSync(mkdtempSync(path.join(tmpdir(), "od-conflict-")));
  h = await startHost(path.join(base, "data"));
});
test.afterAll(async () => {
  if (h) await stopHost(h);
  if (base) rmSync(base, { recursive: true, force: true });
});

const B = "org.onedesk.book";
const shot = (page: Page, name: string) => page.screenshot({ path: path.join(OUT, `sync-conflict-${name}.png`) });
const sql = (q: string) => execFileSync("/usr/bin/sqlite3", ["-cmd", ".timeout 5000", path.join(base, "data/workspaces/default/workspace.db"), q], { encoding: "utf8" }).trim();
const make = async (page: Page, kind: string, parent: string | null, changes: Record<string, unknown>) =>
  (await rpc<{ page: { resourceId: string } }>(page, h, "page.save", { target: parent ? `new:${kind}?parent=${parent}` : `new:${kind}`, changes })).page.resourceId;

test("a change from another device that met one made here is a proposal to compare and take", async ({ page }) => {
  await openKernel(page, h);
  const book = await make(page, `${B}:book`, null, { name: "Team handbook" });
  const id = await make(page, `${B}:page`, book, { name: "Meeting rules", "body.text": "Meetings start at nine." });
  // The other device (a laptop) changed the same text without having seen this device's version.
  const shown = sql(`SELECT max(ts) FROM journal WHERE rid = '${id}'`);
  expect(shown).toMatch(/^[0-9a-f]{16}-/);
  sql(
    `INSERT INTO field_heads (resource_id, field, ts, value) VALUES ('${id}', 'body.text', '${shown}', NULL), ` +
      `('${id}', 'body.text', '0000000000010000-1a2b3c4d5e6f7a8b', '"Meetings start at ten, and end by eleven."')`,
  );
  // This device saves its own change: the laptop's version stays a head, so the kernel makes the proposal.
  await rpc(page, h, "page.save", { target: `resource:${id}`, changes: { "body.text": "Meetings start at nine sharp." } });
  const count = await rpc<{ pending: number }>(page, h, "proposal.count", {});
  expect(count.pending).toBe(1);

  await page.getByRole("navigation", { name: "Views" }).getByRole("button", { name: /^Proposals to review/ }).click();
  await ui.node(page, "Meeting rules").click();
  await expect(page.getByRole("heading", { name: /Meeting rules/ }).first()).toBeVisible({ timeout: 15_000 });
  await expect(page.getByText("A change made on another device").first()).toBeVisible();
  const item = page.locator("section", { has: page.getByRole("heading", { name: /1\. Change · Meeting rules/ }) }).last();
  await expect(item.locator(".od-diff__mark--added").first()).toBeVisible();
  await shot(page, "review");

  // Taking the other device's version: written as a change here (and later passed to the other devices).
  await item.getByRole("button", { name: "Accept", exact: true }).click();
  await expect.poll(async () => (await rpc<{ body: { text: string } }>(page, h, "resource.get", { id })).body.text).toBe("Meetings start at ten, and end by eleven.");
  await expect.poll(async () => (await rpc<{ pending: number }>(page, h, "proposal.count", {})).pending).toBe(0);
  await shot(page, "accepted");
});
