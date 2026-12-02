/**
 * Stage 4.5a (§8.2, §8.3) against the REAL host program: a registry, one person's computer (a devhost) and
 * `onedesk-server` serving the built shell. A browser signs in the two ways — its computer approves it, or the recovery
 * card typed in the browser — and gets the workbench of its own folder on the host. Signing out brings the sign-in
 * back; a reload signs in again by itself; with the site's keys cleared it says this browser needs approval again.
 * Screenshots (not checked in): test-results/screenshots/web-host-*.png, or the folder `ONEDESK_TRIAL_SHOTS` names.
 */
import { spawn, spawnSync, type ChildProcess } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import net from "node:net";
import { tmpdir } from "node:os";
import path from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { DEVHOST, OUT, ROOT, rpc, startHost, stopHost, type Host } from "./kernel-host";

test.use({ viewport: { width: 1280, height: 860 }, locale: "en-US" });
test.describe.configure({ mode: "serial" });
test.setTimeout(240_000);

const BIN = path.dirname(DEVHOST);
const REGISTRY = path.join(BIN, "onedesk-registry");
const SERVER = path.join(BIN, "onedesk-server");
const WORKER = path.join(BIN, "onedesk-worker");
const SHOTS = process.env.ONEDESK_TRIAL_SHOTS ?? OUT;

let base = "";
let reg: ChildProcess;
let server: ChildProcess;
let computer: Host;
let site = "";
let number = "";
let groups: string[] = [];

async function freePort(): Promise<number> {
  return new Promise((resolve) => {
    const s = net.createServer();
    s.listen(0, "127.0.0.1", () => {
      const { port } = s.address() as net.AddressInfo;
      s.close(() => resolve(port));
    });
  });
}

function waitFor(p: ChildProcess, stream: "stdout" | "stderr", text: string, what: string): Promise<void> {
  let seen = "";
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`${what} did not start\n${seen}`)), 30_000);
    p[stream]!.on("data", (d) => {
      seen += String(d);
      if (seen.includes(text)) {
        clearTimeout(timer);
        resolve();
      }
    });
    p.on("exit", (code) => reject(new Error(`${what} exited ${code}\n${seen}`)));
  });
}

const shot = async (page: Page, name: string) => {
  await page.waitForTimeout(400);
  await page.screenshot({ path: path.join(SHOTS, `web-host-${name}.png`) });
};

test.beforeAll(async ({ browser }) => {
  test.skip(![DEVHOST, REGISTRY, SERVER, WORKER].every(existsSync), `onedesk-devhost, -registry, -server and -worker must be built in ${BIN}`);
  base = realpathSync(mkdtempSync(path.join(tmpdir(), "od-web-host-")));
  mkdirSync(SHOTS, { recursive: true });
  // The shell as the host serves it: built.
  const web = path.join(base, "web");
  const built = spawnSync("pnpm", ["exec", "vite", "build", "--outDir", web, "--emptyOutDir"], { cwd: ROOT, encoding: "utf8" });
  expect(built.status, built.stderr).toBe(0);

  const regPort = await freePort();
  const registry = `http://127.0.0.1:${regPort}`;
  reg = spawn(REGISTRY, ["--data", path.join(base, "registry"), "--listen", `127.0.0.1:${regPort}`], { stdio: ["ignore", "ignore", "pipe"] });
  await waitFor(reg, "stderr", "listening", "registry");

  // The person's computer: an identity, registered.
  computer = await startHost(path.join(base, "computer"), { ONEDESK_REGISTRY: registry });
  const page = await browser.newPage();
  await page.goto("/workbench.html?quiet");
  await rpc(page, computer, "app.identityCreate", { name: "Ann", deviceName: "Ann's Mac" });
  number = (await rpc<{ person: { number: string } }>(page, computer, "app.identity", {})).person.number;
  groups = (await rpc<{ groups: string[] }>(page, computer, "app.recoveryCode", {})).groups;
  await page.close();
  expect(number).toHaveLength(8);

  // The host: plain HTTP on this machine only; Landlock where the system has it.
  const port = await freePort();
  site = `http://127.0.0.1:${port}`;
  const data = path.join(base, "host");
  const run = (args: string[]) => spawnSync(SERVER, ["--data", data, ...args], { encoding: "utf8" });
  const init = run(["init", "--origin", site, "--listen", `127.0.0.1:${port}`, "--name", "Team desk", "--admin", "Chen (IT)"]);
  expect(init.status, init.stderr).toBe(0);
  const cfgPath = path.join(data, "server.json");
  const cfg = JSON.parse(readFileSync(cfgPath, "utf8")) as Record<string, unknown>;
  Object.assign(cfg, { registry, web, worker: WORKER, plugins: path.join(ROOT, "plugins"), isolation: process.platform === "linux" ? "landlock" : "none" });
  writeFileSync(cfgPath, JSON.stringify(cfg, null, 2));
  expect(run(["admin", "add", number, "Ann"]).status).toBe(0);
  server = spawn(SERVER, ["--data", data, "serve"], { stdio: ["ignore", "pipe", "pipe"], env: { ...process.env, ONEDESK_SECRET_STORE: "memory" } });
  await waitFor(server, "stdout", "READY", "onedesk-server");
});

test.afterAll(async () => {
  server?.kill("SIGTERM");
  if (computer) await stopHost(computer);
  reg?.kill("SIGTERM");
  if (base) rmSync(base, { recursive: true, force: true });
});

async function approveOnComputer(page: Page, check: string) {
  await expect
    .poll(async () => (await rpc<Array<{ check: string }>>(page, computer, "app.loginRequests", {})).some((r) => r.check === check), { timeout: 20_000 })
    .toBe(true);
  const req = (await rpc<Array<{ check: string; device: string }>>(page, computer, "app.loginRequests", {})).find((r) => r.check === check)!;
  await rpc(page, computer, "app.loginApprove", { device: req.device, check });
}

const workbench = (page: Page) => page.locator(".od-wb__topbar");

test("the computer approves this browser; it signs in by itself after that", async ({ page }) => {
  await page.goto(site);
  await expect(page.getByRole("heading", { name: "Sign in to Team desk" })).toBeVisible();
  await expect(page.getByText("Team desk is run by Chen (IT)")).toBeVisible();
  await shot(page, "1-sign-in");
  await page.getByRole("textbox", { name: "Your identity number" }).fill(number.toLowerCase());
  await page.getByRole("button", { name: "Ask my computer" }).click();
  await expect(page.getByRole("heading", { name: "Approve this browser on your computer" })).toBeVisible();
  const check = (await page.locator(".od-sign-in__code").textContent())!.trim();
  expect(check).toMatch(/^[0-9A-Z]{4}-[0-9A-Z]{4}-[0-9A-Z]{4}$/);
  await shot(page, "2-waiting");
  await approveOnComputer(page, check);
  await expect(workbench(page)).toBeVisible({ timeout: 30_000 });
  await shot(page, "3-workbench");

  // My identity shows this browser (the identity itself is managed on the computer).
  await page.getByRole("button", { name: "Settings" }).first().click();
  await page.getByRole("menuitem", { name: "My identity" }).click();
  await expect(page.getByRole("heading", { name: "This browser" })).toBeVisible();
  await expect(page.getByText(number).first()).toBeVisible();
  await expect(page.getByRole("button", { name: "Create" })).toHaveCount(0);
  await shot(page, "3b-this-browser");

  // §8.4: the host becomes one more device of Ann's, approved on her computer, to sign for her.
  await expect(page.getByRole("heading", { name: "This host signs for you" })).toBeVisible();
  await page.getByRole("button", { name: "Ask my computer to approve this host" }).click();
  const hostCheck = page.getByText(/^[0-9A-Z]{4}-[0-9A-Z]{4}-[0-9A-Z]{4}$/);
  await expect(hostCheck).toBeVisible({ timeout: 20_000 });
  await shot(page, "3c-host-device-waiting");
  await approveOnComputer(page, (await hostCheck.textContent())!.trim());
  await expect(page.getByText("Host: Team desk")).toBeVisible({ timeout: 30_000 });
  await expect(page.getByText(/signs only while you are signed in here/)).toBeVisible();
  await shot(page, "3d-host-device");
  // On her computer it is one of her devices, named for the host.
  const devices = (await rpc<{ person: { devices?: Array<{ name: string }> } }>(page, computer, "app.identity", {})).person.devices ?? [];
  expect(devices.map((d) => d.name)).toContain("Host: Team desk");

  // A sideways swipe does not take the page away.
  await page.mouse.move(640, 400);
  await page.mouse.wheel(-2000, 0);
  await page.waitForTimeout(500);
  expect(page.url().startsWith(site)).toBe(true);
  await expect(workbench(page)).toBeVisible();

  // A reload signs in by itself (the keys are in this browser).
  await page.reload();
  await expect(workbench(page)).toBeVisible({ timeout: 30_000 });

  // Signing out: the sign-in page again.
  await page.goto(`${site}/?quiet`);
  await expect(workbench(page)).toBeVisible({ timeout: 30_000 });
  await page.evaluate(() => fetch("/api/logout", { method: "POST", body: "{}", headers: { "content-type": "application/json" } }));
  await page.reload();
  await expect(workbench(page)).toBeVisible({ timeout: 30_000 });

  // The site's data cleared: this browser needs approval again.
  await page.evaluate(async () => {
    await fetch("/api/logout", { method: "POST", body: "{}", headers: { "content-type": "application/json" } });
    await new Promise((r) => {
      const d = indexedDB.deleteDatabase("onedesk-web");
      d.onsuccess = d.onerror = d.onblocked = r;
    });
  });
  await page.reload();
  await expect(page.getByText("This browser needs approval again")).toBeVisible();
  await shot(page, "4-approval-again");
});

test("the recovery card signs a new browser in, here in the browser", async ({ browser }) => {
  const ctx = await browser.newContext({ locale: "en-US", viewport: { width: 1280, height: 860 } });
  const page = await ctx.newPage();
  await page.goto(site);
  await page.getByRole("textbox", { name: "Your identity number" }).fill(number);
  await page.getByRole("button", { name: "Use my recovery card" }).click();
  const field = page.getByRole("textbox", { name: "Recovery card" });
  // A wrong group is named.
  const wrong = groups.map((g, i) => (i === 2 ? `${g.slice(0, 4)}${g[4] === "0" ? "1" : "0"}` : g)).join(" ");
  await field.fill(wrong);
  await page.getByRole("button", { name: "Sign this browser in" }).click();
  await expect(page.getByText("Group 3 is not right")).toBeVisible();
  await field.fill(groups.join("-").toLowerCase());
  await shot(page, "5-recovery");
  await page.getByRole("button", { name: "Sign this browser in" }).click();
  // A second browser of the same person opens the key file only with a passphrase or through the first browser: the
  // first one signed out, nothing was set, so the page offers to start a new key file.
  await expect(page.getByRole("heading", { name: "Open your key file" })).toBeVisible({ timeout: 30_000 });
  await shot(page, "6-open-key-file");
  await page.getByRole("button", { name: "Start a new key file" }).click();
  await expect(workbench(page)).toBeVisible({ timeout: 30_000 });
  await ctx.close();
});
