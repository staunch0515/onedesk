/**
 * Stage 6 §13 (D585–D587) against the REAL kernel and the real book and Markdown-import plugins.
 * - From New: an Obsidian-like folder (three levels, front matter, wiki links, Chinese and Japanese names, a picture,
 *   a broken link, a PDF, a hidden folder) becomes a book: chapters, pages, order, picture, references; the broken
 *   link and the PDF are listed.
 * - Round trip: a book exported as one file (§12.3) and imported back with "split at headings": the same chapters,
 *   pages, order, pictures and references.
 * Screenshots (not checked in): test-results/screenshots/s6-11-*.png.
 */
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { DEVHOST, OUT, openKernel, rpc, startHost, stopHost, type Host } from "./kernel-host";

test.use({ viewport: { width: 1440, height: 900 }, locale: "en-US" });
test.describe.configure({ mode: "serial" });
test.setTimeout(180_000);
test.use({ actionTimeout: 20_000 });

const B = "org.onedesk.book";
const M = "org.onedesk.import.markdown";
let h: Host;
let base: string;
let vault: string;
let exported: string;

test.beforeAll(async () => {
  test.skip(!existsSync(DEVHOST), `onedesk-devhost not built at ${DEVHOST}`);
  base = realpathSync(mkdtempSync(path.join(tmpdir(), "od-s6i-")));
  h = await startHost(path.join(base, "a"));
  vault = path.join(base, "vault");
  cpSync(path.join(import.meta.dirname, "fixtures", "markdown-vault"), vault, { recursive: true });
  exported = path.join(base, "exported");
  mkdirSync(exported, { recursive: true });
});
test.afterAll(async () => {
  if (h) await stopHost(h);
  if (base) rmSync(base, { recursive: true, force: true });
});

type Node = { key: string; label: string; kind?: string };
const s6 = (page: Page, name: string) => page.screenshot({ path: path.join(OUT, `s6-11-${name}.png`) });
const kids = async (page: Page, parent?: string) => (await rpc<{ nodes: Node[] }>(page, h, "tree.children", { tree: "resources", parent })).nodes;
/** The subtree under `parent` as indented names (chapters in brackets), cover and contents left out. */
async function outline(page: Page, parent: string, depth = 0): Promise<string[]> {
  const out: string[] = [];
  for (const n of await kids(page, parent)) {
    const res = await rpc<{ kind: string; name: string }>(page, h, "resource.get", { id: n.key });
    if (res.kind === `${B}:cover` || res.kind === `${B}:toc`) continue;
    if (res.kind === "core:group") out.push(`${"  ".repeat(depth)}[${res.name}]`, ...(await outline(page, n.key, depth + 1)));
    else out.push(`${"  ".repeat(depth)}${res.name}`);
  }
  return out;
}
async function textOf(page: Page, id: string): Promise<string> {
  return (await rpc<{ body: { text: string } }>(page, h, "resource.get", { id })).body.text;
}
async function find(page: Page, parent: string, name: string): Promise<string> {
  for (const n of await kids(page, parent)) {
    if (n.label === name) return n.key;
    const deeper = await find(page, n.key, name).catch(() => "");
    if (deeper) return deeper;
  }
  return "";
}
async function importNow(page: Page) {
  await page.locator(".od-titlebar__actions").getByRole("button", { name: "Import", exact: true }).click();
  await expect(page.getByText(/^Imported on /).first()).toBeVisible({ timeout: 60_000 });
}

test("from New: an Obsidian-like folder becomes a book", async ({ page }) => {
  await openKernel(page, h);
  await rpc(page, h, "plugin.grantFolder", { plugin: M, path: vault });
  await page.reload();
  await page.getByRole("button", { name: "New", exact: true }).first().click();
  await page.getByRole("menuitem", { name: "Book imported from a Markdown folder", exact: true }).click();
  await page.getByRole("textbox", { name: "Folder" }).fill(vault);
  await importNow(page);
  await expect(page.getByText("Imported on").first()).toContainText("made “野外笔记” (pages: 6, pictures: 1)");
  await expect(page.getByText("Not imported (1):").first()).toBeVisible();
  await expect(page.getByText("论文.pdf").first()).toBeVisible();
  await expect(page.getByText("Links that led nowhere, left as plain text (1):").first()).toBeVisible();
  await s6(page, "1-import");

  const book = (await kids(page)).find((n) => n.label === "野外笔记")!.key;
  expect(await outline(page, book)).toEqual(["野外笔记", "[基础]", "  基础", "  歩き方", "  10-跑步", "  [深一层]", "    深一层的页", "附录"]);
  const walk = await find(page, book, "歩き方");
  expect(await textOf(page, walk)).toContain("回到 [[野外笔记/基础/基础]]，或者看 不存在的页。");
  expect(await textOf(page, walk)).toContain("[[代码里的不是链接]]");
  const walkRes = await rpc<{ tags: string[]; description: string }>(page, h, "resource.get", { id: walk });
  expect(walkRes.tags).toEqual(["walk", "基础"]);
  expect(walkRes.description).toBe("一步一步\nauthor: 小林");
  const basics = await find(page, book, "基础");
  expect(await textOf(page, (await kids(page, basics))[0]!.key)).toMatch(/!\[地图\]\(blob:[0-9a-f]{64}\)/);
  const run = await find(page, book, "10-跑步");
  expect(await textOf(page, run)).toBe("跑起来。见 [[野外笔记/基础/深一层/深一层的页#第二节]]。\n");

  // The record's link opens the book; its references point at the right pages.
  await page.getByText("Open “野外笔记”", { exact: true }).click();
  await expect(page.getByRole("heading", { level: 1, name: "野外笔记" })).toBeVisible({ timeout: 15_000 });
  const out = await rpc<Array<{ target: { id: string } | null }>>(page, h, "refs.outgoing", { id: walk });
  expect(out.map((r) => r.target && r.target.id)).toEqual([basics ? (await kids(page, basics))[0]!.key : ""]);
  await s6(page, "2-book");
});

test("round trip: a book exported as one file comes back the same with “split at headings”", async ({ page }) => {
  await openKernel(page, h);
  const make = async (kind: string, parent: string | null, changes: Record<string, unknown>) =>
    (await rpc<{ page: { resourceId: string } }>(page, h, "page.save", { target: parent ? `new:${kind}?parent=${parent}` : `new:${kind}`, changes })).page.resourceId;
  const book = await make(`${B}:book`, null, { name: "Maths" });
  await expect.poll(async () => (await kids(page, book)).length).toBe(2);
  const toc = (await kids(page, book))[1]!.key;
  await make(`${B}:page`, book, { name: "Lesson 1", "body.text": "Triangles. See [[Lesson 2]]." });
  const part = (await rpc<{ key: string }>(page, h, "tree.createGroup", { tree: "resources", parent: book, name: "Part two" })).key;
  await make(`${B}:page`, part, { name: "Lesson 2", "body.text": "Squares." });
  // A picture: stored, shown on a page.
  const pngPath = path.join(import.meta.dirname, "fixtures", "markdown-vault", "图片", "地图.png");
  const pic = await rpc<{ blob: string }>(page, h, "blob.put", { data: readFileSync(pngPath).toString("base64"), name: "map.png" });
  await make(`${B}:page`, part, { name: "Lesson 3", "body.text": `Circles. ![map](blob:${pic.blob})` });

  // The book's own export, into a folder.
  await rpc(page, h, "plugin.grantFolder", { plugin: B, path: exported });
  const run = await rpc<string>(page, h, "run.start", { action: `${B}:export`, target: `resource:${toc}`, resourceId: toc, tabId: "t", input: {} });
  await expect.poll(async () => (await rpc<{ status: string }>(page, h, "run.get", { id: run })).status, { timeout: 30_000 }).toBe("success");
  expect(readdirSync(exported).filter((f) => f.endsWith(".md"))).toEqual(["Maths.md"]);

  // Imported back, split at its headings.
  await rpc(page, h, "plugin.grantFolder", { plugin: M, path: exported });
  await make(`${M}:import`, null, { name: "Maths back", "body.folder": exported, "body.split": true });
  await page.reload();
  await page.getByRole("button", { name: "Expand all" }).first().click();
  await page.getByRole("treeitem", { name: "Maths back", exact: true }).first().click();
  await importNow(page);
  await s6(page, "3-round-trip");
  // A second book of the same name (it came from the export, named by its first heading).
  const ids = (await kids(page)).filter((n) => n.label === "Maths").map((n) => n.key);
  expect(ids).toHaveLength(2);
  const imported = ids.find((id) => id !== book)!;
  expect(await outline(page, imported)).toEqual(await outline(page, book));
  const l1 = await find(page, imported, "Lesson 1");
  expect(await textOf(page, l1)).toBe("Triangles. See [[Maths/Part two/Lesson 2]].");
  // The picture came back as the same stored file (named by its content).
  expect(await textOf(page, await find(page, imported, "Lesson 3"))).toBe(`Circles. ![map](blob:${pic.blob})`);
  // Its reference found the page in the imported book, not its namesake in the first one.
  const l2 = await find(page, imported, "Lesson 2");
  const out = await rpc<Array<{ target: { id: string } | null }>>(page, h, "refs.outgoing", { id: l1 });
  expect(out.map((r) => r.target && r.target.id)).toEqual([l2]);
});
