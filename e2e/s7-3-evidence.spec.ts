/**
 * Stage 7 step 3 (docs/blueprint/stages/7-0-signature-agility.md §7, D620–D625) against the REAL kernel and the real
 * inbox and evidence plugins, two workspaces (two devhosts; the second only for the recipient's card): the teacher sends
 * a signed letter, so its original is kept; makes an evidence register (rules: everything, every day), gives it an
 * environment and saves: it says when the next volume is made. “Make a volume now” puts the letter (and this computer's
 * account pages) into a volume this computer signs; the volume's page says by when each item is proven; one item is
 * exported with its proof (two files). In the letter's Info panel, “Check” on the original says it is valid but, signed
 * only by this computer, not yet proven (D771).
 * Screenshots (not checked in): test-results/screenshots/s7-3-*.png.
 */
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync } from "node:fs";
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
let outA: string;
let proofs: string;

test.beforeAll(async () => {
  test.skip(!existsSync(DEVHOST), `onedesk-devhost not built at ${DEVHOST}`);
  base = realpathSync(mkdtempSync(path.join(tmpdir(), "od-s73-")));
  a = await startHost(path.join(base, "a"));
  b = await startHost(path.join(base, "b"));
  outA = path.join(base, "outA");
  proofs = path.join(base, "proofs");
  mkdirSync(outA, { recursive: true });
  mkdirSync(proofs, { recursive: true });
});
test.afterAll(async () => {
  if (a) await stopHost(a);
  if (b) await stopHost(b);
  if (base) rmSync(base, { recursive: true, force: true });
});

const I = "org.onedesk.inbox";
const X = "org.onedesk.exercise";
const E = "org.onedesk.evidence";
const shot = (page: Page, name: string) => page.screenshot({ path: path.join(OUT, `s7-3-${name}.png`) });
const info = (page: Page) => page.getByRole("complementary", { name: "Info" });
async function make(page: Page, h: Host, kind: string, parent: string | null, changes: Record<string, unknown>): Promise<string> {
  const target = parent ? `new:${kind}?parent=${parent}` : `new:${kind}`;
  return (await rpc<{ page: { resourceId: string } }>(page, h, "page.save", { target, changes })).page.resourceId;
}
async function open(page: Page, name: string | RegExp) {
  await page.getByRole("button", { name: "Expand all" }).first().click();
  await page.getByRole("treeitem", { name, exact: typeof name === "string" }).first().click();
  await expect(page.getByRole("heading", { level: 1, name })).toBeVisible({ timeout: 15_000 });
}

test("the teacher sends a signed letter: its original is kept", async ({ page }) => {
  await openKernel(page, b);
  await rpc(page, b, "app.identityCreate", { name: "Li Ming" });
  await rpc(page, b, "app.identityExportCard", { path: path.join(base, "li.odid") });

  await openKernel(page, a);
  await rpc(page, a, "app.identityCreate", { name: "Teacher Zhang" });
  await rpc(page, a, "plugin.grantFolder", { plugin: I, path: outA });
  await rpc(page, a, "plugin.grantFolder", { plugin: E, path: proofs });
  const toB = (await rpc<{ id: string }>(page, a, "contact.importCard", { path: path.join(base, "li.odid") })).id;
  await rpc(page, a, "contact.setChecked", { id: toB, checked: true });
  const quiz = await make(page, a, `${X}:test`, null, { name: "Unit 2 quiz", "body.timing": "submit" });
  await make(page, a, `${X}:question`, quiz, { name: "Times", "body.type": "fill", "body.stem": "6 × 7 = {{?}}", "body.answers": "42", "body.rule": "number" });
  const outbox = await make(page, a, `${I}:outbox`, null, { name: "Letters sent" });
  await make(page, a, `${I}:sent`, outbox, { name: "Homework 2", "body.subject": "Homework 2", "body.to": [{ who: toB }], "body.pages": [{ page: quiz, task: "answer" }] });
  await page.reload();
  await open(page, "Homework 2");
  await page.locator(".od-titlebar__actions").getByRole("button", { name: "Send…", exact: true }).click();
  await expect.poll(() => readdirSync(outA).filter((f) => f.endsWith(".odletter")), { timeout: 30_000 }).toEqual(["Homework 2.odletter"]);
  await expect(info(page).getByText(/Letter as sent/)).toBeVisible({ timeout: 15_000 });
});

test("the evidence register: rules, environment, when the next volume is made", async ({ page }) => {
  await openKernel(page, a);
  await page.getByRole("button", { name: "New", exact: true }).first().click();
  await page.getByRole("menuitem", { name: "Evidence register", exact: true }).click();
  await info(page).getByRole("textbox", { name: "Name" }).fill("Evidence");
  await page.keyboard.press("ControlOrMeta+s");
  await expect(page.getByText(/Choose an environment for this register/)).toBeVisible({ timeout: 15_000 });
  await info(page).getByRole("combobox", { name: "Default environment" }).click();
  await page.getByRole("option", { name: /Default/ }).first().click();
  await page.keyboard.press("ControlOrMeta+s");
  await expect(page.getByText(/Next volume: \d{4}-\d\d-\d\d 09:00, on this computer\./)).toBeVisible({ timeout: 15_000 });
  await expect(page.getByText(/Not in any volume yet: [1-9]/)).toBeVisible();
  await shot(page, "1-register");
  // No witnesses besides this computer here: the test never reaches the real time-stamp services or the registry (s7-4
  // has the witnesses, with local stand-ins).
  const reg = (await rpc<{ nodes: { key: string; label: string }[] }>(page, a, "tree.children", { tree: "resources" })).nodes.find((n) => n.label === "Evidence")!.key;
  await rpc(page, a, "page.save", { target: `resource:${reg}`, changes: { "body.witnesses": [] } });
});

test("make a volume now: the letter goes in, this computer signs it, its page says by when", async ({ page }) => {
  await openKernel(page, a);
  await open(page, "Evidence");
  await page.locator(".od-titlebar__actions").getByRole("button", { name: "Make a volume now", exact: true }).click();
  await expect(page.getByText(/Made 1 volume of \d+ items\./).first()).toBeVisible({ timeout: 15_000 });
  await expect(page.getByText("Not in any volume yet: 0.")).toBeVisible({ timeout: 15_000 });
  const row = page.getByRole("table", { name: "volumes" }).getByRole("row").nth(1);
  await expect(row).toBeVisible();
  await shot(page, "2-volumes");

  await row.dblclick();
  await expect(page.getByText(/items, signed by your own computer on \d{4}-\d\d-\d\d \d\d:\d\d;/)).toBeVisible({ timeout: 15_000 });
  await expect(page.getByRole("row", { name: /Letter sent/ })).toBeVisible();
  await expect(page.getByRole("row", { name: /Account page/ }).first()).toBeVisible();
  await expect(page.getByText(/\(this person\)/)).toBeVisible();
  await shot(page, "3-volume");

  // One item, exported with its proof: the original and its .odproof, next to each other.
  await page.getByRole("row", { name: /Letter sent/ }).getByRole("button", { name: "Export with its proof" }).click();
  await expect(page.getByText(/Written: .*\.odproof/).first()).toBeVisible({ timeout: 15_000 });
  const files = readdirSync(proofs).filter((f) => !f.startsWith("._")).sort();
  expect(files.some((f) => f.endsWith(".odletter"))).toBe(true);
  expect(files.some((f) => f.endsWith(".odproof"))).toBe(true);
  const proof = JSON.parse(readFileSync(path.join(proofs, files.find((f) => f.endsWith(".odproof"))!), "utf8"));
  expect(proof.format).toBe(1);
  expect(proof.leaves.length).toBe(1);
  expect(Array.isArray(proof.path)).toBe(true);
  expect(proof.witnesses[0].kind).toBe("sig");
});

test("the letter's original, checked again: in a volume only this computer signed, it has no proof yet", async ({ page }) => {
  await openKernel(page, a);
  await open(page, "Homework 2");
  // The letter as sent and the stamp put on it when sending: both in the volume, both still valid; but this person's
  // own computer proves no time to anyone else (7-0 §8.3, D771), so neither says “Proven to exist …”. A witness besides
  // them gives it: s7-5 (the registry) shows that.
  await info(page).getByRole("button", { name: "Check" }).first().click();
  await expect(info(page).getByText(/Letter as sent/)).toBeVisible({ timeout: 15_000 });
  await info(page).getByRole("button", { name: "Check" }).first().click();
  await expect(info(page).getByText("Signature valid").first()).toBeVisible({ timeout: 15_000 });
  await expect(info(page).getByText(/Proven to exist no later than/)).toHaveCount(0);
  await info(page).getByText(/Letter as sent/).scrollIntoViewIfNeeded();
  await shot(page, "4-original-own-only");
});
