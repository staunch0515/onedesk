/**
 * Stage 6 §9 (D577) against the REAL kernel and the real book and folder-mailbox plugins, two workspaces (two devhosts)
 * sharing a mailbox: the author publishes a book; the reader imports the copy, proposes a change on its page (saving goes
 * into the proposal, the copy stays), and sends it through the mailbox; the author reviews it as any proposal, and the
 * answer goes back by itself; the reader sees what was accepted.
 * Screenshots (not checked in): test-results/screenshots/s6-7-*.png.
 */
import { existsSync, mkdirSync, mkdtempSync, readdirSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { DEVHOST, OUT, openKernel, rpc, startHost, stopHost, ui, type Host } from "./kernel-host";

test.use({ viewport: { width: 1440, height: 900 }, locale: "en-US" });
test.describe.configure({ mode: "serial" });
test.setTimeout(240_000);
test.use({ actionTimeout: 20_000 });

let a: Host;
let b: Host;
let base: string;
let shared: string;
let out: string;

test.beforeAll(async () => {
  test.skip(!existsSync(DEVHOST), `onedesk-devhost not built at ${DEVHOST}`);
  base = realpathSync(mkdtempSync(path.join(tmpdir(), "od-s6p-")));
  a = await startHost(path.join(base, "a"));
  b = await startHost(path.join(base, "b"));
  shared = path.join(base, "shared");
  out = path.join(base, "out");
  mkdirSync(shared, { recursive: true });
  mkdirSync(out, { recursive: true });
});
test.afterAll(async () => {
  if (a) await stopHost(a);
  if (b) await stopHost(b);
  if (base) rmSync(base, { recursive: true, force: true });
});

const F = "org.onedesk.box.folder";
const B = "org.onedesk.book";
type Node = { key: string; label: string };
const s6 = (page: Page, name: string) => page.screenshot({ path: path.join(OUT, `s6-7-${name}.png`) });
const bar = (page: Page) => page.locator(".od-titlebar__actions");
async function make(page: Page, h: Host, kind: string, parent: string | null, changes: Record<string, unknown>): Promise<string> {
  const target = parent ? `new:${kind}?parent=${parent}` : `new:${kind}`;
  return (await rpc<{ page: { resourceId: string } }>(page, h, "page.save", { target, changes })).page.resourceId;
}
async function open(page: Page, name: string) {
  await page.getByRole("button", { name: "Expand all" }).first().click();
  await page.getByRole("treeitem", { name, exact: true }).first().click();
  await expect(page.getByRole("heading", { level: 1, name })).toBeVisible({ timeout: 15_000 });
}
/** A page button: on the bar, or under "More" when the bar is full. */
async function press(page: Page, name: string) {
  const direct = bar(page).getByRole("button", { name, exact: true });
  if (await direct.waitFor({ state: "visible", timeout: 5_000 }).then(() => true, () => false)) return direct.click();
  await bar(page).getByRole("button", { name: "More" }).click();
  await page.getByRole("menuitem", { name, exact: true }).click();
}
const mailbox = async (page: Page, h: Host) => (await rpc<{ mailboxes: { id: string }[] }>(page, h, "post.status", {})).mailboxes[0]!.id;
const look = async (page: Page, h: Host) => rpc(page, h, "post.now", { id: await mailbox(page, h) });

let book = "";
let birds = "";
let trees = "";

test("set up: identities, one mailbox, each other's cards; the author publishes a book; the reader imports it", async ({ page }) => {
  for (const [h, name] of [[a, "Ann Writer"], [b, "Bo Reader"]] as const) {
    await openKernel(page, h);
    await rpc(page, h, "app.identityCreate", { name });
    await rpc(page, h, "plugin.grantFolder", { plugin: F, path: shared });
    const mb = await make(page, h, `${F}:mailbox`, null, { name: "Ann and Bo", "body.folder": shared });
    await rpc(page, h, "post.setup", { id: mb });
  }
  for (const h of [a, b]) {
    await openKernel(page, h);
    const id = await mailbox(page, h);
    for (const c of await rpc<{ fingerprint: string }[]>(page, h, "post.cards", { id })) await rpc(page, h, "post.addCard", { id, fingerprint: c.fingerprint, checked: true });
  }

  await openKernel(page, a);
  await rpc(page, a, "plugin.grantFolder", { plugin: B, path: out });
  book = await make(page, a, `${B}:book`, null, { name: "Field guide" });
  await expect.poll(async () => (await rpc<{ nodes: Node[] }>(page, a, "tree.children", { tree: "resources", parent: book })).nodes.length).toBe(2);
  birds = await make(page, a, `${B}:page`, book, { name: "Birds", "body.text": "Birds have feathers.\n\nMost birds can fly." });
  trees = await make(page, a, `${B}:page`, book, { name: "Trees", "body.text": "Trees are tall plants." });
  await make(page, a, `${B}:colophon`, book, { name: "Colophon", "body.publisher": "Ann Writer" });
  await page.reload();
  await open(page, "Colophon");
  await press(page, "Publish new edition");
  await expect.poll(() => readdirSync(out).filter((f) => f.endsWith(".odpack") && !f.startsWith("._")).length, { timeout: 30_000 }).toBeGreaterThan(0);
  const file = readdirSync(out).find((f) => f.endsWith(".odpack") && !f.startsWith("._"))!;

  await openKernel(page, b);
  await rpc(page, b, "package.import", { path: path.join(out, file) });
  await page.reload();
  await expect(page.getByRole("treeitem", { name: /Field guide/ })).toBeVisible({ timeout: 15_000 });
});

test("the reader proposes changes on the copy's page: saved into the proposal, the copy stays; then sends it", async ({ page }) => {
  await openKernel(page, b);
  await open(page, "Birds");
  await press(page, "Propose changes");
  await expect(page.getByText("Proposing changes to “Field guide”")).toBeVisible({ timeout: 15_000 });
  await expect(page.getByText(/Changed so far: 0/)).toBeVisible();
  const text = page.getByRole("textbox").filter({ hasText: "Most birds can fly." }).first();
  await text.fill("Birds have feathers.\n\nMost birds can fly; penguins and ostriches cannot.");
  await page.keyboard.press("ControlOrMeta+s");
  await expect(page.getByText(/Changed so far: 1/)).toBeVisible({ timeout: 15_000 });
  await s6(page, "1-proposing");
  // The copy itself is as it was.
  expect((await rpc<{ body: { text: string } }>(page, b, "resource.get", { id: birds })).body.text).toBe("Birds have feathers.\n\nMost birds can fly.");
  // A second page of the same book joins the same proposal.
  await open(page, "Trees");
  await expect(page.getByText(/Changed so far: 1/)).toBeVisible({ timeout: 15_000 });
  await page.getByRole("textbox").filter({ hasText: "Trees are tall plants." }).first().fill("Trees are tall woody plants.");
  await page.keyboard.press("ControlOrMeta+s");
  await expect(page.getByText(/Changed so far: 2/)).toBeVisible({ timeout: 15_000 });

  await page.getByRole("button", { name: "Send to the author…" }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog.getByRole("combobox", { name: "How it goes" })).toContainText("Through the mailbox “Ann and Bo”");
  await dialog.getByRole("textbox").first().fill("Two small fixes from a reader.");
  await s6(page, "2-send");
  await dialog.getByRole("button", { name: "Send", exact: true }).click();
  await expect(page.getByText(/Sent: Ann and Bo/).first()).toBeVisible({ timeout: 15_000 });
  await expect(page.getByText("Proposing changes to “Field guide”")).toBeHidden();
  await look(page, b);
});

test("the author takes it from the mailbox and reviews it as any proposal; the answer goes back by itself", async ({ page }) => {
  await openKernel(page, a);
  await look(page, a);
  await expect.poll(async () => (await rpc<{ pending: number }>(page, a, "proposal.count", {})).pending, { timeout: 30_000 }).toBe(1);
  await page.reload();
  await page.getByRole("navigation", { name: "Views" }).getByRole("button", { name: /^Proposals to review/ }).click();
  await ui.node(page, "Field guide").click();
  await expect(page.getByText(/Bo Reader sent these changes, made against edition 1, printing 1 of “Field guide”/)).toBeVisible({ timeout: 15_000 });
  await expect(page.getByRole("paragraph").filter({ hasText: "Two small fixes from a reader." })).toBeVisible();
  await expect(page.getByText(/answer goes back through the mailbox/)).toBeVisible();
  await s6(page, "3-review");
  const item = (n: RegExp) => page.locator("section", { has: page.getByRole("heading", { name: n }) }).last();
  await item(/Change · Birds/).getByRole("button", { name: "Accept", exact: true }).click();
  await expect(item(/Change · Birds/).getByText("Accepted")).toBeVisible({ timeout: 15_000 });
  await page.getByRole("textbox", { name: "Note on the decision" }).fill("Thanks — the trees line stays as it is.");
  await item(/Change · Trees/).getByRole("button", { name: "Reject", exact: true }).click();
  await expect(page.getByText(/Answer sent on/)).toBeVisible({ timeout: 15_000 });
  expect((await rpc<{ body: { text: string } }>(page, a, "resource.get", { id: birds })).body.text).toContain("penguins");
  expect((await rpc<{ body: { text: string } }>(page, a, "resource.get", { id: trees })).body.text).toBe("Trees are tall plants.");
  await look(page, a);
});

test("the reader takes the answer: which were accepted and what the author said", async ({ page }) => {
  await openKernel(page, b);
  await look(page, b);
  await page.reload();
  await page.getByRole("button", { name: "Expand all" }).first().click();
  const views = page.getByRole("navigation", { name: "Views" });
  await views.getByRole("button", { name: /^Proposals to review/ }).click();
  await page.getByRole("button", { name: "Expand all" }).first().click();
  await ui.node(page, "Field guide").click();
  await expect(page.getByText(/Ann Writer accepted 1 and declined 1\. Their note: Thanks/)).toBeVisible({ timeout: 30_000 });
  await expect(page.getByRole("button", { name: "Accept all" })).toHaveCount(0);
  await expect(page.getByText("Top level / Proposals I sent")).toBeVisible();
  await s6(page, "4-answer");
});

test("the author publishes a new edition; the reader takes it and the accepted change is in the book", async ({ page }) => {
  await openKernel(page, a);
  const before = new Set(readdirSync(out));
  await open(page, "Colophon");
  await press(page, "Publish new edition");
  await expect.poll(() => readdirSync(out).filter((f) => f.endsWith(".odpack") && !f.startsWith("._") && !before.has(f)).length, { timeout: 30_000 }).toBeGreaterThan(0);
  const file = readdirSync(out).find((f) => f.endsWith(".odpack") && !f.startsWith("._") && !before.has(f))!;
  await openKernel(page, b);
  await rpc(page, b, "package.import", { path: path.join(out, file) });
  expect((await rpc<{ body: { text: string } }>(page, b, "resource.get", { id: birds })).body.text).toContain("penguins and ostriches cannot");
  expect((await rpc<{ body: { text: string } }>(page, b, "resource.get", { id: trees })).body.text).toBe("Trees are tall plants.");
});
