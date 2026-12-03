/**
 * Stage 6 §6.3–§6.5 (D572) against the REAL kernel, the folder plugin's mailbox and the letters plugin, two workspaces
 * (two devhosts) sharing one folder — a cloud drive's shared folder stands in: each makes a mailbox from "new" in
 * Settings → Workspace and starts using it (its card goes in); each sees the other's card there and adds it after
 * comparing the fingerprint; the teacher sends homework through the mailbox; the student's computer takes it by
 * itself, the student replies through the mailbox; the teacher's letter shows the answer. Nothing readable in the folder.
 * Screenshots (not checked in): test-results/screenshots/mailbox-*.png.
 */
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { DEVHOST, OUT, openKernel, rpc, startHost, stopHost, type Host } from "./kernel-host";

test.use({ viewport: { width: 1440, height: 900 }, locale: "en-US" });
test.describe.configure({ mode: "serial" });
test.setTimeout(180_000);
test.use({ actionTimeout: 20_000 });

let a: Host;
let b: Host;
let base: string;
let shared: string;
/** The student among the teacher's contacts. */
let li = "";

test.beforeAll(async () => {
  test.skip(!existsSync(DEVHOST), `onedesk-devhost not built at ${DEVHOST}`);
  base = realpathSync(mkdtempSync(path.join(tmpdir(), "od-mailbox-")));
  a = await startHost(path.join(base, "a"));
  b = await startHost(path.join(base, "b"));
  shared = path.join(base, "Nutstore", "Zhang and Li");
  mkdirSync(shared, { recursive: true });
});
test.afterAll(async () => {
  if (a) await stopHost(a);
  if (b) await stopHost(b);
  if (base) rmSync(base, { recursive: true, force: true });
});

const F = "org.onedesk.box.folder";
const I = "org.onedesk.inbox";
const X = "org.onedesk.exercise";
type Node = { key: string; label: string };
type Mailbox = { id: string; receiveOn?: string; receivesHere: boolean; lastAt?: number };
const shot = (page: Page, name: string) => page.screenshot({ path: path.join(OUT, `mailbox-${name}.png`) });
/** The stage 6 report's pictures, in the order of the design's §1 (not checked in). */
const s6 = (page: Page, name: string) => page.screenshot({ path: path.join(OUT, `s6-${name}.png`) });
const action = (page: Page, name: string) => page.locator(".od-titlebar__actions").getByRole("button", { name, exact: true });
async function make(page: Page, h: Host, kind: string, parent: string | null, changes: Record<string, unknown>): Promise<string> {
  const target = parent ? `new:${kind}?parent=${parent}` : `new:${kind}`;
  return (await rpc<{ page: { resourceId: string } }>(page, h, "page.save", { target, changes })).page.resourceId;
}
async function open(page: Page, name: string | RegExp) {
  await page.getByRole("button", { name: "Expand all" }).first().click();
  await page.getByRole("treeitem", { name, exact: typeof name === "string" }).first().click();
}
async function workspaceSettings(page: Page) {
  await page.getByRole("button", { name: "Settings" }).first().click();
  await page.getByRole("menuitem", { name: "Workspace", exact: true }).click();
  await expect(page.getByText("Mailboxes shared with other people", { exact: true })).toBeVisible({ timeout: 15_000 });
}
const mailboxes = async (page: Page, h: Host) => (await rpc<{ mailboxes: Mailbox[] }>(page, h, "post.status", {})).mailboxes;
/** Every file in the folder, below it. */
function filesIn(dir: string): string[] {
  const out: string[] = [];
  for (const n of readdirSync(dir)) {
    const p = path.join(dir, n);
    if (statSync(p).isDirectory()) out.push(...filesIn(p).map((x) => `${n}/${x}`));
    else if (!n.startsWith("._")) out.push(n);
  }
  return out.sort();
}

test("each makes a mailbox in the shared folder from “new”, starts using it and adds the other's card", async ({ page }) => {
  // The teacher, in the window.
  await openKernel(page, a);
  await rpc(page, a, "app.identityCreate", { name: "Teacher Zhang" });
  await page.reload();
  await workspaceSettings(page);
  await shot(page, "none");
  await page.getByRole("button", { name: "New Mailbox (folder)" }).click();
  await expect(page.getByRole("button", { name: "Choose a folder…" })).toBeVisible({ timeout: 15_000 });
  await rpc(page, a, "plugin.grantFolder", { plugin: F, path: shared });
  await page.getByLabel("Look for news every (seconds)").fill("45");
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.getByText("Not saved yet")).toHaveCount(0);
  await shot(page, "page");
  await workspaceSettings(page);
  await page.getByRole("button", { name: "Use this mailbox" }).click();
  await expect(page.getByText("Letters come to this computer")).toBeVisible({ timeout: 15_000 });
  await s6(page, "1-mailbox");
  expect(existsSync(path.join(shared, "post.json"))).toBe(true);
  expect(readdirSync(path.join(shared, "cards")).filter((n) => !n.startsWith("._"))).toHaveLength(1);

  // The student does the same on the other computer (here by calls).
  await openKernel(page, b);
  await rpc(page, b, "app.identityCreate", { name: "Li Ming" });
  await rpc(page, b, "plugin.grantFolder", { plugin: F, path: shared });
  const mb = await make(page, b, `${F}:mailbox`, null, { name: "Zhang and Li", "body.folder": shared });
  await rpc(page, b, "post.setup", { id: mb });
  await make(page, b, `${I}:inbox`, null, { name: "Letters received" });
  expect(readdirSync(path.join(shared, "cards")).filter((n) => !n.startsWith("._"))).toHaveLength(2);

  // The teacher sees the student's card, compares the fingerprint (by phone) and adds it.
  await openKernel(page, a);
  await workspaceSettings(page);
  await page.getByRole("button", { name: "People here" }).click();
  await expect(page.getByText("Li Ming", { exact: true })).toBeVisible({ timeout: 15_000 });
  await shot(page, "card");
  await s6(page, "2-card");
  await page.getByRole("button", { name: "It matches, add" }).click();
  await expect(page.getByText("No one new in this mailbox.")).toBeVisible({ timeout: 15_000 });
  const contacts = (await rpc<{ nodes: Node[] }>(page, a, "tree.children", { tree: "contacts" })).nodes;
  expect(contacts.map((n) => n.label)).toEqual(["Li Ming"]);
  li = contacts[0]!.key;

  // And the student adds the teacher's.
  await openKernel(page, b);
  const m = (await mailboxes(page, b))[0]!;
  const cards = await rpc<{ fingerprint: string; name: string }[]>(page, b, "post.cards", { id: m.id });
  expect(cards.map((c) => c.name)).toEqual(["Teacher Zhang"]);
  await rpc(page, b, "post.addCard", { id: m.id, fingerprint: cards[0]!.fingerprint, checked: true });
});

test("the teacher sends homework through the mailbox; the student's computer takes it; the reply comes back", async ({ page }) => {
  await openKernel(page, a);
  const quiz = await make(page, a, `${X}:test`, null, { name: "Unit 1 quiz", "body.timing": "submit" });
  await make(page, a, `${X}:question`, quiz, { name: "Times", "body.type": "fill", "body.stem": "7 × 8 = {{?}}", "body.answers": "56", "body.rule": "number" });
  const outbox = await make(page, a, `${I}:outbox`, null, { name: "Letters sent" });
  await make(page, a, `${I}:sent`, outbox, { name: "Homework 1", "body.subject": "Homework 1", "body.comment": "Please hand in by Friday.", "body.to": [{ who: li }], "body.pages": [{ page: quiz, task: "answer" }] });
  await page.reload();
  await open(page, "Homework 1");
  await expect(page.getByRole("combobox", { name: "Send through" })).toBeVisible({ timeout: 15_000 });
  await expect(page.getByText(/into the mailbox “Mailbox”/)).toBeVisible();
  await shot(page, "compose");
  await action(page, "Send…").click();
  await expect(page.getByText(/Answers: 0 of 1/).first()).toBeVisible({ timeout: 15_000 });
  // Put in the student's slot within a few seconds (a letter waiting is put in at the next tick).
  const slot = () => (existsSync(path.join(shared, "to")) ? filesIn(path.join(shared, "to")).filter((n) => n.endsWith(".odletter")) : []);
  await expect.poll(slot, { timeout: 30_000 }).toHaveLength(1);
  // Sealed: nothing of it readable in the shared folder.
  for (const f of filesIn(shared)) expect(readFileSync(path.join(shared, f)).includes("Please hand in by Friday"), f).toBe(false);

  // The student: “Look now” takes it into the register.
  await openKernel(page, b);
  await workspaceSettings(page);
  await page.getByRole("button", { name: "Look now" }).click();
  await expect(page.getByText(/Last looked/)).toBeVisible({ timeout: 15_000 });
  await shot(page, "student-settings");
  await page.reload();
  await open(page, "Homework 1");
  await expect(page.getByText(/What is asked of you/)).toBeVisible({ timeout: 15_000 });
  await expect(page.getByText(/Teacher Zhang/).first()).toBeVisible();
  await shot(page, "received");
  // The student's took names it; the teacher removes it at its next look.
  await expect.poll(() => filesIn(path.join(shared, "took")).length, { timeout: 15_000 }).toBe(1);
  await action(page, "Reply…").click();
  await expect(page.getByText(/The reply is in the mailbox “Zhang and Li”/).first()).toBeVisible({ timeout: 15_000 });

  // The teacher looks: the reply is taken, the homework shows who answered.
  await openKernel(page, a);
  const m = (await mailboxes(page, a))[0]!;
  // Taken when both have said so in `took/`.
  await expect.poll(async () => {
    await rpc(page, a, "post.now", { id: m.id });
    return filesIn(path.join(shared, "took")).length;
  }, { timeout: 30_000 }).toBe(2);
  await page.reload();
  await open(page, "Homework 1");
  await expect(page.getByText(/Answers: 1 of 1/).first()).toBeVisible({ timeout: 15_000 });
  await shot(page, "answered");
});
