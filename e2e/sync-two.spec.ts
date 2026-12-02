/**
 * Stage 5 §21.3 against the REAL kernel, two “computers” (two devhosts with their own data) and a registry: the same
 * person on both (the sign-in itself is e2e/identity-login.spec.ts; here it goes through the same calls). From “new” on
 * the first: Settings → Workspace → a folder sync box → start using it. On the second: “Join my workspace from another
 * computer…”, the same folder, “Choose the folder and join”: it takes the first one's workspace. (The rest of the join
 * needs the second's signing key after its worker restarts, which the test host keeps only in memory: the kernel test
 * `two_computers_through_the_folder_box_plugin_from_new` covers it.)
 * Screenshots (not checked in): test-results/screenshots/sync-two-*.png.
 */
import { spawn, type ChildProcess } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync } from "node:fs";
import net from "node:net";
import { tmpdir } from "node:os";
import path from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { DEVHOST, OUT, openKernel, rpc, startHost, stopHost, type Host } from "./kernel-host";

test.use({ viewport: { width: 1440, height: 900 }, locale: "en-US" });
test.describe.configure({ mode: "serial" });
test.setTimeout(240_000);

const REGISTRY = path.join(path.dirname(DEVHOST), "onedesk-registry");
const P = "org.onedesk.box.folder";

let reg: ChildProcess;
let a: Host;
let b: Host;
let base: string;
let folder: string;

async function freePort(): Promise<number> {
  return new Promise((resolve) => {
    const s = net.createServer();
    s.listen(0, "127.0.0.1", () => {
      const { port } = s.address() as net.AddressInfo;
      s.close(() => resolve(port));
    });
  });
}

test.beforeAll(async () => {
  test.skip(!existsSync(DEVHOST) || !existsSync(REGISTRY), `onedesk-devhost or onedesk-registry not built next to ${DEVHOST}`);
  base = realpathSync(mkdtempSync(path.join(tmpdir(), "od-sync-two-")));
  folder = path.join(base, "Shared", "OneDesk box");
  mkdirSync(folder, { recursive: true });
  const port = await freePort();
  const registry = `http://127.0.0.1:${port}`;
  reg = spawn(REGISTRY, ["--data", path.join(base, "registry"), "--listen", `127.0.0.1:${port}`], { stdio: ["ignore", "ignore", "pipe"] });
  await new Promise<void>((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error("registry did not start")), 20_000);
    reg.stderr!.on("data", (d) => String(d).includes("listening") && (clearTimeout(timer), resolve()));
  });
  a = await startHost(path.join(base, "a"), { ONEDESK_REGISTRY: registry });
  b = await startHost(path.join(base, "b"), { ONEDESK_REGISTRY: registry });
});
test.afterAll(async () => {
  if (a) await stopHost(a);
  if (b) await stopHost(b);
  reg?.kill("SIGTERM");
  if (base) rmSync(base, { recursive: true, force: true });
});

const shot = (page: Page, name: string) => page.screenshot({ path: path.join(OUT, `sync-two-${name}.png`) });
type Me = { person: { number?: string; devices?: unknown[] } | null };

async function workspaceSettings(page: Page) {
  await page.getByRole("button", { name: "Settings" }).first().click();
  await page.getByRole("menuitem", { name: "Workspace", exact: true }).click();
}

test("the same person on both computers (the calls behind “Sign in with an existing identity”)", async ({ page }) => {
  await openKernel(page, a);
  await rpc(page, a, "app.identityCreate", { name: "Me" });
  const groups = (await rpc<{ groups: string[] }>(page, a, "app.recoveryCode", {})).groups;
  await rpc(page, a, "app.recoveryConfirm", { answers: [[1, groups[0]], [2, groups[1]]] });
  let number = "";
  await expect
    .poll(async () => {
      await rpc(page, a, "app.identitySync", {}).catch(() => null);
      number = (await rpc<Me>(page, a, "app.identity", {})).person?.number ?? "";
      return number.length;
    }, { timeout: 30_000 })
    .toBe(8);

  await openKernel(page, b);
  await rpc(page, b, "app.loginStart", { number, deviceName: "Laptop" });
  await openKernel(page, a);
  let req: { device: string; check: string } | undefined;
  await expect
    .poll(async () => {
      req = (await rpc<Array<{ device: string; check: string }>>(page, a, "app.loginRequests", {}))[0];
      return !!req;
    }, { timeout: 30_000 })
    .toBe(true);
  await rpc(page, a, "app.loginApprove", { device: req!.device, check: req!.check });
  await openKernel(page, b);
  // Signed in once this computer is in the card (no longer waiting for the other to agree).
  await expect
    .poll(async () => {
      const r = await rpc<Me & { waiting?: boolean }>(page, b, "app.loginPoll", {});
      return !!r.person && !r.waiting;
    }, { timeout: 60_000 })
    .toBe(true);
});

test("the first puts its workspace into a folder sync box from Settings", async ({ page }) => {
  await openKernel(page, a);
  await rpc(page, a, "page.save", { target: "new:org.onedesk.note:note", changes: { name: "Written on the first", "body.text": "Hello from the first computer." } });
  await workspaceSettings(page);
  await page.getByRole("button", { name: "New sync box: Sync box (folder)" }).click();
  await expect(page.getByRole("button", { name: "Choose a folder…" })).toBeVisible();
  await rpc(page, a, "plugin.grantFolder", { plugin: P, path: folder });
  await page.getByLabel("Look for news every (seconds)").fill("60");
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.getByText("Not saved yet")).toHaveCount(0);
  await workspaceSettings(page);
  await page.getByRole("button", { name: "Start using this sync box" }).click();
  await expect(page.getByText(/The workspace is in the sync box/).first()).toBeVisible({ timeout: 30_000 });
  await shot(page, "first-in-use");
  expect(existsSync(path.join(folder, "box.json"))).toBe(true);
});

test("the second joins from “new”: the menu item, the join page, the same folder; it takes the first one's workspace", async ({ page }) => {
  await openKernel(page, a);
  const first = (await rpc<{ id: string }>(page, a, "workspace.info", {})).id;
  await openKernel(page, b);
  await page.getByRole("banner").getByRole("button", { name: "Default" }).first().click();
  await page.getByRole("menuitem", { name: "Join my workspace from another computer…" }).click();
  const dialog = page.getByRole("dialog", { name: "Join a workspace from another computer" });
  await dialog.getByRole("textbox").fill("From the first");
  await dialog.getByRole("button", { name: "Create and open" }).click();
  await expect(page.getByText("Join from the sync box")).toBeVisible({ timeout: 20_000 });
  await shot(page, "second-join-page");
  // A browser host has no folder dialog: the folder is given to the plugin as the dialog would.
  await rpc(page, b, "plugin.grantFolder", { plugin: P, path: folder });
  await page.getByRole("button", { name: "Choose the folder and join (Sync box (folder))" }).click();
  // The waiting workspace took the first one's id (the settings the interface kept meanwhile did not stop it).
  await expect.poll(async () => (await rpc<{ id: string }>(page, b, "workspace.info", {})).id, { timeout: 30_000 }).toBe(first);
  await expect(page.getByText("The folder must not exist yet or must be empty.")).toHaveCount(0);
  await shot(page, "second-adopted");
  // (现状) The rest — the keys, the snapshots, the first one's pages here and changes both ways — needs this
  // computer's signing key after its worker restarted; the test host keeps keys only in the worker's memory, so it is
  // covered by the kernel test `two_computers_through_the_folder_box_plugin_from_new` (stage 5 §25.14).
});
