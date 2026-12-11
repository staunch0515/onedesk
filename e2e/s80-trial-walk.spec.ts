/**
 * Stage 8-0 §16 (“用过”) walked through against the REAL kernel and book plugin, with the trial's own files: books
 * published by 丙 (an updated Mac and an old laptop) and 丁 (only an old computer), made by
 * `cargo test -p onedesk-kernel --test trial_s80 -- --ignored` (in-memory keychains). A reader proposes a change to
 * 丙's book and sends it as a file: the old laptop's copy went in the old lock, said so; with the old lock stopped
 * early the laptop is left out, said so; 丁 cannot be sent to at all.
 * Skipped unless ONEDESK_S80_TRIAL_FILES names the folder with bing.odpack and ding.odpack.
 * Screenshots (not checked in): test-results/screenshots/s80-trial-*.png.
 */
import { existsSync, mkdirSync, mkdtempSync, readdirSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { DEVHOST, OUT, openKernel, rpc, startHost, stopHost, type Host } from "./kernel-host";

test.use({ viewport: { width: 1440, height: 900 }, locale: "en-US" });
test.describe.configure({ mode: "serial" });
test.setTimeout(180_000);
test.use({ actionTimeout: 20_000 });

const FILES = process.env.ONEDESK_S80_TRIAL_FILES ?? "";
let h: Host;
let base: string;
let out: string;

test.beforeAll(async () => {
  test.skip(!existsSync(DEVHOST) || !existsSync(path.join(FILES, "bing.odpack")), "devhost or the trial's files missing");
  base = realpathSync(mkdtempSync(path.join(tmpdir(), "od-s80t-")));
  out = path.join(base, "out");
  mkdirSync(out, { recursive: true });
  h = await startHost(path.join(base, "a"));
});
test.afterAll(async () => {
  if (h) await stopHost(h);
  if (base) rmSync(base, { recursive: true, force: true });
});

const shot = (page: Page, name: string) => page.screenshot({ path: path.join(OUT, `s80-trial-${name}.png`) });
const bar = (page: Page) => page.locator(".od-titlebar__actions");
async function open(page: Page, name: string) {
  await page.getByRole("button", { name: "Expand all" }).first().click();
  await page.getByRole("treeitem", { name, exact: true }).first().click();
  await expect(page.getByRole("heading", { level: 1, name })).toBeVisible({ timeout: 15_000 });
}
async function press(page: Page, name: string) {
  const direct = bar(page).getByRole("button", { name, exact: true });
  if (await direct.waitFor({ state: "visible", timeout: 5_000 }).then(() => true, () => false)) return direct.click();
  await bar(page).getByRole("button", { name: "More" }).click();
  await page.getByRole("menuitem", { name, exact: true }).click();
}
/** Proposes one change to the first lesson of `book`'s copy and sends it as a file; the dialog's outcome. */
async function proposeAndSend(page: Page, book: string, words: string, file: string) {
  await page.reload();
  await page.getByRole("button", { name: "Expand all" }).first().click();
  await page.getByRole("treeitem", { name: new RegExp(book) }).first().click();
  await open(page, `${book}的第一课`);
  await press(page, "Propose changes");
  await expect(page.getByText(/Proposing changes to/)).toBeVisible({ timeout: 15_000 });
  await page.getByRole("textbox").filter({ hasText: "大多数鸟会飞。" }).first().fill(`鸟有羽毛。\n\n${words}`);
  await page.keyboard.press("ControlOrMeta+s");
  await expect(page.getByText(/Changed so far: 1/)).toBeVisible({ timeout: 15_000 });
  await page.getByRole("button", { name: "Send to the author…" }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("combobox", { name: "How it goes" }).click();
  await page.getByRole("option", { name: "Save as a file (to hand over yourself)" }).click();
  await dialog.getByRole("textbox").last().fill(path.join(out, file));
  await dialog.getByRole("button", { name: "Send", exact: true }).click();
}

test("丙's laptop is not updated: its copy goes in the old lock, and the reader is told", async ({ page }) => {
  await openKernel(page, h);
  await rpc(page, h, "app.identityCreate", { name: "甲" });
  await rpc(page, h, "package.import", { path: path.join(FILES, "bing.odpack") });
  await proposeAndSend(page, "丙", "大多数鸟会飞，企鹅不会。", "one.odproposal");
  await expect(page.getByText(/Not updated yet, so their copy used the old encryption method: “旧笔记本” of 丙\./).first()).toBeVisible({ timeout: 15_000 });
  await shot(page, "1-weak");
  expect(readdirSync(out).some((f) => f.startsWith("one"))).toBe(true);
});

test("the old lock stopped early: the laptop is left out, and the reader is told", async ({ page }) => {
  await openKernel(page, h);
  await page.getByRole("button", { name: "Settings" }).first().click();
  await page.getByRole("menuitem", { name: "Signature and encryption methods", exact: true }).click();
  await page.getByRole("switch", { name: "Stop using it now" }).nth(1).click();
  await page.getByRole("button", { name: /Stop using it/ }).last().click().catch(() => {});
  await expect.poll(async () => (await rpc<{ items: { name: string; status: string }[] }>(page, h, "app.algorithms", {})).items.find((i) => i.name.startsWith("x25519"))!.status, { timeout: 15_000 }).toBe("verifyOnly");
  await shot(page, "2-stopped");
  await proposeAndSend(page, "丙", "大多数鸟会飞，鸵鸟不会。", "two.odproposal");
  await expect(page.getByText(/Must update OneDesk to receive this: “旧笔记本” of 丙\./).first()).toBeVisible({ timeout: 15_000 });
  await shot(page, "3-skipped");
});

test("丁 has only an old computer: nothing is sent, and the reader is told whose", async ({ page }) => {
  await openKernel(page, h);
  await rpc(page, h, "package.import", { path: path.join(FILES, "ding.odpack") });
  await proposeAndSend(page, "丁", "大多数鸟会飞，鸡飞不远。", "three.odproposal");
  await expect(page.getByText(/None of 丁's computers has updated OneDesk yet/).first()).toBeVisible({ timeout: 15_000 });
  await shot(page, "4-no-modern-device");
  expect(readdirSync(out).some((f) => f.startsWith("three"))).toBe(false);
});
