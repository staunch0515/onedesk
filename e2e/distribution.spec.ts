/**
 * Stage 3 (docs/blueprint/stages/3-distribution.md) against the REAL kernel, two people (two devhosts, two identities):
 * a publisher publishes a book from its colophon and a note from a release list, and has the release list signed for
 * the folder; a reader subscribes to that folder — and to the same folder served over HTTP — confirms the publisher,
 * checks, gets the book through the usual import confirmation, sees what the publisher withdrew, and is told when the
 * place hands out an older list than one already seen. Screenshots (not checked in): test-results/screenshots/dist-*.png.
 */
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync } from "node:fs";
import http from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import path from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { DEVHOST, OUT, bundledPlugins, openKernel, rpc, startHost, stopHost, ui, type Host } from "./kernel-host";

test.use({ viewport: { width: 1440, height: 900 }, locale: "en-US" });
test.describe.configure({ mode: "serial" });
test.setTimeout(240_000);

const D = "org.onedesk.distribution";
const B = "org.onedesk.book";
let publisher: Host;
let reader: Host;
let base: string;
let rel: string;
let server: http.Server;
let web = "";

test.beforeAll(async () => {
  test.skip(!existsSync(DEVHOST), `onedesk-devhost not built at ${DEVHOST}`);
  base = realpathSync(mkdtempSync(path.join(tmpdir(), "od-dist-")));
  // Only what OneDesk bundles, no official publisher: the plugins are what they are for a user (stage 3 §3.1 #12).
  publisher = await startHost(path.join(base, "publisher"), {}, bundledPlugins(), { official: "none" });
  reader = await startHost(path.join(base, "reader"), {}, bundledPlugins(), { official: "none" });
  rel = path.join(base, "rel");
  mkdirSync(rel, { recursive: true });
  // The same folder on the web (a static file server on this computer only).
  server = http.createServer((req, res) => {
    const name = decodeURIComponent(String(req.url || "/").split("?")[0]!.replace(/^\/+/, ""));
    const file = path.join(rel, name);
    if (!name || name.includes("..") || !existsSync(file)) {
      res.writeHead(404).end();
      return;
    }
    res.writeHead(200, { "content-type": "application/octet-stream" }).end(readFileSync(file));
  });
  await new Promise<void>((r) => server.listen(0, "127.0.0.1", () => r()));
  web = `http://127.0.0.1:${(server.address() as AddressInfo).port}/`;
});
test.afterAll(async () => {
  if (server) server.close();
  if (publisher) await stopHost(publisher);
  if (reader) await stopHost(reader);
  if (base) rmSync(base, { recursive: true, force: true });
});

const shot = (page: Page, name: string) => page.screenshot({ path: path.join(OUT, `dist-${name}.png`) });
const action = (page: Page, name: string) => page.locator(".od-titlebar__actions").getByRole("button", { name, exact: true });

async function make(page: Page, h: Host, kind: string, parent: string | null, changes: Record<string, unknown>): Promise<string> {
  const target = parent ? `new:${kind}?parent=${parent}` : `new:${kind}`;
  return (await rpc<{ page: { resourceId: string } }>(page, h, "page.save", { target, changes })).page.resourceId;
}
type Run = { status: string; output?: { text?: string }; error?: { code: string; reason?: string } };
async function runOn(page: Page, h: Host, action: string, id: string): Promise<Run> {
  const run = await rpc<string>(page, h, "run.start", { action, resourceId: id, target: `resource:${id}`, tabId: "t", input: {}, params: {} });
  await expect.poll(async () => (await rpc<Run>(page, h, "run.get", { id: run })).status, { timeout: 60_000 }).not.toBe("running");
  return rpc<Run>(page, h, "run.get", { id: run });
}
const event = (page: Page, h: Host, id: string, name: string, context: Record<string, unknown> = {}) =>
  rpc<{ message?: unknown }>(page, h, "page.event", { target: `resource:${id}`, event: name, context: { locale: "en-US", params: {}, ...context } });
/** From New (原-19): the kind's menu item, a name in the info panel, saved; its id. */
async function fromNew(page: Page, h: Host, item: string, name: string): Promise<string> {
  await page.getByRole("button", { name: "New", exact: true }).first().click();
  await page.getByRole("menuitem", { name: item, exact: true }).click();
  const info = page.getByRole("complementary", { name: "Info" });
  await expect(info.getByText("Not saved yet")).toBeVisible();
  await info.getByRole("textbox", { name: "Name" }).fill(name);
  await page.keyboard.press("ControlOrMeta+s");
  await expect(page.getByRole("heading", { level: 1, name })).toBeVisible();
  const top = await rpc<{ nodes: { key: string; label: string }[] }>(page, h, "tree.children", { tree: "resources", parent: null });
  return top.nodes.find((n) => n.label === name)!.key;
}
const body = async (page: Page, h: Host, id: string) => (await rpc<{ body: Record<string, any> }>(page, h, "resource.get", { id })).body;

let book = "";
let listing = "";

test("the publisher publishes a book and a note, and has the release list signed", async ({ page }) => {
  await openKernel(page, publisher);
  await rpc(page, publisher, "app.identityCreate", { name: "Press" });
  for (const p of [B, D]) await rpc(page, publisher, "plugin.grantFolder", { plugin: p, path: rel });
  // A book, published from its colophon (as now).
  book = await make(page, publisher, `${B}:book`, null, { name: "Field guide" });
  await make(page, publisher, `${B}:page`, book, { name: "Birds", "body.text": "Sparrows." });
  const colophon = await make(page, publisher, `${B}:colophon`, book, { name: "Colophon", "body.split": false });
  expect((await runOn(page, publisher, `${B}:publish`, colophon)).status).toBe("success");
  // A note is not a book: from New → Release list, it is added and published on its row (stage 3 §0.1).
  const note = await make(page, publisher, "org.onedesk.note:note", null, { name: "Errand", "body.text": "Buy seed." });
  listing = await fromNew(page, publisher, "Release list", "Press releases");
  await rpc(page, publisher, "page.save", { target: `resource:${listing}`, changes: { "body.folder": rel, "body.title": "Press releases" } });
  await event(page, publisher, listing, "add", { params: { newItem: note } });
  const printed = await event(page, publisher, listing, "publish", { row: note });
  expect(JSON.stringify(printed.message)).toContain("Errand-1.1.odpack");
  const made = await runOn(page, publisher, `${D}:generate`, listing);
  expect(made.status, JSON.stringify(made)).toBe("success");
  expect((await body(page, publisher, listing)).result).toMatchObject({ serial: 1, items: 2, skipped: [] });
  expect(existsSync(path.join(rel, "releases.json"))).toBe(true);
  // The listing page, as the publisher sees it.
  await page.reload();
  await page.getByRole("treeitem", { name: "Press releases", exact: true }).click();
  await expect(page.getByText(/Release list no\. 1 made with 2 item/).first()).toBeVisible();
  await shot(page, "listing");
  // Under the form, the files in the folder: a table as tall as its rows, not squeezed away (stage 3 用过).
  const offered = page.getByRole("row", { name: /Errand-1\.1\.odpack/ });
  await offered.scrollIntoViewIfNeeded();
  expect((await offered.boundingBox())?.height ?? 0).toBeGreaterThan(10);
  await expect(offered).toBeInViewport();
  await expect(offered).toContainText("Offered");
  await shot(page, "listing-files");
});

let sub = "";

test("the reader subscribes, confirms the publisher, checks and gets the book with the usual confirmation", async ({ page }) => {
  await openKernel(page, reader);
  await rpc(page, reader, "app.identityCreate", { name: "Reader" });
  await rpc(page, reader, "plugin.grantFolder", { plugin: D, path: rel });
  sub = await fromNew(page, reader, "Subscription", "Press");
  await page.getByRole("textbox", { name: "Address" }).fill(rel);
  await page.keyboard.press("ControlOrMeta+s");
  await expect.poll(async () => (await body(page, reader, sub)).address).toBe(rel);
  await action(page, "Check").click();
  await expect(page.getByText(/This is the release place of Press/).first()).toBeVisible({ timeout: 30_000 });
  await shot(page, "confirm-publisher");
  await action(page, "Confirm the publisher").click();
  await action(page, "Check").click();
  const row = page.getByRole("row", { name: /Field guide/ });
  await expect(row).toContainText("Ready to get", { timeout: 30_000 });
  await expect(page.getByRole("row", { name: /Errand/ })).toBeVisible();
  await row.click();
  await action(page, "Get").click();
  const dialog = page.getByRole("dialog");
  await expect(dialog).toContainText("Releases asks you to import this.");
  await expect(dialog).toContainText("Signature valid");
  await shot(page, "import-dialog");
  await dialog.getByRole("button", { name: "Import", exact: true }).click();
  await expect(dialog).toHaveCount(0, { timeout: 15_000 });
  await expect.poll(async () => (await rpc<{ copy?: { edition: number } } | null>(page, reader, "resource.get", { id: book }))?.copy?.edition).toBe(1);
});

test("a withdrawn file is shown with its reason; an older list is refused", async ({ page }) => {
  await openKernel(page, publisher);
  const old = path.join(base, "releases-1.json");
  copyFileSync(path.join(rel, "releases.json"), old);
  await event(page, publisher, listing, "withdraw", { row: "Errand-1.1.odpack", params: { reason: "Wrong seed" } });
  expect((await runOn(page, publisher, `${D}:generate`, listing)).status).toBe("success");
  expect((await body(page, publisher, listing)).result).toMatchObject({ serial: 2, items: 1 });

  await openKernel(page, reader);
  expect((await runOn(page, reader, `${D}:check`, sub)).status).toBe("success");
  await page.reload();
  await page.getByRole("treeitem", { name: "Press", exact: true }).click();
  await expect(page.getByText(/withdrew Errand-1\.1\.odpack: Wrong seed/).first()).toBeVisible();
  await shot(page, "withdrawn");
  // The place hands out the list seen before: refused, nothing taken.
  copyFileSync(old, path.join(rel, "releases.json"));
  const r = await runOn(page, reader, `${D}:check`, sub);
  expect(r.status).toBe("error");
  expect((await body(page, reader, sub)).error).toBe("olderListing");
});

test("the same place over HTTP: the files are fetched and checked against the list", async ({ page }) => {
  // Put the newer list back first.
  await openKernel(page, publisher);
  expect((await runOn(page, publisher, `${D}:generate`, listing)).status).toBe("success");
  await openKernel(page, reader);
  const w = await make(page, reader, `${D}:subscription`, null, { name: "Press on the web", "body.address": web });
  const first = await runOn(page, reader, `${D}:check`, w);
  expect((await body(page, reader, w)).pending, JSON.stringify(first)).toMatchObject({ name: "Press" });
  await event(page, reader, w, "trust");
  expect((await runOn(page, reader, `${D}:check`, w)).status).toBe("success");
  const b = await body(page, reader, w);
  expect(b.serial).toBe(3);
  expect(Object.keys(b.files)).toHaveLength(1);
  // The market shows both places (and nothing from an official one: there is none here).
  await page.reload();
  await ui.activity(page, "Market").click();
  await page.getByRole("treeitem", { name: "All", exact: true }).click();
  await expect(page.getByRole("row", { name: /Press on the web/ })).toBeVisible();
  // The reader has this book already: getting it again would update it (the import confirmation says whether).
  await expect(page.getByRole("row", { name: /Press on the web/ })).toContainText("Here already");
  await shot(page, "market");
});
