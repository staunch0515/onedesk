/**
 * Stage 6 §11 (D581) against the REAL kernel and the real letters and document plugins, four workspaces (four
 * devhosts) sharing one mailbox: Ann writes a purchase request and a routing slip “Bo signs → Cy signs → Di reads”,
 * attaches both to a letter and sends it: it goes to Bo only. Each answer comes back to Ann and the letter goes on to the
 * next by itself; Cy sees what Bo said, with Bo's signature checked; at the end Ann's letter says all done and the
 * request lists both reviews. Then a second one, Bo → Cy: Bo disagrees, Ann's letter says it stopped and why, Cy never gets
 * it.
 * Screenshots (not checked in): test-results/screenshots/s6-9-*.png.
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
let c: Host;
let d: Host;
let base: string;
let shared: string;

test.beforeAll(async () => {
  test.skip(!existsSync(DEVHOST), `onedesk-devhost not built at ${DEVHOST}`);
  base = realpathSync(mkdtempSync(path.join(tmpdir(), "od-s6r-")));
  [a, b, c, d] = (await Promise.all(["a", "b", "c", "d"].map((n) => startHost(path.join(base, n))))) as [Host, Host, Host, Host];
  shared = path.join(base, "shared");
  mkdirSync(shared, { recursive: true });
});
test.afterAll(async () => {
  for (const h of [a, b, c, d]) if (h) await stopHost(h);
  if (base) rmSync(base, { recursive: true, force: true });
});

const F = "org.onedesk.box.folder";
const I = "org.onedesk.inbox";
const D = "org.onedesk.document";
type Node = { key: string; label: string };
const s6 = (page: Page, name: string) => page.screenshot({ path: path.join(OUT, `s6-9-${name}.png`) });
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
async function signer(page: Page, h: Host, name: string) {
  const env = (await rpc<{ nodes: Node[] }>(page, h, "tree.children", { tree: "env" })).nodes.find((n) => n.label === "core:env.default")!.key;
  await rpc(page, h, "params.set", { node: env, name: "Signer", value: name });
}
/** The letter for `h` arrives: the sender's computer passes it on when it looks, then `h` takes it. */
async function arrives(page: Page, from: Host, h: Host, subject: string) {
  await expect
    .poll(
      async () => {
        await openKernel(page, from);
        await look(page, from);
        await openKernel(page, h);
        await look(page, h);
        const top = (await rpc<{ nodes: Node[] }>(page, h, "tree.children", { tree: "resources" })).nodes.find((n) => n.label === "Letters received");
        if (!top) return 0;
        return (await rpc<{ nodes: Node[] }>(page, h, "tree.children", { tree: "resources", parent: top.key })).nodes.filter((n) => n.label === subject).length;
      },
      { timeout: 60_000, intervals: [500, 1000, 2000] },
    )
    .toBe(1);
}
/** Reviewing the request in the letter (Agree or Disagree, an opinion), then replying. */
async function review(page: Page, opinion: string, how: "Agree" | "Disagree" = "Agree", request = "Purchase request") {
  await open(page, request);
  await page.getByRole("combobox", { name: "Decision" }).click();
  await page.getByRole("option", { name: how, exact: true }).click();
  await page.getByRole("textbox", { name: "Opinion" }).fill(opinion);
  await press(page, "Review");
  await expect(page.getByText(new RegExp(`Reviewed: ${how}`)).first()).toBeVisible({ timeout: 15_000 });
}

test("set up: four people, one mailbox, all know each other; the reviewers can sign", async ({ page }) => {
  const names: Array<[Host, string]> = [[a, "Ann"], [b, "Bo"], [c, "Cy"], [d, "Di"]];
  for (const [h, name] of names) {
    await openKernel(page, h);
    await rpc(page, h, "app.identityCreate", { name });
    await rpc(page, h, "plugin.grantFolder", { plugin: F, path: shared });
    const mb = await make(page, h, `${F}:mailbox`, null, { name: "Office", "body.folder": shared });
    await rpc(page, h, "post.setup", { id: mb });
    await signer(page, h, name);
    if (h !== a) await make(page, h, `${I}:inbox`, null, { name: "Letters received" });
  }
  for (const [h] of names) {
    await openKernel(page, h);
    const id = await mailbox(page, h);
    for (const card of await rpc<{ fingerprint: string }[]>(page, h, "post.cards", { id })) await rpc(page, h, "post.addCard", { id, fingerprint: card.fingerprint, checked: true });
  }
});

test("Ann attaches the request and a routing slip (Bo signs, Cy signs, Di reads) to a letter and sends it: to Bo only", async ({ page }) => {
  await openKernel(page, a);
  const tpl = await make(page, a, `${D}:template`, null, { name: "Purchase template", "body.text": "Please buy {{?What | text}}" });
  const doc = await make(page, a, `${D}:document`, null, { name: "Purchase request", "body.template": tpl, "body.v.What": "twelve chairs" });
  const outbox = await make(page, a, `${I}:outbox`, null, { name: "Letters sent" });
  await make(page, a, `${I}:sent`, outbox, { name: "Chairs sign-off", "body.subject": "Chairs sign-off", "body.pages": [{ page: doc, task: "sign" }] });
  await page.reload();

  // The slip, from “New”: who, in order.
  await page.getByRole("button", { name: "New", exact: true }).first().click();
  await page.getByRole("menuitem", { name: "Routing slip", exact: true }).click();
  await page.getByRole("complementary", { name: "Info" }).getByRole("textbox", { name: "Name" }).fill("Chairs routing");
  for (const who of ["Bo", "Cy", "Di"]) {
    await page.getByRole("button", { name: "Add a line" }).click();
    await page.getByRole("combobox", { name: "Who" }).last().click();
    await page.getByRole("option", { name: who }).first().click();
  }
  await page.keyboard.press("ControlOrMeta+s");
  await expect(page.getByText(/Attach this slip to a letter/)).toBeVisible({ timeout: 15_000 });

  // Attached to the letter, beside the request.
  await open(page, "Chairs sign-off");
  await page.getByRole("button", { name: "Add a line" }).last().click();
  await page.getByRole("combobox", { name: "Page" }).last().click();
  await page.getByRole("option", { name: "Chairs routing" }).first().click();
  await page.keyboard.press("ControlOrMeta+s");
  await expect(page.getByText("To: the people on “Chairs routing”, in its order.")).toBeVisible({ timeout: 15_000 });

  // Now the slip offers what the request can be asked: Bo and Cy sign, Di reads.
  await open(page, "Chairs routing");
  const asked = page.getByRole("combobox", { name: "Asked" });
  for (const [i, task] of [[0, "Review and sign"], [1, "Review and sign"], [2, "Read"]] as const) {
    await asked.nth(i).click();
    await page.getByRole("option", { name: task, exact: true }).click();
  }
  await page.keyboard.press("ControlOrMeta+s");
  await expect(page.getByText(/“Send…” on the letter sends it to the first person/)).toBeVisible({ timeout: 15_000 });
  await s6(page, "1-slip");

  await open(page, "Chairs sign-off");
  await press(page, "Send…");
  await expect(page.getByText("With Bo now.")).toBeVisible({ timeout: 15_000 });
  await s6(page, "2-sent");
  await look(page, a);
});

test("Bo: step 1 of 3; reviews, agrees, replies; it goes on to Cy by itself, and Cy sees Bo's answer, signature valid", async ({ page }) => {
  await arrives(page, a, b, "Chairs sign-off");
  await page.reload();
  await open(page, "Chairs sign-off");
  await expect(page.getByText("Routing: step 1 of 3")).toBeVisible({ timeout: 15_000 });
  await review(page, "Fine by me");
  await open(page, "Chairs sign-off");
  await press(page, "Reply…");
  await expect(page.getByText(/The reply is in the mailbox/).first()).toBeVisible({ timeout: 15_000 });
  await look(page, b);

  // Ann takes Bo's answer; her computer sends it on to Cy (and to nobody else).
  await openKernel(page, a);
  await look(page, a);
  await arrives(page, a, c, "Chairs sign-off");
  await openKernel(page, d);
  await look(page, d);
  expect((await rpc<{ nodes: Node[] }>(page, d, "tree.children", { tree: "resources" })).nodes.filter((n) => n.label === "Letters received").length).toBe(1);

  await openKernel(page, c);
  await page.reload();
  await open(page, "Chairs sign-off");
  await expect(page.getByText("Routing: step 2 of 3")).toBeVisible({ timeout: 15_000 });
  await expect(page.getByRole("row", { name: /Bo .*Fine by me.*Valid/ })).toBeVisible();
  await s6(page, "3-step2");
  await review(page, "Agreed, within budget");
  await open(page, "Chairs sign-off");
  await press(page, "Reply…");
  await expect(page.getByText(/The reply is in the mailbox/).first()).toBeVisible({ timeout: 15_000 });
  await look(page, c);
});

test("Di reads it last; Ann's letter says all done, and the request lists both reviews with valid signatures", async ({ page }) => {
  await openKernel(page, a);
  await look(page, a);
  await arrives(page, a, d, "Chairs sign-off");
  await page.reload();
  await open(page, "Chairs sign-off");
  await expect(page.getByText("Routing: step 3 of 3")).toBeVisible({ timeout: 15_000 });
  await expect(page.getByRole("row", { name: /Cy .*Agreed, within budget.*Valid/ })).toBeVisible();
  await page.getByRole("checkbox", { name: "Read" }).or(page.getByRole("switch", { name: "Read" })).first().click();
  await press(page, "Reply…");
  await expect(page.getByText(/The reply is in the mailbox/).first()).toBeVisible({ timeout: 15_000 });
  await look(page, d);

  await openKernel(page, a);
  await expect
    .poll(
      async () => {
        await look(page, a);
        await page.reload();
        await open(page, "Chairs sign-off");
        return page.getByText("All done.").isVisible();
      },
      { timeout: 60_000, intervals: [500, 1000, 2000] },
    )
    .toBe(true);
  await s6(page, "4-all-done");
  // 7-0 §6 (D600): the letter as sent (once to each person in turn) and each reply as received are kept as signed;
  // checked again, still valid.
  const info = page.getByRole("complementary", { name: "Info" });
  await expect(info.getByText(/Letter as sent/)).toHaveCount(3, { timeout: 15_000 });
  await expect(info.getByText(/Reply as received/).first()).toBeVisible();
  await info.getByRole("button", { name: "Check" }).first().click();
  await expect(info.getByText("Signature valid").first()).toBeVisible({ timeout: 15_000 });
  await info.getByText("Originals").scrollIntoViewIfNeeded();
  await s6(page, "4b-originals");
  await open(page, "Purchase request");
  await expect(page.getByText(/Bo: Agree — Fine by me \(signature valid/)).toBeVisible({ timeout: 15_000 });
  await expect(page.getByText(/Cy: Agree — Agreed, within budget \(signature valid/)).toBeVisible();
  await s6(page, "5-reviews");
});

test("someone disagreeing stops it: Bo disagrees, Ann's letter says stopped and why, Cy never gets it (D581)", async ({ page }) => {
  await openKernel(page, a);
  const tpl = (await rpc<{ nodes: Node[] }>(page, a, "tree.children", { tree: "resources" })).nodes.find((n) => n.label === "Purchase template")!.key;
  const doc = await make(page, a, `${D}:document`, null, { name: "Desk request", "body.template": tpl, "body.v.What": "two desks" });
  const outbox = (await rpc<{ nodes: Node[] }>(page, a, "tree.children", { tree: "resources" })).nodes.find((n) => n.label === "Letters sent")!.key;
  await make(page, a, `${I}:sent`, outbox, { name: "Desks sign-off", "body.subject": "Desks sign-off", "body.pages": [{ page: doc, task: "sign" }] });
  await page.reload();

  // A slip Bo → Cy, both to sign; attached to the letter; sent.
  await page.getByRole("button", { name: "New", exact: true }).first().click();
  await page.getByRole("menuitem", { name: "Routing slip", exact: true }).click();
  await page.getByRole("complementary", { name: "Info" }).getByRole("textbox", { name: "Name" }).fill("Desks routing");
  for (const who of ["Bo", "Cy"]) {
    await page.getByRole("button", { name: "Add a line" }).click();
    await page.getByRole("combobox", { name: "Who" }).last().click();
    await page.getByRole("option", { name: who }).first().click();
  }
  await page.keyboard.press("ControlOrMeta+s");
  await expect(page.getByText(/Attach this slip to a letter/)).toBeVisible({ timeout: 15_000 });
  await open(page, "Desks sign-off");
  await page.getByRole("button", { name: "Add a line" }).last().click();
  await page.getByRole("combobox", { name: "Page" }).last().click();
  await page.getByRole("option", { name: "Desks routing" }).first().click();
  await page.keyboard.press("ControlOrMeta+s");
  await expect(page.getByText("To: the people on “Desks routing”, in its order.")).toBeVisible({ timeout: 15_000 });
  await open(page, "Desks routing");
  const asked = page.getByRole("combobox", { name: "Asked" });
  for (const i of [0, 1]) {
    await asked.nth(i).click();
    await page.getByRole("option", { name: "Review and sign", exact: true }).click();
  }
  await page.keyboard.press("ControlOrMeta+s");
  await expect(page.getByText(/“Send…” on the letter sends it to the first person/)).toBeVisible({ timeout: 15_000 });
  await open(page, "Desks sign-off");
  await press(page, "Send…");
  await expect(page.getByText("With Bo now.")).toBeVisible({ timeout: 15_000 });
  await look(page, a);

  // Bo disagrees and replies.
  await arrives(page, a, b, "Desks sign-off");
  await page.reload();
  await open(page, "Desks sign-off");
  await expect(page.getByText("Routing: step 1 of 2")).toBeVisible({ timeout: 15_000 });
  await review(page, "Too expensive", "Disagree", "Desk request");
  await open(page, "Desks sign-off");
  await press(page, "Reply…");
  await expect(page.getByText(/The reply is in the mailbox/).first()).toBeVisible({ timeout: 15_000 });
  await look(page, b);

  // Ann takes the answer: the letter says it stopped and why; it does not go on.
  await openKernel(page, a);
  await expect
    .poll(
      async () => {
        await look(page, a);
        await page.reload();
        await open(page, "Desks sign-off");
        return page.getByText("Stopped: Bo disagreed — Too expensive").first().isVisible();
      },
      { timeout: 60_000, intervals: [500, 1000, 2000] },
    )
    .toBe(true);
  await s6(page, "6-stopped");
  // Cy looks twice and gets nothing new: only the earlier letter is there.
  for (let i = 0; i < 2; i++) {
    await openKernel(page, a);
    await look(page, a);
    await openKernel(page, c);
    await look(page, c);
  }
  const top = (await rpc<{ nodes: Node[] }>(page, c, "tree.children", { tree: "resources" })).nodes.find((n) => n.label === "Letters received")!.key;
  const got = (await rpc<{ nodes: Node[] }>(page, c, "tree.children", { tree: "resources", parent: top })).nodes.map((n) => n.label);
  expect(got).toEqual(["Chairs sign-off"]);
});
