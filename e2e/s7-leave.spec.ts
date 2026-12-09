/**
 * Stage 7 §14.4 `s7-leave` (docs/blueprint/stages/7-shared-books.md §0.1, §7): against the REAL kernel and the real
 * book, letters and folder plugins, three workspaces (three devhosts) sharing one folder. Ann's manual has Bo and Cy
 * as editors. Bo writes a page while away; meanwhile Ann takes him off the members page and applies it (the page
 * says what that means first). When Bo comes back, his page does not count: on Ann's and Cy's copies it is a change
 * waiting for review, not in the book. The book key changed: what Ann writes afterwards reaches Cy, not Bo. Then Cy
 * leaves the book himself from his copy of the members page; it is gone from his shelf.
 * Screenshots (not checked in): test-results/screenshots/s7-leave-*.png.
 */
import { existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync } from "node:fs";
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
let c: Host;
let base: string;
let shared: string;

test.beforeAll(async () => {
  test.skip(!existsSync(DEVHOST), `onedesk-devhost not built at ${DEVHOST}`);
  base = realpathSync(mkdtempSync(path.join(tmpdir(), "od-s7l-")));
  [a, b, c] = (await Promise.all(["a", "b", "c"].map((n) => startHost(path.join(base, n))))) as [Host, Host, Host];
  shared = path.join(base, "shared");
  mkdirSync(shared, { recursive: true });
});
test.afterAll(async () => {
  for (const h of [a, b, c]) if (h) await stopHost(h);
  if (base) rmSync(base, { recursive: true, force: true });
});

const F = "org.onedesk.box.folder";
const I = "org.onedesk.inbox";
const B = "org.onedesk.book";
type Node = { key: string; label: string; kind?: string };
const shot = (page: Page, name: string) => page.screenshot({ path: path.join(OUT, `s7-leave-${name}.png`) });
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
const labels = async (page: Page, h: Host, parent: string) => (await kids(page, h, parent)).map((n) => n.label).sort();
/** Rounds with the shared box by `who`, until `ok` holds. */
async function rounds(page: Page, who: Host[], ok: () => Promise<boolean>) {
  await expect
    .poll(
      async () => {
        for (const h of [...who, ...who]) await syncNow(page, h);
        return ok();
      },
      { timeout: 60_000, intervals: [500, 1000, 2000] },
    )
    .toBe(true);
}
async function contact(page: Page, h: Host, name: string) {
  return (await rpc<{ nodes: Node[] }>(page, h, "tree.children", { tree: "contacts" })).nodes.find((n) => n.label.startsWith(name))!.key;
}
const EDITOR = { duty: "Editor", kind: "*", create: true, edit: true, move: true, delete: false, stamp: false, propose: true, acts: "" };

let book = "";
let members = "";

test("set up: Ann's manual shared with Bo and Cy as editors; both joined from the invitation", async ({ page }) => {
  for (const [h, name] of [[a, "Ann"], [b, "Bo"], [c, "Cy"]] as const) {
    await openKernel(page, h);
    await rpc(page, h, "app.identityCreate", { name });
    await rpc(page, h, "plugin.grantFolder", { plugin: F, path: shared });
    const mb = await make(page, h, `${F}:mailbox`, null, { name: "Office", "body.folder": shared });
    await rpc(page, h, "post.setup", { id: mb });
    await make(page, h, `${I}:inbox`, null, { name: "Letters received" });
  }
  for (const h of [a, b, c]) {
    await openKernel(page, h);
    const id = await mailbox(page, h);
    for (const card of await rpc<{ fingerprint: string }[]>(page, h, "post.cards", { id })) await rpc(page, h, "post.addCard", { id, fingerprint: card.fingerprint, checked: true });
  }
  await openKernel(page, a);
  book = await make(page, a, `${B}:book`, null, { name: "Team manual" });
  await make(page, a, `${B}:page`, book, { name: "Opening hours", "body.text": "We open at nine." });
  members = await make(page, a, `${B}:members`, book, { name: "Members" });
  const people = [{ person: await contact(page, a, "Bo"), duty: "Editor" }, { person: await contact(page, a, "Cy"), duty: "Editor" }];
  await rpc(page, a, "page.save", { target: `resource:${members}`, changes: { "body.people": people, "body.duties": [EDITOR], "body.place": await mailbox(page, a) } });
  await rpc(page, a, "page.event", { target: `resource:${members}`, event: "apply" });
  await rpc(page, a, "page.event", { target: `resource:${members}`, event: "invite" });
  await look(page, a);
  for (const h of [b, c]) {
    await expect
      .poll(
        async () => {
          await look(page, a);
          await look(page, h);
          const top = await find(page, h, "Letters received");
          return top ? (await find(page, h, "Members", top.key))?.key ?? "" : "";
        },
        { timeout: 60_000, intervals: [500, 1000, 2000] },
      )
      .not.toBe("");
    const top = (await find(page, h, "Letters received"))!.key;
    const copy = (await find(page, h, "Members", top))!.key;
    await rpc(page, h, "page.event", { target: `resource:${copy}`, event: "join", context: { params: { place: await mailbox(page, h) } } });
  }
  await rounds(page, [a, b, c], async () => (await find(page, b, "Team manual")) !== undefined && (await find(page, c, "Team manual")) !== undefined);
});

test("Bo writes a page while away; Ann takes him off the members page — the page says what that means — and applies", async ({ page }) => {
  await openKernel(page, b);
  await make(page, b, `${B}:page`, book, { name: "Bo's notes", "body.text": "Written after the handover." });

  await openKernel(page, a);
  const cy = await contact(page, a, "Cy");
  await rpc(page, a, "page.save", { target: `resource:${members}`, changes: { "body.people": [{ person: cy, duty: "Editor" }] } });
  await page.reload();
  await open(page, "Members");
  await expect(page.getByText("Applying removes 1 people.")).toBeVisible({ timeout: 15_000 });
  await expect(page.getByText("What they write from now on does not count; it becomes changes waiting for review.")).toBeVisible();
  await shot(page, "1-plan");
  await press(page, "Apply");
  await expect(page.getByText(/Applied: version 2 of the list/).first()).toBeVisible({ timeout: 15_000 });
  await syncNow(page, a);
});

test("Bo comes back: his page counts nowhere — on Ann's and Cy's copies it waits for review", async ({ page }) => {
  await openKernel(page, a);
  await rounds(page, [b, a, c], async () => (await rpc<{ pending: number }>(page, a, "proposal.count", {})).pending >= 1 && (await rpc<{ pending: number }>(page, c, "proposal.count", {})).pending >= 1);
  for (const h of [a, c]) expect(await labels(page, h, book)).toEqual(["Contents", "Cover", "Members", "Opening hours"]);
  await page.reload();
  await page.getByRole("navigation", { name: "Views" }).getByRole("button", { name: /^Proposals to review/ }).click();
  await page.getByRole("tree", { name: "Proposals to review" }).getByRole("treeitem", { name: "Team manual" }).click();
  await expect(page.getByText(/Written by Bo after leaving the book; not in force unless accepted/)).toBeVisible({ timeout: 15_000 });
  await expect(page.getByText("Bo's notes").first()).toBeVisible();
  await shot(page, "2-waiting");
});

test("the book key changed: what Ann writes now reaches Cy and not Bo", async ({ page }) => {
  await openKernel(page, a);
  await make(page, a, `${B}:page`, book, { name: "After the handover", "body.text": "New rota." });
  await rounds(page, [a, b, c], async () => (await labels(page, c, book)).includes("After the handover"));
  for (let i = 0; i < 3; i++) for (const h of [a, b]) await syncNow(page, h);
  expect(await labels(page, b, book)).not.toContain("After the handover");
});

test("Cy leaves the book himself from his copy of the members page: it is gone from his shelf", async ({ page }) => {
  await openKernel(page, c);
  // The book's members page (the invitation's copy is under “Letters received”).
  const mine = (await find(page, c, "Members", book))!.key;
  await page.getByRole("button", { name: "Expand all" }).first().click();
  await ui.nodeKey(page, mine).click();
  await expect(page.getByRole("heading", { level: 1, name: "Members" })).toBeVisible({ timeout: 15_000 });
  await press(page, "Leave the shared book");
  await expect(page.getByText(/You left the shared book/).first()).toBeVisible({ timeout: 15_000 });
  await shot(page, "3-left");
  await expect.poll(async () => (await find(page, c, "Team manual")) === undefined, { timeout: 15_000 }).toBe(true);
});
