/**
 * Stage 0 walk-through (docs/blueprint/stages/0-check-and-tidy.md, 插-25): every kind the "New" menu offers, on the
 * REAL kernel with every official plugin, from "New" to the first save, in Chinese. It records what a person would
 * check by hand and never judges by itself — the report is read afterwards:
 *   - before the first save: is there an info panel (name, description, tags)? an environment selector?
 *   - does the page render (no error state, no text that looks like an untranslated key)?
 *   - does the first save work, and does the saved page open again?
 * Report: test-results/screenshots/walkthrough/results.json and one picture per kind before and after the save.
 * It takes about five minutes and only writes a report, so it is not part of `pnpm check`:
 *   ONEDESK_WALKTHROUGH=1 pnpm exec playwright test e2e/walkthrough.spec.ts
 */
import { existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { DEVHOST, OUT, openKernel, startHost, stopHost, type Host } from "./kernel-host";

test.use({ viewport: { width: 1440, height: 900 }, locale: "zh-CN" });
test.setTimeout(900_000);

const DIR = path.join(OUT, "walkthrough");
let host: Host;
let base: string;

test.beforeAll(async () => {
  test.skip(process.env.ONEDESK_WALKTHROUGH !== "1", "report only; set ONEDESK_WALKTHROUGH=1 to run it");
  test.skip(!existsSync(DEVHOST), `onedesk-devhost not built at ${DEVHOST}`);
  base = realpathSync(mkdtempSync(path.join(tmpdir(), "od-walk-")));
  host = await startHost(path.join(base, "data"));
  mkdirSync(DIR, { recursive: true });
});

test.afterAll(async () => {
  if (host) await stopHost(host);
  if (base) rmSync(base, { recursive: true, force: true });
});

type Row = {
  index: number;
  label: string;
  opened: boolean;
  title: string;
  infoName: boolean;
  infoDescription: boolean;
  infoTags: boolean;
  envSelector: boolean;
  unsavedMark: boolean;
  suspectKeys: string[];
  alerts: string[];
  saved: boolean;
  saveMessage: string;
  reopened: boolean;
  alertsAfter: string[];
};

const open = async (page: Page) => {
  await openKernel(page, host);
  await page.goto(page.url() + "&lang=zh-CN");
  await expect(page.locator("html")).toHaveAttribute("lang", "zh-CN");
};
const newButton = (page: Page) => page.getByRole("button", { name: "新建", exact: true }).first();
const main = (page: Page) => page.locator("main").first();

/** Lines that look like a language key shown as text (`field.text`, `action.run.label`), not ids or file names. */
async function suspectKeys(page: Page): Promise<string[]> {
  const text = await page.locator("body").innerText();
  const out = new Set<string>();
  for (const line of text.split("\n")) {
    const s = line.trim();
    if (/^[a-z][A-Za-z0-9]*(\.[A-Za-z][A-Za-z0-9_-]*)+$/.test(s) && !/^(org|com)\./.test(s) && !/\.(js|json|md|sql|csv|txt|png)$/.test(s)) out.add(s);
  }
  return [...out];
}

async function alerts(page: Page): Promise<string[]> {
  const found: string[] = [];
  for (const sel of ['[role="alert"]', ".od-banner", ".od-empty-state", ".od-toast"]) {
    for (const el of await page.locator(sel).all()) {
      if (await el.isVisible().catch(() => false)) found.push(`${sel}: ${(await el.innerText()).replace(/\s+/g, " ").slice(0, 200)}`);
    }
  }
  return found;
}

test("every kind in the New menu: info panel and environment before the first save, then save and reopen", async ({ page }) => {
  await open(page);
  await newButton(page).click();
  const menu = page.getByRole("menu");
  await expect(menu).toBeVisible();
  const labels = (await menu.getByRole("menuitem").allInnerTexts()).map((s) => s.trim());
  await page.keyboard.press("Escape");

  const rows: Row[] = [];
  for (let i = 0; i < labels.length; i++) {
    const row: Row = { index: i, label: labels[i] ?? "", opened: false, title: "", infoName: false, infoDescription: false, infoTags: false, envSelector: false, unsavedMark: false, suspectKeys: [], alerts: [], saved: false, saveMessage: "", reopened: false, alertsAfter: [] };
    rows.push(row);
    try {
      await open(page);
      const before = await page.locator("[data-tab-id]").count();
      await newButton(page).click();
      const item = page.getByRole("menu").getByRole("menuitem").nth(i);
      if ((await item.getAttribute("aria-disabled")) === "true" || (await item.isDisabled().catch(() => false))) {
        row.saveMessage = "菜单项不可用";
        await page.keyboard.press("Escape");
        continue;
      }
      await item.click();
      await page.waitForTimeout(1200);
      // Some items ask for a name in the tree (groups) instead of opening a tab.
      const rename = page.getByRole("textbox", { name: /新名称|New name/ });
      if (await rename.isVisible().catch(() => false)) {
        row.saveMessage = "在树里直接起名（不开标签页）";
        await page.keyboard.press("Escape");
        continue;
      }
      row.opened = (await page.locator("[data-tab-id]").count()) > before;
      row.title = (await page.locator("h1, [data-page-title]").first().innerText().catch(() => "")).trim();
      const name = page.getByRole("textbox", { name: "名称", exact: true }).first();
      row.infoName = await name.isVisible().catch(() => false);
      row.infoDescription = await page.getByRole("textbox", { name: "说明", exact: true }).first().isVisible().catch(() => false);
      row.infoTags = await page.getByLabel("标签", { exact: true }).first().isVisible().catch(() => false);
      row.envSelector = await page.getByRole("combobox", { name: "本标签页的环境" }).isVisible().catch(() => false);
      row.unsavedMark = await main(page).getByText("未保存").first().isVisible().catch(() => false);
      row.suspectKeys = await suspectKeys(page);
      row.alerts = await alerts(page);
      await page.screenshot({ path: path.join(DIR, `${String(i).padStart(2, "0")}-new.png`) });

      const given = `走查${String(i).padStart(2, "0")}`;
      if (row.infoName) await name.fill(given);
      await page.keyboard.press("ControlOrMeta+s");
      await page.waitForTimeout(1500);
      row.alertsAfter = await alerts(page);
      row.saved = !(await main(page).getByText("未保存").first().isVisible().catch(() => false)) && (await page.locator("[data-tree-key]", { hasText: given }).count()) > 0;
      row.saveMessage = row.alertsAfter.join(" | ").slice(0, 300);
      await page.screenshot({ path: path.join(DIR, `${String(i).padStart(2, "0")}-saved.png`) });

      if (row.saved) {
        await page.keyboard.press("ControlOrMeta+Shift+w");
        await page.locator("[data-tree-key]", { hasText: given }).first().click();
        await page.waitForTimeout(1000);
        row.reopened = (await page.locator("[data-tab-id]", { hasText: given }).count()) > 0 && !(await page.getByText("无法打开这一项").isVisible().catch(() => false));
        const more = await suspectKeys(page);
        for (const k of more) if (!row.suspectKeys.includes(k)) row.suspectKeys.push(k);
        await page.screenshot({ path: path.join(DIR, `${String(i).padStart(2, "0")}-reopened.png`) });
      }
    } catch (e) {
      row.saveMessage = `走查中断：${String(e).slice(0, 200)}`;
      await page.screenshot({ path: path.join(DIR, `${String(i).padStart(2, "0")}-error.png`) }).catch(() => undefined);
    }
  }
  writeFileSync(path.join(DIR, "results.json"), JSON.stringify(rows, null, 2));
  expect(rows.length).toBeGreaterThan(20);
});
