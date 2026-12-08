/**
 * Stage 6.5 — chapter 12's “done” (docs/blueprint/stages/6-5-matching.md §16), against the REAL kernel and the real
 * release, inbox, matching and survey plugins, three workspaces (three devhosts): Ann makes a survey from New, attaches
 * it with a call slip to a letter and sends it into her release place; Bo picks pushes by tags, Cy by place; both
 * subscribe and check. Bo's push is taken into his inbox, Cy's waits under “not matched”. Bo fills the survey in, hands it
 * in and answers once signed and once anonymously (the anonymous one waits its hours: Bo's clock is moved); Ann's results
 * book appears by itself and its tally counts one signed and one anonymous answer.
 * Screenshots (not checked in): test-results/screenshots/s65-call-*.png.
 */
import { existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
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
let c: Host;
let base: string;
let shared: string;
let rel: string;
let clock: string;

test.beforeAll(async () => {
  test.skip(!existsSync(DEVHOST), `onedesk-devhost not built at ${DEVHOST}`);
  base = realpathSync(mkdtempSync(path.join(tmpdir(), "od-s65c-")));
  clock = path.join(base, "clock-b");
  writeFileSync(clock, "0");
  [a, b, c] = (await Promise.all([
    startHost(path.join(base, "a")),
    startHost(path.join(base, "b"), { ONEDESK_TEST_HOOKS: "1", ONEDESK_TEST_CLOCK_FILE: clock }),
    startHost(path.join(base, "c")),
  ])) as [Host, Host, Host];
  shared = path.join(base, "shared");
  rel = path.join(base, "rel");
  for (const d of [shared, rel]) mkdirSync(d, { recursive: true });
});
test.afterAll(async () => {
  for (const h of [a, b, c]) if (h) await stopHost(h);
  if (base) rmSync(base, { recursive: true, force: true });
});

const F = "org.onedesk.box.folder";
const I = "org.onedesk.inbox";
const D = "org.onedesk.distribution";
const M = "org.onedesk.match";
const S = "org.onedesk.survey";
type Node = { key: string; label: string };
type Res = { id: string; kind: string; name: string; parentId: string | null; body: Record<string, any> };
const shot = (page: Page, name: string) => page.screenshot({ path: path.join(OUT, `s65-call-${name}.png`) });
const bar = (page: Page) => page.locator(".od-titlebar__actions");
async function make(page: Page, h: Host, kind: string, parent: string | null, changes: Record<string, unknown>): Promise<string> {
  const target = parent ? `new:${kind}?parent=${parent}` : `new:${kind}`;
  return (await rpc<{ page: { resourceId: string } }>(page, h, "page.save", { target, changes })).page.resourceId;
}
const save = (page: Page, h: Host, id: string, changes: Record<string, unknown>) => rpc(page, h, "page.save", { target: `resource:${id}`, changes });
const get = (page: Page, h: Host, id: string) => rpc<Res>(page, h, "resource.get", { id });
type Run = { status: string; output?: { text?: string }; error?: { code: string; reason?: string } };
async function runOn(page: Page, h: Host, action: string, id: string): Promise<Run> {
  const run = await rpc<string>(page, h, "run.start", { action, resourceId: id, target: `resource:${id}`, tabId: "t", input: {}, params: {} });
  await expect.poll(async () => (await rpc<Run>(page, h, "run.get", { id: run })).status, { timeout: 60_000 }).not.toBe("running");
  return rpc<Run>(page, h, "run.get", { id: run });
}
const event = (page: Page, h: Host, id: string, name: string, context: Record<string, unknown> = {}) =>
  rpc<{ message?: unknown }>(page, h, "page.event", { target: `resource:${id}`, event: name, context: { locale: "en-US", params: {}, ...context } });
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
/** Every resource of a kind (any depth), through the tree. */
async function all(page: Page, h: Host, kind: string): Promise<Res[]> {
  const out: Res[] = [];
  const walk = async (parent: string | null) => {
    for (const n of (await rpc<{ nodes: Node[] }>(page, h, "tree.children", { tree: "resources", parent })).nodes) {
      const r = await get(page, h, n.key);
      if (r.kind === kind) out.push(r);
      await walk(n.key);
    }
  };
  await walk(null);
  return out;
}

let listing = "";
const inboxOf: Record<string, string> = {};
const subOf: Record<string, string> = {};

test("set up: three people, one mailbox for answers, all know each other; Ann has a release place", async ({ page }) => {
  const people: Array<[Host, string]> = [[a, "Ann"], [b, "Bo"], [c, "Cy"]];
  for (const [h, name] of people) {
    await openKernel(page, h);
    await rpc(page, h, "app.identityCreate", { name });
    await rpc(page, h, "plugin.grantFolder", { plugin: F, path: shared });
    const mb = await make(page, h, `${F}:mailbox`, null, { name: "Office", "body.folder": shared });
    await rpc(page, h, "post.setup", { id: mb });
  }
  for (const [h] of people) {
    await openKernel(page, h);
    const id = await mailbox(page, h);
    for (const card of await rpc<{ fingerprint: string }[]>(page, h, "post.cards", { id })) await rpc(page, h, "post.addCard", { id, fingerprint: card.fingerprint, checked: true });
  }
  // Ann's release place: a folder both the release plugin and the inbox may write (the inbox puts the letter there).
  await openKernel(page, a);
  for (const p of [D, I]) await rpc(page, a, "plugin.grantFolder", { plugin: p, path: rel });
  listing = await make(page, a, `${D}:listing`, null, { name: "Ann's releases", "body.folder": rel, "body.title": "Ann's releases" });
  expect((await runOn(page, a, `${D}:generate`, listing)).status).toBe("success");
});

test("Bo picks pushes by tags, Cy by place; both subscribe to Ann's release place", async ({ page }) => {
  for (const [h, name, kind, changes] of [
    [b, "Bo", "tags", { name: "Parking matters", "body.want": [{ word: "parking" }] }],
    [c, "Cy", "places", { name: "Where I live", "body.places": [{ place: "Osaka" }] }],
  ] as Array<[Host, string, string, Record<string, unknown>]>) {
    await openKernel(page, h);
    const strategy = await make(page, h, `${M}:${kind}`, null, changes);
    inboxOf[name] = await make(page, h, `${I}:inbox`, null, { name: "Letters received", "body.strategy": strategy });
    await rpc(page, h, "plugin.grantFolder", { plugin: D, path: rel });
    subOf[name] = await make(page, h, `${D}:subscription`, null, { name: "Ann", "body.address": rel });
    await runOn(page, h, `${D}:check`, subOf[name]!);
    expect((await get(page, h, subOf[name]!)).body.pending).toMatchObject({ name: "Ann" });
    await event(page, h, subOf[name]!, "trust");
    expect((await runOn(page, h, `${D}:check`, subOf[name]!)).status).toBe("success");
  }
});

test("Ann makes a survey from New and sends it with a call slip into her release place", async ({ page }) => {
  await openKernel(page, a);
  await page.getByRole("button", { name: "New", exact: true }).first().click();
  await page.getByRole("menuitem", { name: "Survey", exact: true }).click();
  const info = page.getByRole("complementary", { name: "Info" });
  await info.getByRole("textbox", { name: "Name" }).fill("Parking survey");
  await page.keyboard.press("ControlOrMeta+s");
  await expect(page.getByRole("heading", { level: 1, name: "Parking survey" })).toBeVisible();
  const form = (await all(page, a, `${S}:form`))[0]!.id;
  await save(page, a, form, { "body.intro": "Two questions about the car park.", "body.questions": [{ q: "Where do you park?", type: "short", required: true }, { q: "How full is it?", type: "score", options: "5" }] });

  const slip = await make(page, a, `${I}:call`, null, { name: "Parking call", "body.text": "About parking at the Tokyo office", "body.tags": [{ tag: "parking" }], "body.places": [{ place: "Tokyo" }], "body.signed": true, "body.anonymous": true });
  const outbox = await make(page, a, `${I}:outbox`, null, { name: "Letters sent" });
  const sent = await make(page, a, `${I}:sent`, outbox, { name: "Parking", "body.subject": "Parking", "body.pages": [{ page: form, task: "fill" }, { page: slip }], "body.via": `listing:${listing}` });
  await page.reload();
  await open(page, "Parking");
  await expect(page.getByRole("combobox", { name: "Send through" })).toContainText("Ann's releases");
  await shot(page, "letter");
  const r = await runOn(page, a, `${I}:send`, sent);
  expect(r.status, JSON.stringify(r)).toBe("success");
  expect(r.output?.text).toMatch(/Ann's releases/);
});

test("Bo's check takes the push into his inbox; Cy's leaves it under “not matched”", async ({ page }) => {
  for (const [h, name] of [[b, "Bo"], [c, "Cy"]] as Array<[Host, string]>) {
    await openKernel(page, h);
    expect((await runOn(page, h, `${D}:check`, subOf[name]!)).status).toBe("success");
  }
  await openKernel(page, b);
  const bo = Object.values((await get(page, b, subOf.Bo!)).body.calls as Record<string, { state: string }>);
  expect(bo.map((x) => x.state)).toEqual(["taken"]);
  await openKernel(page, c);
  const cy = Object.values((await get(page, c, subOf.Cy!)).body.calls as Record<string, { state: string; result?: string }>);
  expect(cy).toMatchObject([{ state: "unmatched", result: "no" }]);
  await page.reload();
  await open(page, "Ann");
  await expect(page.getByText(/Calls: 1, taken 0, not matched 1/).first()).toBeVisible({ timeout: 15_000 });
  await shot(page, "cy-not-matched");
  expect(await all(page, c, `${I}:letter`)).toHaveLength(0);
});

test("Bo fills the survey in, hands it in, and answers signed, then anonymously", async ({ page }) => {
  await openKernel(page, b);
  const letter = (await all(page, b, `${I}:letter`))[0]!;
  expect(letter.parentId).toBe(inboxOf.Bo);
  await page.reload();
  await open(page, "Parking survey");
  await press(page, "Fill in");
  await page.getByRole("textbox", { name: "Where do you park?" }).fill("Basement, level 2");
  await press(page, "Hand in");
  await expect(page.getByText(/Handed in/i).first()).toBeVisible({ timeout: 15_000 });
  await shot(page, "bo-response");

  // Signed: the letter's “Reply…”.
  const signed = await runOn(page, b, `${I}:reply`, letter.id);
  expect(signed.status, JSON.stringify(signed)).toBe("success");
  // Anonymous, the second way the call allows: it waits one to twenty-four hours; Bo's clock is moved past that.
  await save(page, b, letter.id, { "body.replyAs": "anonymous" });
  const anon = await runOn(page, b, `${I}:reply`, letter.id);
  expect(anon.status, JSON.stringify(anon)).toBe("success");
  writeFileSync(clock, String(25 * 3600 * 1000));
  await look(page, b);
});

test("Ann's results book appears by itself; its tally counts one signed and one anonymous answer", async ({ page }) => {
  await expect
    .poll(
      async () => {
        await openKernel(page, b);
        await look(page, b);
        await openKernel(page, a);
        await look(page, a);
        return (await all(page, a, `${S}:response`)).length;
      },
      { timeout: 90_000, intervals: [500, 1000, 2000] },
    )
    .toBe(2);
  const book = (await all(page, a, `${S}:results`))[0]!;
  expect(book.name).toBe("Parking survey: results");
  await page.reload();
  await open(page, "Tally");
  await expect(page.getByText(/2 came back, 2 counted; 1 signed, 1 anonymous/).first()).toBeVisible({ timeout: 15_000 });
  await shot(page, "tally");
});
