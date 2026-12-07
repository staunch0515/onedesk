/**
 * Stage 7 step 5 (docs/blueprint/stages/7-5-key-rotation.md, D660, D661) against the REAL kernel and the real inbox and
 * evidence plugins, two workspaces (the second only for the recipient's card): the “Signature methods” page lists each
 * lock and whether it is in use; the evidence register has “Renew before a lock retires (days)”. Two signed letters go
 * out; only the first is put into a volume, which a local registry postmarks at the register's next alarm (the clock is
 * moved a quarter of an hour; this computer's own signature proves no time to anyone else, D771). Then the first generation is retired (here by the kernel method the page's switch uses,
 * from now). D800 (7-5 item 4): the registry postmarked with that same lock, so its time no longer proves anything by
 * itself either — both letters say “Cannot be confirmed”. (A proof renewed before
 * that day by a witness of a lock still in use keeps a letter counting: the kernel test
 * `after_its_lock_is_retired_a_signature_counts_only_with_an_earlier_proof`.)
 * Screenshots (not checked in): test-results/screenshots/s7-5-*.png.
 */
import { spawn, type ChildProcess } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import net from "node:net";
import { tmpdir } from "node:os";
import path from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { BIN, DEVHOST, OUT, openKernel, rpc, startHost, stopHost, type Host } from "./kernel-host";

test.use({ viewport: { width: 1440, height: 900 }, locale: "en-US" });
test.describe.configure({ mode: "serial" });
test.setTimeout(240_000);
test.use({ actionTimeout: 20_000 });

let a: Host;
let b: Host;
let base: string;
let outA: string;
let reg: ChildProcess | null = null;
let port = 0;
let clockA = "";
const MIN = 60_000;
const REGISTRY = path.join(BIN, "onedesk-registry");

async function freePort(): Promise<number> {
  return new Promise((resolve, reject) => {
    const s = net.createServer();
    s.listen(0, "127.0.0.1", () => {
      const { port } = s.address() as net.AddressInfo;
      s.close(() => resolve(port));
    });
    s.on("error", reject);
  });
}

test.beforeAll(async () => {
  test.skip(!existsSync(DEVHOST) || !existsSync(REGISTRY), `onedesk-devhost or onedesk-registry not built in ${BIN}`);
  base = realpathSync(mkdtempSync(path.join(tmpdir(), "od-s75-")));
  // A local registry: the witness besides this computer (nothing here reaches the internet).
  port = await freePort();
  clockA = path.join(base, "clock-a");
  writeFileSync(clockA, "0");
  reg = spawn(REGISTRY, ["--data", path.join(base, "registry"), "--listen", `127.0.0.1:${port}`], { stdio: ["ignore", "ignore", "pipe"] });
  await new Promise<void>((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error("onedesk-registry did not start")), 20_000);
    reg!.stderr!.on("data", (d) => String(d).includes("listening") && (clearTimeout(timer), resolve()));
    reg!.on("exit", (code) => reject(new Error(`onedesk-registry exited ${code}`)));
  });
  a = await startHost(path.join(base, "a"), { ONEDESK_REGISTRY: `http://127.0.0.1:${port}`, ONEDESK_TEST_HOOKS: "1", ONEDESK_TEST_CLOCK_FILE: clockA });
  b = await startHost(path.join(base, "b"));
  outA = path.join(base, "outA");
  mkdirSync(outA, { recursive: true });
});
test.afterAll(async () => {
  if (a) await stopHost(a);
  if (b) await stopHost(b);
  reg?.kill("SIGTERM");
  if (base) rmSync(base, { recursive: true, force: true });
});

const I = "org.onedesk.inbox";
const X = "org.onedesk.exercise";
const E = "org.onedesk.evidence";
const shot = (page: Page, name: string) => page.screenshot({ path: path.join(OUT, `s7-5-${name}.png`) });
const info = (page: Page) => page.getByRole("complementary", { name: "Info" });
const idOf = async (page: Page, h: Host, label: string) => (await rpc<{ nodes: { key: string; label: string }[] }>(page, h, "tree.children", { tree: "resources" })).nodes.find((n) => n.label === label)!.key;
async function make(page: Page, h: Host, kind: string, parent: string | null, changes: Record<string, unknown>): Promise<string> {
  const target = parent ? `new:${kind}?parent=${parent}` : `new:${kind}`;
  return (await rpc<{ page: { resourceId: string } }>(page, h, "page.save", { target, changes })).page.resourceId;
}
async function open(page: Page, name: string | RegExp) {
  await page.getByRole("button", { name: "Expand all" }).first().click();
  await page.getByRole("treeitem", { name, exact: typeof name === "string" }).first().click();
  await expect(page.getByRole("heading", { level: 1, name })).toBeVisible({ timeout: 15_000 });
}
async function send(page: Page, name: string, count: number) {
  await page.reload();
  await open(page, name);
  await page.locator(".od-titlebar__actions").getByRole("button", { name: "Send…", exact: true }).click();
  await expect.poll(() => readdirSync(outA).filter((f) => f.endsWith(".odletter")).length, { timeout: 30_000 }).toBe(count);
  await expect(info(page).getByText(/Letter as sent/)).toBeVisible({ timeout: 15_000 });
}

let outbox = "";
let quiz = "";
let toB = "";

test("the signature methods page: each lock, in use", async ({ page }) => {
  await openKernel(page, b);
  await rpc(page, b, "app.identityCreate", { name: "Li Ming" });
  await rpc(page, b, "app.identityExportCard", { path: path.join(base, "li.odid") });

  await openKernel(page, a);
  await rpc(page, a, "app.identityCreate", { name: "Teacher Zhang" });
  await page.reload();
  await page.getByRole("button", { name: "Settings" }).first().click();
  await page.getByRole("menuitem", { name: "Signature methods", exact: true }).click();
  await expect(page.getByText("ed25519", { exact: true }).first()).toBeVisible({ timeout: 15_000 });
  await expect(page.getByText("sha256", { exact: true }).first()).toBeVisible();
  await expect(page.getByRole("switch", { name: "Stop using it now" }).first()).toBeVisible();
  await shot(page, "1-signature-methods");
});

test("two letters go out; the register puts the first into a volume and offers when to renew", async ({ page }) => {
  await openKernel(page, a);
  await rpc(page, a, "plugin.grantFolder", { plugin: I, path: outA });
  toB = (await rpc<{ id: string }>(page, a, "contact.importCard", { path: path.join(base, "li.odid") })).id;
  await rpc(page, a, "contact.setChecked", { id: toB, checked: true });
  quiz = await make(page, a, `${X}:test`, null, { name: "Unit 3 quiz", "body.timing": "submit" });
  await make(page, a, `${X}:question`, quiz, { name: "Sum", "body.type": "fill", "body.stem": "6 + 7 = {{?}}", "body.answers": "13", "body.rule": "number" });
  outbox = await make(page, a, `${I}:outbox`, null, { name: "Letters sent" });
  await make(page, a, `${I}:sent`, outbox, { name: "Before", "body.subject": "Before", "body.to": [{ who: toB }], "body.pages": [{ page: quiz, task: "answer" }] });
  await send(page, "Before", 1);

  await make(page, a, `${E}:register`, null, { name: "Evidence", "body.witnesses": [{ kind: "registry" }] });
  await page.reload();
  await open(page, "Evidence");
  // An environment, so the register wakes by itself (as in s7-4).
  await info(page).getByRole("combobox", { name: "Default environment" }).click();
  await page.getByRole("option", { name: /Default/ }).first().click();
  await page.keyboard.press("ControlOrMeta+s");
  await expect(page.getByText(/Next volume: .*, on this computer\./)).toBeVisible({ timeout: 15_000 });
  await expect(page.getByRole("spinbutton", { name: "Renew before a lock retires (days)" }).or(page.getByLabel("Renew before a lock retires (days)")).first()).toBeVisible({ timeout: 15_000 });
  await page.locator(".od-titlebar__actions").getByRole("button", { name: "Make a volume now", exact: true }).click();
  await expect(page.getByText(/Made 1 volume of \d+ items\./).first()).toBeVisible({ timeout: 15_000 });
  // The register's alarm asks the registry (a quarter of an hour later; the clock is moved): the volume is done.
  writeFileSync(clockA, String(16 * MIN));
  const regView = (await rpc<{ view: { id: string; rowTargets?: (string | null)[] }[] }>(page, a, "page.resolve", { target: `resource:${await idOf(page, a, "Evidence")}`, context: { locale: "en-US", params: {} } })).view;
  const vol = regView.find((n) => n.id === "volumes")!.rowTargets![0]!;
  await expect.poll(async () => JSON.stringify((await rpc<{ view: unknown }>(page, a, "page.resolve", { target: vol, context: { locale: "en-US", params: {} } })).view), { timeout: 60_000, intervals: [2_000] }).toMatch(/Done \(1 besides you\)\./);
  await page.reload();
  await open(page, "Evidence");
  await page.getByLabel("Renew before a lock retires (days)").first().scrollIntoViewIfNeeded();
  await shot(page, "2-register-renew");

  await make(page, a, `${I}:sent`, outbox, { name: "After", "body.subject": "After", "body.to": [{ who: toB }], "body.pages": [{ page: quiz, task: "answer" }] });
  await send(page, "After", 2);
});

test("the first generation retired: neither letter can be confirmed, the registry's postmark used that lock too", async ({ page }) => {
  await openKernel(page, a);
  await rpc(page, a, "app.algorithmsTighten", { name: "ed25519", status: "retired" });
  await page.reload();
  await page.getByRole("button", { name: "Settings" }).first().click();
  await page.getByRole("menuitem", { name: "Signature methods", exact: true }).click();
  await expect(page.getByText(/Retired from/).first()).toBeVisible({ timeout: 15_000 });
  await shot(page, "3-retired");

  await open(page, "Before");
  await info(page).getByRole("button", { name: "Check" }).first().click();
  // D800: the postmark is of the retired lock as well, and nothing renewed it before that day.
  await expect(info(page).getByText("Cannot be confirmed").first()).toBeVisible({ timeout: 15_000 });
  await shot(page, "4-postmark-of-the-retired-lock");

  await open(page, "After");
  await info(page).getByRole("button", { name: "Check" }).first().click();
  await expect(info(page).getByText("Cannot be confirmed").first()).toBeVisible({ timeout: 15_000 });
  await info(page).getByText("Cannot be confirmed").first().scrollIntoViewIfNeeded();
  await shot(page, "5-cannot-be-confirmed");
});
