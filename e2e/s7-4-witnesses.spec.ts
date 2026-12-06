/**
 * Stage 7 step 4 (docs/blueprint/stages/7-0-signature-agility.md §8.7, D627–D639) against the REAL kernel, the real
 * evidence, postmark and folder-mailbox plugins, a local registry and a local stand-in time-stamp service
 * (`onedesk-fake-tsa`, test certificates): nothing here reaches the internet. Two workspaces (two devhosts), each with its
 * own moved clock.
 *
 * 1. Offline: the volume has its own signature at once and waits for its witnesses, saying why. The registry and the
 *    time-stamp service come up; a quarter of an hour later (the clock moved) the register asks again by itself: the
 *    postmark and the token come in, the volume is done and says the time they gave.
 * 2. The token, exported with the statement it covers, passes `openssl ts -verify` against the test root (skipped
 *    without openssl).
 * 3. The registry back-dates a slip in its log: at the next check the register finds its log no longer matches and
 *    says so.
 *    The registry's postmark is no longer counted, then counted again, right from the volume's page (D772).
 * 4. The time-stamp service and the registry off the list, a colleague on it: the next volume is asked of the colleague
 *    by letter; their register (witnessing for others switched on by hand) signs it back by itself; the volume is done.
 * Screenshots (not checked in): test-results/screenshots/s7-4-*.png.
 */
import { spawn, spawnSync, type ChildProcess } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import net from "node:net";
import { tmpdir } from "node:os";
import path from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { BIN, DEVHOST, OUT, ROOT, openKernel, rpc, startHost, stopHost, type Host } from "./kernel-host";

test.use({ viewport: { width: 1440, height: 900 }, locale: "en-US" });
test.describe.configure({ mode: "serial" });
test.setTimeout(240_000);
test.use({ actionTimeout: 20_000 });

const REGISTRY = path.join(BIN, "onedesk-registry");
const FAKE_TSA = path.join(BIN, "onedesk-fake-tsa");
const TSA_DATA = path.join(ROOT, "crates/formats/tests/data/tsa");
const E = "org.onedesk.evidence";
const F = "org.onedesk.box.folder";
const MIN = 60_000;

let a: Host;
let b: Host;
let base: string;
let proofs: string;
let shared: string;
let clockA: string;
let clockB: string;
let regPort = 0;
let tsaPort = 0;
let reg: ChildProcess | null = null;
let tsa: ChildProcess | null = null;
let fpB = "";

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
/** Starts a helper program and waits for it to say it listens. */
async function serve(bin: string, args: string[]): Promise<ChildProcess> {
  const p = spawn(bin, args, { stdio: ["ignore", "ignore", "pipe"] });
  await new Promise<void>((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`${path.basename(bin)} did not start`)), 20_000);
    p.stderr!.on("data", (d) => String(d).includes("listening") && (clearTimeout(timer), resolve()));
    p.on("exit", (code) => reject(new Error(`${path.basename(bin)} exited ${code}`)));
  });
  return p;
}

test.beforeAll(async () => {
  test.skip(!existsSync(DEVHOST) || !existsSync(REGISTRY) || !existsSync(FAKE_TSA), `onedesk-devhost, onedesk-registry or onedesk-fake-tsa not built in ${BIN}`);
  base = realpathSync(mkdtempSync(path.join(tmpdir(), "od-s74-")));
  proofs = path.join(base, "proofs");
  shared = path.join(base, "shared");
  mkdirSync(proofs, { recursive: true });
  mkdirSync(shared, { recursive: true });
  clockA = path.join(base, "clock-a");
  clockB = path.join(base, "clock-b");
  writeFileSync(clockA, "0");
  writeFileSync(clockB, "0");
  regPort = await freePort();
  tsaPort = await freePort();
  // The registry and the time-stamp service are not up yet: this computer is “offline” for them.
  const env = (clock: string) => ({ ONEDESK_REGISTRY: `http://127.0.0.1:${regPort}`, ONEDESK_TEST_HOOKS: "1", ONEDESK_TEST_CLOCK_FILE: clock });
  a = await startHost(path.join(base, "a"), env(clockA));
  b = await startHost(path.join(base, "b"), env(clockB));
});
test.afterAll(async () => {
  if (a) await stopHost(a);
  if (b) await stopHost(b);
  reg?.kill("SIGTERM");
  tsa?.kill("SIGTERM");
  if (base) rmSync(base, { recursive: true, force: true });
});

const shot = (page: Page, name: string) => page.screenshot({ path: path.join(OUT, `s7-4-${name}.png`) });
const info = (page: Page) => page.getByRole("complementary", { name: "Info" });
const bar = (page: Page) => page.locator(".od-titlebar__actions");
type Node = { key: string; label: string };
const idOf = async (page: Page, h: Host, label: string) => (await rpc<{ nodes: Node[] }>(page, h, "tree.children", { tree: "resources" })).nodes.find((n) => n.label === label)!.key;
async function make(page: Page, h: Host, kind: string, changes: Record<string, unknown>): Promise<string> {
  return (await rpc<{ page: { resourceId: string } }>(page, h, "page.save", { target: `new:${kind}`, changes })).page.resourceId;
}
async function open(page: Page, name: string | RegExp) {
  await page.getByRole("button", { name: "Expand all" }).first().click();
  await page.getByRole("treeitem", { name, exact: typeof name === "string" }).first().click();
  await expect(page.getByRole("heading", { level: 1, name })).toBeVisible({ timeout: 15_000 });
}
const mailbox = async (page: Page, h: Host) => (await rpc<{ mailboxes: { id: string }[] }>(page, h, "post.status", {})).mailboxes[0]!.id;
const look = async (page: Page, h: Host) => rpc(page, h, "post.now", { id: await mailbox(page, h) });
type View = { view: { id: string; type: string; text?: string; rows?: unknown[]; rowTargets?: (string | null)[] }[] };
const resolve = (page: Page, h: Host, target: string) => rpc<View>(page, h, "page.resolve", { target, context: { locale: "en-US", params: {} } });
/** The newest volume of a register (its page's first row). */
async function newestVolume(page: Page, h: Host, register: string): Promise<string> {
  const v = await resolve(page, h, `resource:${await idOf(page, h, register)}`);
  return v.view.find((n) => n.id === "volumes")!.rowTargets![0]!;
}
/** A volume of the open register `register` (the newest when not said), opened (once its table shows every volume
 * there is). */
async function openNewestVolume(page: Page, h: Host = a, register = "Evidence", vol?: string) {
  const v = await resolve(page, h, `resource:${await idOf(page, h, register)}`);
  const targets = v.view.find((x) => x.id === "volumes")!.rowTargets!;
  // Newest first; row 0 is the header.
  const rows = page.getByRole("table", { name: "volumes" }).getByRole("row");
  await expect(rows).toHaveCount(targets.length + 1, { timeout: 15_000 });
  await rows.nth(1 + Math.max(0, vol ? targets.indexOf(vol) : 0)).dblclick();
  await expect(page.getByText(/Fingerprint of the volume:/)).toBeVisible({ timeout: 15_000 });
}
/** Until volume `vol` says `text` (what an alarm does is not pushed to an open volume page). A volume, not “the
 * newest”: a moved clock that passes midnight makes the next day's volume at that wake (the rule is “every day”). */
async function until(page: Page, h: Host, vol: string, text: RegExp, timeout = 60_000) {
  await expect.poll(async () => JSON.stringify((await resolve(page, h, vol)).view), { timeout, intervals: [2_000] }).toMatch(text);
  await page.reload();
  await open(page, "Evidence");
  await openNewestVolume(page, h, "Evidence", vol);
  await expect(page.getByText(text).first()).toBeVisible({ timeout: 15_000 });
}
/** A register (its witnesses set: the defaults are the real public services), then an environment chosen in its page and
 * saved: it says when it wakes. */
async function register(page: Page, h: Host, name: string, witnesses: unknown[], forOthers = false, min = 1) {
  await openKernel(page, h);
  await make(page, h, `${E}:register`, { name, "body.witnesses": witnesses, "body.rules": [{ what: "all", every: "day", min }] });
  await page.reload();
  await open(page, name);
  await expect(page.getByText(/Choose an environment for this register/)).toBeVisible({ timeout: 15_000 });
  if (forOthers) {
    // Only the person switches it, by hand.
    await page.getByRole("checkbox", { name: "Witness for others" }).or(page.getByRole("switch", { name: "Witness for others" })).first().click();
  }
  await info(page).getByRole("combobox", { name: "Default environment" }).click();
  await page.getByRole("option", { name: /Default/ }).first().click();
  await page.keyboard.press("ControlOrMeta+s");
  await expect(page.getByText(/Next volume: .*, on this computer\./)).toBeVisible({ timeout: 15_000 });
}

test("set up: identities, a shared mailbox and each other's cards", async ({ page }) => {
  for (const [h, name] of [[a, "Teacher Zhang"], [b, "Li Ming"]] as const) {
    await openKernel(page, h);
    await rpc(page, h, "app.identityCreate", { name });
    await rpc(page, h, "plugin.grantFolder", { plugin: F, path: shared });
    const mb = await make(page, h, `${F}:mailbox`, { name: "Zhang and Li", "body.folder": shared });
    await rpc(page, h, "post.setup", { id: mb });
  }
  for (const h of [a, b]) {
    await openKernel(page, h);
    const id = await mailbox(page, h);
    for (const c of await rpc<{ fingerprint: string }[]>(page, h, "post.cards", { id })) {
      await rpc(page, h, "post.addCard", { id, fingerprint: c.fingerprint, checked: true });
      if (h === a) fpB = c.fingerprint;
    }
  }
  expect(fpB).toMatch(/\S/);
  await openKernel(page, a);
  await rpc(page, a, "plugin.grantFolder", { plugin: E, path: proofs });
});

test("offline: the volume is signed by this computer at once and waits for its witnesses, saying why", async ({ page }) => {
  await register(page, a, "Evidence", [
    { kind: "tsa", name: "Local time-stamp service", url: `http://127.0.0.1:${tsaPort}/tsr` },
    { kind: "registry" },
  ], false, 2);
  await expect(page.getByText(/Local time-stamp service \(127\.0\.0\.1:\d+\): the SHA-256 of each volume's statement/)).toBeVisible();
  await expect(page.getByText(/The registry \(the registry this computer uses\): each volume's fingerprint/)).toBeVisible();
  await expect(page.getByText(/A witness sees only that this computer/)).toBeVisible();
  await shot(page, "1-register");

  await bar(page).getByRole("button", { name: "Make a volume now", exact: true }).click();
  await expect(page.getByText(/Made 1 volume of \d+ items?\./).first()).toBeVisible({ timeout: 15_000 });
  await expect(page.getByText("1 volume waiting for witnesses; each says what for.")).toBeVisible({ timeout: 15_000 });
  await openNewestVolume(page);
  await expect(page.getByText(/items?, signed by your own computer on \d{4}-\d\d-\d\d \d\d:\d\d; that proves no time/)).toBeVisible();
  await expect(page.getByText(/Waiting \(0 of 2\):.*Local time-stamp service: no answer \(no network\?\)/)).toBeVisible();
  await expect(page.getByText(/The registry: no answer \(no network\?\)/)).toBeVisible();
  await shot(page, "2-offline");

});

test("back online: a quarter of an hour later the register asks again by itself; the volume is done and says when", async ({ page }) => {
  const data = path.join(base, "registry");
  reg = await serve(REGISTRY, ["--data", data, "--listen", `127.0.0.1:${regPort}`]);
  tsa = await serve(FAKE_TSA, ["--listen", `127.0.0.1:${tsaPort}`, "--key", path.join(TSA_DATA, "tsa.key.hex"), "--cert", path.join(TSA_DATA, "tsa.der")]);
  await openKernel(page, a);
  await open(page, "Evidence");
  const vol = await newestVolume(page, a, "Evidence");
  // Sixteen minutes later: the alarm set for the retry rings.
  writeFileSync(clockA, String(16 * MIN));
  await openNewestVolume(page);
  await until(page, a, vol, /Done \(2 besides you\)\./);
  await expect(page.getByText(/items?, each proven to exist no later than \d{4}-\d\d-\d\d \d\d:\d\d\./)).toBeVisible();
  await expect(page.getByRole("row", { name: /Local time-stamp service/ })).toBeVisible();
  await expect(page.getByRole("row", { name: /Registry postmark/ })).toBeVisible();
  await shot(page, "3-done");
  // D772: a witness taken off and put back right from the volume's page (the same list as the register's).
  // (A row button does not redraw the page: it is opened again to see the row's new state.)
  const row = () => page.getByRole("row", { name: /Registry postmark/ });
  const again = async () => {
    await page.reload();
    await open(page, "Evidence");
    await openNewestVolume(page, a, "Evidence", vol);
  };
  await row().getByRole("button", { name: "Count / don't count" }).click();
  await expect(page.getByText(/no longer counts as a witness\./).first()).toBeVisible({ timeout: 15_000 });
  await again();
  await expect(row()).toContainText("Valid, not from someone known", { timeout: 15_000 });
  await shot(page, "3b-not-counted");
  await row().getByRole("button", { name: "Count / don't count" }).click();
  await expect(page.getByText(/counts as a witness again\./).first()).toBeVisible({ timeout: 15_000 });
  await again();
  await expect(row()).toContainText("Valid, counted", { timeout: 15_000 });
});

test("the token, exported with the statement it covers, passes openssl ts -verify", async ({ page }) => {
  await openKernel(page, a);
  await open(page, "Evidence");
  await openNewestVolume(page);
  await page.getByRole("row", { name: /Account page/ }).first().getByRole("button", { name: "Export with its proof" }).click();
  await expect(page.getByText(/Written: .*\.tst/).first()).toBeVisible({ timeout: 15_000 });
  const files = readdirSync(proofs).filter((f) => !f.startsWith("._"));
  const tst = files.find((f) => f.endsWith(".tst"))!;
  const statement = files.find((f) => f.endsWith(".statement.txt"))!;
  expect(tst).toBeTruthy();
  expect(statement).toBeTruthy();
  const has = spawnSync("openssl", ["version"]);
  test.skip(has.error !== undefined || has.status !== 0, "no openssl on this computer: the check is skipped");
  const r = spawnSync("openssl", ["ts", "-verify", "-token_in", "-in", path.join(proofs, tst), "-data", path.join(proofs, statement), "-CAfile", path.join(TSA_DATA, "ca.pem")], { encoding: "utf8" });
  expect(`${r.stdout}${r.stderr}`).toContain("Verification: OK");
});

test("the registry back-dates a slip in its log: the register finds it no longer matches and says so", async ({ page }) => {
  const db = path.join(base, "registry", "registry.db");
  const r = spawnSync("sqlite3", [db, "UPDATE log SET slip = json_set(slip, '$.at', json_extract(slip, '$.at') - 86400000) WHERE idx = 0"], { encoding: "utf8" });
  test.skip(r.error !== undefined, "no sqlite3 on this computer");
  expect(r.status, r.stderr).toBe(0);
  await openKernel(page, a);
  await open(page, "Evidence");
  await bar(page).getByRole("button", { name: "Make a volume now", exact: true }).click();
  await expect(page.getByRole("main", { name: "Editor" }).getByText(/The registry's public log no longer matches what this computer saw on/)).toBeVisible({ timeout: 15_000 });
  await shot(page, "4-log-changed");
});

test("a colleague instead: the next volume is asked by letter; their register signs it back by itself", async ({ page }) => {
  // The colleague's register: nobody of theirs to ask; witnessing for others switched on by hand.
  await register(page, b, "Witnessing", [], true);
  await expect(page.getByRole("checkbox", { name: "Witness for others" }).or(page.getByRole("switch", { name: "Witness for others" })).first()).toBeChecked();

  await openKernel(page, a);
  await rpc(page, a, "page.save", { target: `resource:${await idOf(page, a, "Evidence")}`, changes: { "body.witnesses": [{ kind: "colleague", who: fpB }], "body.rules": [{ what: "all", every: "day", min: 1 }] } });
  await page.reload();
  await open(page, "Evidence");
  await expect(page.getByText(/Li Ming: each volume's fingerprint, in a letter through the mailbox/)).toBeVisible({ timeout: 15_000 });
  await bar(page).getByRole("button", { name: "Make a volume now", exact: true }).click();
  await expect(page.getByText(/Made 1 volume of \d+ items?\./).first()).toBeVisible({ timeout: 15_000 });
  await openNewestVolume(page);
  const asked = await newestVolume(page, a, "Evidence");
  await expect(page.getByText(/Li Ming: asked by letter, no answer yet/)).toBeVisible({ timeout: 15_000 });
  await shot(page, "5-asked");
  await look(page, a);

  // The colleague's computer: the request comes; a quarter of an hour later their register answers by itself.
  await openKernel(page, b);
  await look(page, b);
  await open(page, "Witnessing");
  await expect(page.getByText(/1 request from colleagues, to be signed at the next wake/)).toBeVisible({ timeout: 15_000 });
  await shot(page, "6-request");
  writeFileSync(clockB, String(16 * MIN));
  await expect(async () => {
    await page.reload();
    await expect(page.getByText(/Next volume: /)).toBeVisible({ timeout: 4_000 });
    await expect(page.getByText(/to be signed at the next wake/)).toHaveCount(0, { timeout: 1_000 });
  }).toPass({ timeout: 60_000 });
  await look(page, b);

  // Back on the teacher's computer: the answer comes; at the next check the volume is done.
  await openKernel(page, a);
  await look(page, a);
  // On purpose past the next midnight (at least 40 minutes on): that wake also makes the next day's volume, which must
  // not hide the one asked (it failed after 23:20 when this looked at the newest volume).
  const midnight = new Date(Date.now() + 16 * MIN);
  midnight.setHours(24, 0, 0, 0);
  writeFileSync(clockA, String(Math.max(40 * MIN, midnight.getTime() - Date.now() + 2 * MIN)));
  await open(page, "Evidence");
  await openNewestVolume(page);
  await until(page, a, asked, /Done \(1 besides you\)\./, 90_000);
  await expect(page.getByRole("row", { name: /Li Ming/ }).first()).toBeVisible();
  await shot(page, "7-colleague-done");
});
