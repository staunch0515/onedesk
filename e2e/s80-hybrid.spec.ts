/**
 * Stage 8-0 (docs/blueprint/stages/8-0-hybrid-encryption.md §8.4) against the REAL kernel and the folder sync box
 * plugin: the "Signature and encryption methods" page lists the new lock (xwing-…) next to the first generation and
 * says every computer of yours has it; the sync box's status says everything in the box uses the new method.
 * (Mixed computers, the old lock stopped early, the key change and the harvest drill: crates/kernel/tests/sync_box.rs,
 * letters.rs, sync_people.rs.)
 * Screenshots (not checked in): test-results/screenshots/s80-*.png.
 */
import { existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { DEVHOST, OUT, openKernel, rpc, startHost, stopHost, type Host } from "./kernel-host";

test.use({ viewport: { width: 1440, height: 900 }, locale: "en-US" });
test.setTimeout(120_000);

let h: Host;
let base: string;

test.beforeAll(async () => {
  test.skip(!existsSync(DEVHOST), `onedesk-devhost not built at ${DEVHOST}`);
  base = realpathSync(mkdtempSync(path.join(tmpdir(), "od-s80-")));
  h = await startHost(path.join(base, "data"));
});
test.afterAll(async () => {
  if (h) await stopHost(h);
  if (base) rmSync(base, { recursive: true, force: true });
});

const P = "org.onedesk.box.folder";
const XWING = "xwing-hkdf-sha256-chacha20poly1305";
const shot = (page: Page, name: string) => page.screenshot({ path: path.join(OUT, `s80-${name}.png`) });

test("the methods page lists the new lock and says every computer has it", async ({ page }) => {
  await openKernel(page, h);
  await rpc(page, h, "app.identityCreate", { name: "Me" });
  await page.reload();
  await page.getByRole("button", { name: "Settings" }).first().click();
  await page.getByRole("menuitem", { name: "Signature and encryption methods", exact: true }).click();
  await expect(page.getByText(XWING, { exact: true }).first()).toBeVisible({ timeout: 15_000 });
  await expect(page.getByText("x25519-hkdf-sha256-chacha20poly1305", { exact: true }).first()).toBeVisible();
  await expect(page.getByText("All your computers (1) have the new encryption method.")).toBeVisible();
  await shot(page, "1-methods");
});

test("the sync box says everything in it uses the new method", async ({ page }) => {
  await openKernel(page, h);
  const folder = path.join(base, "iCloud Drive", "OneDesk box");
  mkdirSync(folder, { recursive: true });
  await page.getByRole("button", { name: "Settings" }).first().click();
  await page.getByRole("menuitem", { name: "Workspace", exact: true }).click();
  await page.getByRole("button", { name: "New sync box: Sync box (folder)" }).click();
  await expect(page.getByRole("button", { name: "Choose a folder…" })).toBeVisible();
  await rpc(page, h, "plugin.grantFolder", { plugin: P, path: folder });
  await page.getByLabel("Look for news every (seconds)").fill("60");
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.getByText("Not saved yet")).toHaveCount(0);
  await page.getByRole("button", { name: "Settings" }).first().click();
  await page.getByRole("menuitem", { name: "Workspace", exact: true }).click();
  await page.getByRole("button", { name: "Start using this sync box" }).click();
  await expect(page.getByText(/Last synced/)).toBeVisible({ timeout: 15_000 });
  await page.getByRole("button", { name: "Sync now" }).click();
  await expect(page.getByText("Encryption: everything in the box uses the new method.")).toBeVisible({ timeout: 15_000 });
  await expect(page.getByRole("switch", { name: "Encrypt old files again when idle" })).toBeChecked();
  const status = await rpc<{ encryption?: { newest?: string; waiting: string[] } }>(page, h, "sync.status", {});
  expect(status.encryption?.newest).toBe(XWING);
  expect(status.encryption?.waiting).toEqual([]);
  await shot(page, "2-sync-box");
});
