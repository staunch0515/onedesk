/**
 * Stage 5 §17 against the REAL kernel and the folder sync box plugin, from "new" (原-19): Settings → Workspace shows
 * the sync box section; "New sync box" makes the box's resource; with its folder given, "Start using this sync box"
 * puts the workspace into the folder (encrypted) and the section shows the last sync.
 * (Two computers through one box: crates/kernel/tests/sync_box.rs, the plugin's own included.)
 * Screenshots (not checked in): test-results/screenshots/sync-box-*.png.
 */
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync } from "node:fs";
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
  base = realpathSync(mkdtempSync(path.join(tmpdir(), "od-syncbox-")));
  h = await startHost(path.join(base, "data"));
});
test.afterAll(async () => {
  if (h) await stopHost(h);
  if (base) rmSync(base, { recursive: true, force: true });
});

const P = "org.onedesk.box.folder";
const shot = (page: Page, name: string) => page.screenshot({ path: path.join(OUT, `sync-box-${name}.png`) });

test("Settings → Workspace: make a folder sync box and start using it", async ({ page }) => {
  await openKernel(page, h);
  await rpc(page, h, "app.identityCreate", { name: "Me" });
  const folder = path.join(base, "iCloud Drive", "OneDesk box");
  mkdirSync(folder, { recursive: true });

  await page.getByRole("button", { name: "Settings" }).first().click();
  await page.getByRole("menuitem", { name: "Workspace", exact: true }).click();
  await expect(page.getByText("Sync box", { exact: true })).toBeVisible();
  await shot(page, "none");
  await page.getByRole("button", { name: "New sync box: Sync box (folder)" }).click();
  // The box's page: its folder is one given to the plugin on this computer.
  await expect(page.getByRole("button", { name: "Choose a folder…" })).toBeVisible();
  await rpc(page, h, "plugin.grantFolder", { plugin: P, path: folder });
  await page.getByLabel("Look for news every (seconds)").fill("60");
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.getByText("Not saved yet")).toHaveCount(0);
  await shot(page, "box-page");
  expect((await rpc<{ boxes: unknown[] }>(page, h, "sync.status", {})).boxes.length).toBe(1);

  await page.getByRole("button", { name: "Settings" }).first().click();
  await page.getByRole("menuitem", { name: "Workspace", exact: true }).click();
  await page.getByRole("button", { name: "Start using this sync box" }).click();
  await expect(page.getByText(/The workspace is in the sync box/).first()).toBeVisible();
  await expect(page.getByText(/Last synced/)).toBeVisible();
  await expect(page.getByRole("button", { name: "Sync now" })).toBeVisible();
  await shot(page, "in-use");
  // The folder holds the box: in the clear only which workspace it is.
  expect(existsSync(path.join(folder, "box.json"))).toBe(true);
  expect(readdirSync(path.join(folder, "tips")).length).toBe(1);
  const info = JSON.parse(readFileSync(path.join(folder, "box.json"), "utf8"));
  expect(Object.keys(info).sort()).toEqual(["box", "created", "format", "workspace"]);
});
