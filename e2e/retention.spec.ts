/**
 * Stage 4 §18 against the REAL kernel: Settings → Workspace shows how big the workspace is; “Tidy history…” first
 * says how many older changes would go, and only removes them after the user agrees. A document with changes from
 * 200 days ago (made old with sqlite3, as if made then) keeps the last change of that day; the others go.
 * Screenshots (not checked in): test-results/screenshots/retention-*.png.
 */
import { execFileSync } from "node:child_process";
import { existsSync, mkdtempSync, realpathSync, rmSync } from "node:fs";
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
  base = realpathSync(mkdtempSync(path.join(tmpdir(), "od-retention-")));
  h = await startHost(path.join(base, "data"));
});
test.afterAll(async () => {
  if (h) await stopHost(h);
  if (base) rmSync(base, { recursive: true, force: true });
});

const DAY = 86_400_000;
const D = "org.onedesk.document";
const shot = (page: Page, name: string) => page.screenshot({ path: path.join(OUT, `retention-${name}.png`) });
const sql = (q: string) => execFileSync("/usr/bin/sqlite3", ["-cmd", ".timeout 5000", path.join(base, "data/workspaces/default/workspace.db"), q], { encoding: "utf8" }).trim();

test("Settings → Workspace: tidy the history after seeing what would go", async ({ page }) => {
  await openKernel(page, h);
  const id = (await rpc<{ page: { resourceId: string } }>(page, h, "page.save", { target: `new:${D}:document`, changes: { name: "Meeting notes" } })).page.resourceId;
  for (let i = 1; i <= 5; i++) await rpc(page, h, "page.save", { target: `resource:${id}`, changes: { "body.v.Note": `draft ${i}` } });
  // Revisions 1–5 were made 200 days ago, on one day; 6 is today's.
  const day = Math.floor((Date.now() - 200 * DAY) / DAY) * DAY + 12 * 3_600_000;
  sql(`UPDATE revisions SET at = ${day} + rev * 1000 WHERE resource_id = '${id}' AND rev <= 5`);
  expect(sql(`SELECT count(*) FROM revisions WHERE resource_id = '${id}'`)).toBe("6");

  await page.getByRole("button", { name: "Settings" }).first().click();
  await page.getByRole("menuitem", { name: "Workspace", exact: true }).click();
  await expect(page.getByText("Whole database")).toBeVisible();
  await expect(page.getByText("Activity records", { exact: true })).toBeVisible();
  await shot(page, "page");

  await page.getByRole("button", { name: "Tidy history…" }).click();
  const dialog = page.getByRole("dialog", { name: "Tidy history" });
  // 1–4 go; 5 is the last of that day, 6 the newest.
  await expect(dialog).toContainText("This removes 4 older changes");
  await shot(page, "confirm");
  // Nothing happened yet.
  expect(sql(`SELECT count(*) FROM revisions WHERE resource_id = '${id}'`)).toBe("6");
  await dialog.getByRole("button", { name: "Tidy", exact: true }).click();
  await expect(page.getByText("Removed 4 older changes").first()).toBeVisible();
  expect(sql(`SELECT group_concat(rev) FROM (SELECT rev FROM revisions WHERE resource_id = '${id}' ORDER BY rev)`)).toBe("5,6");
  expect(sql("SELECT count(*) FROM audit WHERE op = 'history.tidy'")).toBe("1");

  // A second time there is nothing left to thin out.
  await page.getByRole("button", { name: "Tidy history…" }).click();
  await expect(page.getByRole("dialog", { name: "Tidy history" })).toContainText("There is nothing to tidy");
  await page.getByRole("dialog", { name: "Tidy history" }).getByRole("button", { name: "Close" }).first().click();
  await shot(page, "done");
});
