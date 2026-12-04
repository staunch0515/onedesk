/**
 * Stage 6 §12.2–§12.3 (D582) against the REAL kernel and the real book and note plugins: a book with two chapters, one
 * embedding a note. “Print…” (⌘P) on the contents prints the whole book: every chapter loaded, the embed in its place,
 * each chapter on a new sheet, nothing else of the window. A single note prints the same way. “Export” writes Markdown
 * with the embed printed in its place (no `![[` left).
 * Screenshots (not checked in): test-results/screenshots/s6-10-*.png.
 */
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { DEVHOST, OUT, openKernel, rpc, startHost, stopHost, type Host } from "./kernel-host";

test.use({ viewport: { width: 1440, height: 900 }, locale: "en-US" });
test.describe.configure({ mode: "serial" });
test.setTimeout(180_000);
test.use({ actionTimeout: 20_000 });

let h: Host;
let base: string;
let out: string;

test.beforeAll(async () => {
  test.skip(!existsSync(DEVHOST), `onedesk-devhost not built at ${DEVHOST}`);
  base = realpathSync(mkdtempSync(path.join(tmpdir(), "od-s6p-")));
  h = await startHost(path.join(base, "a"));
  out = path.join(base, "out");
  mkdirSync(out, { recursive: true });
});
test.afterAll(async () => {
  if (h) await stopHost(h);
  if (base) rmSync(base, { recursive: true, force: true });
});

const B = "org.onedesk.book";
const s6 = (page: Page, name: string) => page.screenshot({ path: path.join(OUT, `s6-10-${name}.png`), fullPage: true });
async function make(page: Page, kind: string, parent: string | null, changes: Record<string, unknown>): Promise<string> {
  const target = parent ? `new:${kind}?parent=${parent}` : `new:${kind}`;
  return (await rpc<{ page: { resourceId: string } }>(page, h, "page.save", { target, changes })).page.resourceId;
}
/** The contents page a new book comes with, renamed so it can be found. */
async function contentsOf(page: Page, book: string) {
  type N = { key: string; label: string; kind: string; target?: string };
  const top = (await rpc<{ nodes: N[] }>(page, h, "tree.children", { tree: "resources" })).nodes;
  const node = top.find((n) => n.target === `resource:${book}`)!;
  const kids = (await rpc<{ nodes: N[] }>(page, h, "tree.children", { tree: "resources", parent: node.key })).nodes;
  const toc = kids.find((k) => k.kind.endsWith(":toc"))!;
  await rpc(page, h, "page.save", { target: toc.target, changes: { name: "Contents" } });
}
async function open(page: Page, name: string) {
  await page.getByRole("button", { name: "Expand all" }).first().click();
  await page.getByRole("treeitem", { name, exact: true }).first().click();
  await expect(page.getByRole("heading", { level: 1, name })).toBeVisible({ timeout: 15_000 });
}
/** ⌘P; the browser's print dialog is replaced by a counter (the desktop app uses its window's own). */
async function print(page: Page) {
  const before = await page.evaluate(() => (window as unknown as { __printed?: number }).__printed ?? 0);
  await page.keyboard.press("ControlOrMeta+p");
  await expect.poll(() => page.evaluate(() => (window as unknown as { __printed?: number }).__printed ?? 0), { timeout: 60_000 }).toBe(before + 1);
}
const copy = (page: Page) => page.locator("body > .od-print-root");

test("the whole book prints: every chapter, the embed in its place, each chapter on a new sheet; nothing else", async ({ page }) => {
  await page.addInitScript(() => {
    window.print = () => {
      const w = window as unknown as { __printed?: number };
      w.__printed = (w.__printed ?? 0) + 1;
    };
  });
  await openKernel(page, h);
  await make(page, "org.onedesk.note:note", null, { name: "Glossary", "body.text": "A term explained here." });
  const book = await make(page, `${B}:book`, null, { name: "Maths" });
  await make(page, `${B}:page`, book, { name: "Lesson one", "body.text": "First lesson.\n\n![[Glossary]]\n\nAfter the glossary." });
  await make(page, `${B}:page`, book, { name: "Lesson two", "body.text": "Second lesson, the last." });
  await contentsOf(page, book);
  await page.reload();
  await open(page, "Contents");
  await expect(page.getByText("First lesson.").first()).toBeVisible({ timeout: 15_000 });

  await print(page);
  await expect(copy(page)).toHaveCount(1);
  const text = await copy(page).innerText();
  expect(text).toContain("First lesson.");
  expect(text).toContain("A term explained here.");
  expect(text).toContain("Second lesson, the last.");
  expect(text.indexOf("Lesson one")).toBeLessThan(text.indexOf("Lesson two"));
  await expect(copy(page).locator(".od-sequence__item--break")).toHaveCount(2);
  // On paper only the copy shows: not the tree, the title bar or the reader's table of contents.
  await page.emulateMedia({ media: "print" });
  await expect(page.locator(".od-titlebar__actions").first()).toBeHidden();
  await expect(copy(page)).toBeVisible();
  await expect(copy(page).getByText("Numbering")).toBeHidden();
  await s6(page, "1-print-book");
  await page.emulateMedia({ media: "screen" });
  await expect(copy(page)).toBeHidden();
});

test("one page prints the same way", async ({ page }) => {
  await page.addInitScript(() => {
    window.print = () => {
      const w = window as unknown as { __printed?: number };
      w.__printed = (w.__printed ?? 0) + 1;
    };
  });
  await openKernel(page, h);
  await open(page, "Glossary");
  await print(page);
  const text = await copy(page).innerText();
  expect(text).toContain("A term explained here.");
  expect(text).not.toContain("Lesson one");
  await page.emulateMedia({ media: "print" });
  await s6(page, "2-print-page");
});

test("export prints what a page embeds in its place", async ({ page }) => {
  await openKernel(page, h);
  await rpc(page, h, "plugin.grantFolder", { plugin: B, path: out });
  await page.reload();
  await open(page, "Contents");
  const bar = page.locator(".od-titlebar__actions");
  const direct = bar.getByRole("button", { name: "Export", exact: true });
  if (await direct.isVisible()) await direct.click();
  else {
    await bar.getByRole("button", { name: "More" }).click();
    await page.getByRole("menuitem", { name: "Export", exact: true }).click();
  }
  await expect(page.getByText(/Exported to/).first()).toBeVisible({ timeout: 30_000 });
  const md = readFileSync(path.join(out, readdirSync(out).find((f) => f.endsWith(".md"))!), "utf8");
  expect(md).not.toContain("![[");
  expect(md).toContain("A term explained here.");
  expect(md).toContain("After the glossary.");
});
