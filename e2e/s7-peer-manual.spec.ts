/**
 * Stage 7 §14.4, the first half of chapter 12's “done” (docs/blueprint/stages/7-shared-books.md): against the REAL
 * kernel and the real book, letters and folder plugins, two workspaces (two devhosts) with one shared folder that is both
 * their mailbox and the manual's shared box. Ann makes a manual from “New”, adds a members page, puts Bo on it as
 * editor, applies it and sends the invitation; Bo opens the letter, chooses where the shared box is and joins. Each writes
 * a chapter; both change the same paragraph: the later one counts, the other is kept as a change to review, and Bo
 * takes it. At the end both copies are the same.
 * Screenshots (not checked in): test-results/screenshots/s7-peer-*.png.
 */
import { existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { DEVHOST, OUT, openKernel, rpc, startHost, stopHost, type Host } from "./kernel-host";

test.use({ viewport: { width: 1440, height: 900 }, locale: "en-US" });
test.describe.configure({ mode: "serial" });
test.setTimeout(240_000);
test.use({ actionTimeout: 20_000 });

let a: Host;
let b: Host;
let base: string;
let shared: string;

test.beforeAll(async () => {
  test.skip(!existsSync(DEVHOST), `onedesk-devhost not built at ${DEVHOST}`);
  base = realpathSync(mkdtempSync(path.join(tmpdir(), "od-s7p-")));
  [a, b] = (await Promise.all(["a", "b"].map((n) => startHost(path.join(base, n))))) as [Host, Host];
  shared = path.join(base, "shared");
  mkdirSync(shared, { recursive: true });
});
test.afterAll(async () => {
  for (const h of [a, b]) if (h) await stopHost(h);
  if (base) rmSync(base, { recursive: true, force: true });
});

const F = "org.onedesk.box.folder";
const I = "org.onedesk.inbox";
const B = "org.onedesk.book";
type Node = { key: string; label: string; kind?: string };
const shot = (page: Page, name: string) => page.screenshot({ path: path.join(OUT, `s7-peer-${name}.png`) });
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
async function press(page: Page, name: string) {
  const direct = bar(page).getByRole("button", { name, exact: true });
  if (await direct.waitFor({ state: "visible", timeout: 5_000 }).then(() => true, () => false)) return direct.click();
  await bar(page).getByRole("button", { name: "More" }).click();
  await page.getByRole("menuitem", { name, exact: true }).click();
}
const mailbox = async (page: Page, h: Host) => (await rpc<{ mailboxes: { id: string }[] }>(page, h, "post.status", {})).mailboxes[0]!.id;
const look = async (page: Page, h: Host) => rpc(page, h, "post.now", { id: await mailbox(page, h) });
const syncNow = (page: Page, h: Host) => rpc(page, h, "sync.now", {});
async function kids(page: Page, h: Host, parent?: string): Promise<Node[]> {
  return (await rpc<{ nodes: Node[] }>(page, h, "tree.children", { tree: "resources", ...(parent ? { parent } : {}) })).nodes;
}
async function find(page: Page, h: Host, label: string, parent?: string): Promise<Node | undefined> {
  return (await kids(page, h, parent)).find((n) => n.label === label);
}
const text = async (page: Page, h: Host, id: string) => (await rpc<{ body: { text: string } }>(page, h, "resource.get", { id })).body.text;
/** A round each, both ways, until `ok` holds. */
async function rounds(page: Page, ok: () => Promise<boolean>) {
  await expect
    .poll(
      async () => {
        await syncNow(page, a);
        await syncNow(page, b);
        await syncNow(page, a);
        return ok();
      },
      { timeout: 60_000, intervals: [500, 1000, 2000] },
    )
    .toBe(true);
}

let book = "";
let one = "";

test("set up: two people, one shared folder as mailbox, each knows the other", async ({ page }) => {
  for (const [h, name] of [[a, "Ann"], [b, "Bo"]] as const) {
    await openKernel(page, h);
    await rpc(page, h, "app.identityCreate", { name });
    await rpc(page, h, "plugin.grantFolder", { plugin: F, path: shared });
    const mb = await make(page, h, `${F}:mailbox`, null, { name: "Office", "body.folder": shared });
    await rpc(page, h, "post.setup", { id: mb });
    await make(page, h, `${I}:inbox`, null, { name: "Letters received" });
  }
  for (const h of [a, b]) {
    await openKernel(page, h);
    const id = await mailbox(page, h);
    for (const card of await rpc<{ fingerprint: string }[]>(page, h, "post.cards", { id })) await rpc(page, h, "post.addCard", { id, fingerprint: card.fingerprint, checked: true });
  }
});

test("Ann: a manual from New, a members page with Bo as editor; Apply, then Send invitations", async ({ page }) => {
  await openKernel(page, a);
  await page.getByRole("button", { name: "New", exact: true }).first().click();
  await page.getByRole("menuitem", { name: "Book", exact: true }).click();
  await page.getByRole("complementary", { name: "Info" }).getByRole("textbox", { name: "Name" }).fill("Team manual");
  await page.keyboard.press("ControlOrMeta+s");
  await expect(page.getByRole("heading", { level: 1, name: "Team manual" })).toBeVisible({ timeout: 15_000 });
  book = (await find(page, a, "Team manual"))!.key;
  one = await make(page, a, `${B}:page`, book, { name: "Opening hours", "body.text": "We open at nine.\n\nWe close at five." });

  // The members page, from New under the book: Bo as editor; the shared box is the office folder.
  const bo = (await rpc<{ nodes: Node[] }>(page, a, "tree.children", { tree: "contacts" })).nodes.find((n) => n.label.startsWith("Bo"))!.key;
  const members = await make(page, a, `${B}:members`, book, { name: "Members" });
  const office = await mailbox(page, a);
  const duties = (await rpc<{ body: { duties: unknown[] } }>(page, a, "resource.get", { id: members })).body.duties;
  await rpc(page, a, "page.save", { target: `resource:${members}`, changes: { "body.people": [{ person: bo, duty: "Editor" }], "body.place": office, ...(duties.length ? {} : { "body.duties": [{ duty: "Editor", kind: "*", create: true, edit: true, move: true, delete: false, stamp: false, propose: true, acts: "" }] }) } });
  await page.reload();
  await open(page, "Members");
  await press(page, "Apply");
  await expect(page.getByText(/Applied: version 1 of the list/).first()).toBeVisible({ timeout: 15_000 });
  await expect(page.getByText(/Shared box: Office/).first()).toBeVisible({ timeout: 15_000 });
  await press(page, "Send invitations");
  await expect(page.getByText("1 invitations sent.").first()).toBeVisible({ timeout: 15_000 });
  await shot(page, "1-invited");
  await look(page, a);
});

test("Bo: opens the invitation, chooses where the shared box is, clicks Join; the manual comes", async ({ page }) => {
  await openKernel(page, b);
  await expect
    .poll(
      async () => {
        await look(page, a);
        await look(page, b);
        const top = await find(page, b, "Letters received");
        return top ? (await kids(page, b, top.key)).some((n) => n.label === "Members") : false;
      },
      { timeout: 60_000, intervals: [500, 1000, 2000] },
    )
    .toBe(true);
  await page.reload();
  await open(page, "Members");
  await expect(page.getByText(/You are invited to "Team manual" as Editor/)).toBeVisible({ timeout: 15_000 });
  await page.getByRole("combobox", { name: "Shared box" }).click();
  await page.getByRole("option", { name: "Office" }).first().click();
  await press(page, "Join");
  await expect(page.getByText(/Joined\. The book is being fetched/).first()).toBeVisible({ timeout: 15_000 });
  await shot(page, "2-joined");
  await rounds(page, async () => (await kids(page, b)).some((n) => n.label === "Team manual"));
  expect(await text(page, b, one)).toBe("We open at nine.\n\nWe close at five.");
});

test("each writes a chapter; both change the same paragraph; the copies agree and the other version waits for review", async ({ page }) => {
  await openKernel(page, a);
  await make(page, a, `${B}:page`, book, { name: "Holidays", "body.text": "Closed on public holidays." });
  await openKernel(page, b);
  await make(page, b, `${B}:page`, book, { name: "Phones", "body.text": "Answer by the third ring." });
  await rounds(page, async () => {
    const at = async (h: Host) => (await kids(page, h, book)).map((n) => n.label).sort().join("|");
    const [x, y] = [await at(a), await at(b)];
    return x === y && x.includes("Holidays") && x.includes("Phones");
  });
  // The same paragraph, on both, before either sees the other.
  await rpc(page, a, "page.save", { target: `resource:${one}`, changes: { "body.text": "We open at eight.\n\nWe close at five." } });
  await rpc(page, b, "page.save", { target: `resource:${one}`, changes: { "body.text": "We open at half past eight.\n\nWe close at five." } });
  await rounds(page, async () => (await text(page, a, one)) === (await text(page, b, one)));
  expect(await text(page, a, one)).toBe("We open at half past eight.\n\nWe close at five.");
  // The other version is the same change to review on both copies.
  const pending = async (h: Host) => rpc<{ ids: string[]; pending: number }>(page, h, "proposal.count", {});
  expect((await pending(a)).ids).toEqual((await pending(b)).ids);
  expect((await pending(b)).pending).toBe(1);
  await shot(page, "3-same");
});

test("Bo, the editor, takes Ann's version from “Proposals to review”; Ann's copy follows and nothing is left to review", async ({ page }) => {
  await openKernel(page, b);
  await page.getByRole("navigation", { name: "Views" }).getByRole("button", { name: /^Proposals to review/ }).click();
  await page.getByRole("button", { name: "Expand all" }).first().click();
  await page.getByRole("treeitem", { name: "Opening hours" }).click();
  await expect(page.getByText(/A change made on another device/)).toBeVisible({ timeout: 15_000 });
  await expect(page.getByRole("row", { name: /We open at half past eight\. .*We open at eight\./ })).toBeVisible();
  await shot(page, "4-review");
  await page.getByRole("button", { name: "Accept", exact: true }).click();
  await expect(page.getByText("Accepted").first()).toBeVisible({ timeout: 15_000 });
  await rounds(page, async () => (await text(page, a, one)) === "We open at eight.\n\nWe close at five." && (await text(page, b, one)) === "We open at eight.\n\nWe close at five.");
  await rounds(page, async () => (await rpc<{ pending: number }>(page, a, "proposal.count", {})).pending === 0);
  expect((await rpc<{ pending: number }>(page, b, "proposal.count", {})).pending).toBe(0);
  // Both copies the same, page for page.
  const all = async (h: Host) => Promise.all((await kids(page, h, book)).map(async (n) => [n.label, n.kind?.endsWith(":page") ? await text(page, h, n.key) : ""]));
  expect(await all(a)).toEqual(await all(b));
});
