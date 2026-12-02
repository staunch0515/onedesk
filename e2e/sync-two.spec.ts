/**
 * Stage 5 §21.3, §27 against the REAL kernel, two “computers” (two devhosts with their own data) and NO identity
 * registry. From “new” on the first: Settings → Workspace → a folder sync box → start using it. On the second, not
 * logged in: “Join my workspace from another computer…”, its name, “Choose the folder and ask my other computer”: a
 * check code. The first shows “A new computer wants to log in”; the codes match; agree. The second is logged in and
 * takes the first one's workspace.
 * (The rest of the join — the keys, the snapshots — needs the second's signing key after its worker restarts, which
 * the test host keeps only in memory: the kernel test `a_new_computer_logs_in_through_the_box_and_joins` covers it.)
 * Screenshots (not checked in): test-results/screenshots/sync-two-*.png.
 */
import { existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync } from "node:fs";
import net from "node:net";
import { tmpdir } from "node:os";
import path from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { DEVHOST, OUT, openKernel, rpc, startHost, stopHost, type Host } from "./kernel-host";

test.use({ viewport: { width: 1440, height: 900 }, locale: "en-US" });
test.describe.configure({ mode: "serial" });
test.setTimeout(240_000);

const P = "org.onedesk.box.folder";

let a: Host;
let b: Host;
let base: string;
let folder: string;

/** A port nothing listens on: the registry is out of reach (and the real one on this Mac is never touched). */
async function deadPort(): Promise<number> {
  return new Promise((resolve) => {
    const s = net.createServer();
    s.listen(0, "127.0.0.1", () => {
      const { port } = s.address() as net.AddressInfo;
      s.close(() => resolve(port));
    });
  });
}

test.beforeAll(async () => {
  test.skip(!existsSync(DEVHOST), `onedesk-devhost not built at ${DEVHOST}`);
  base = realpathSync(mkdtempSync(path.join(tmpdir(), "od-sync-two-")));
  folder = path.join(base, "Shared", "OneDesk box");
  mkdirSync(folder, { recursive: true });
  const registry = `http://127.0.0.1:${await deadPort()}`;
  a = await startHost(path.join(base, "a"), { ONEDESK_REGISTRY: registry });
  b = await startHost(path.join(base, "b"), { ONEDESK_REGISTRY: registry });
});
test.afterAll(async () => {
  if (a) await stopHost(a);
  if (b) await stopHost(b);
  if (base) rmSync(base, { recursive: true, force: true });
});

const shot = (page: Page, name: string) => page.screenshot({ path: path.join(OUT, `sync-two-${name}.png`) });

async function workspaceSettings(page: Page) {
  await page.getByRole("button", { name: "Settings" }).first().click();
  await page.getByRole("menuitem", { name: "Workspace", exact: true }).click();
}

test("the first has an identity and puts its workspace into a folder sync box from Settings", async ({ page }) => {
  await openKernel(page, a);
  await rpc(page, a, "app.identityCreate", { name: "Me" });
  const groups = (await rpc<{ groups: string[] }>(page, a, "app.recoveryCode", {})).groups;
  await rpc(page, a, "app.recoveryConfirm", { answers: [[1, groups[0]], [2, groups[1]]] });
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

test("the second, not logged in, asks through the box; the first agrees; the second is logged in and takes the workspace", async ({ page }) => {
  await openKernel(page, a);
  const first = (await rpc<{ id: string }>(page, a, "workspace.info", {})).id;

  // The second computer: a workspace waiting to join, its name, the same folder, ask.
  const second = await page.context().newPage();
  await openKernel(second, b);
  await second.getByRole("banner").getByRole("button", { name: "Default" }).first().click();
  await second.getByRole("menuitem", { name: "Join my workspace from another computer…" }).click();
  const dialog = second.getByRole("dialog", { name: "Join a workspace from another computer" });
  await dialog.getByRole("textbox").fill("From the first");
  await dialog.getByRole("button", { name: "Create and open" }).click();
  await expect(second.getByText("Join from the sync box")).toBeVisible({ timeout: 20_000 });
  await expect(second.getByText(/no identity registry needed/)).toBeVisible();
  await second.getByRole("textbox", { name: "This computer's name" }).fill("Laptop");
  // A browser host has no folder dialog: the folder is given to the plugin as the dialog would.
  await rpc(second, b, "plugin.grantFolder", { plugin: P, path: folder });
  await second.getByRole("button", { name: "Choose the folder and ask my other computer (Sync box (folder))" }).click();
  const waiting = second.getByText(/Check the code is/);
  await expect(waiting).toBeVisible({ timeout: 20_000 });
  const code = /([0-9A-Z]{4}-[0-9A-Z]{4}-[0-9A-Z]{4})/.exec((await waiting.textContent()) ?? "")![1]!;
  await shot(second, "second-asking");

  // The first computer: a round sees the request; the notice; the same code; agree.
  await rpc(page, a, "sync.now", {});
  await expect(page.getByText("A new computer wants to log in with your identity", { exact: true })).toBeVisible({ timeout: 20_000 });
  await page.getByRole("button", { name: "Look" }).first().click();
  // The identity page lists the request (from the box: no registry here); look at it.
  await expect(page.getByRole("heading", { name: "A new computer wants to log in" })).toBeVisible({ timeout: 20_000 });
  await expect(page.getByRole("main").getByText("Laptop", { exact: true })).toBeVisible();
  await page.getByRole("main").getByRole("button", { name: "Look" }).click();
  const ask = page.getByRole("dialog");
  await expect(ask).toContainText(code);
  await shot(page, "first-agrees");
  await ask.getByRole("button", { name: "The same — agree" }).click();

  // The second computer goes on by itself: logged in, and the waiting workspace took the first one's id.
  await expect.poll(async () => {
    const me = await rpc<{ person: unknown; waiting?: boolean }>(second, b, "app.identity", {});
    return !!me.person && !me.waiting;
  }, { timeout: 30_000 }).toBe(true);
  await expect.poll(async () => (await rpc<{ id: string }>(second, b, "workspace.info", {})).id, { timeout: 30_000 }).toBe(first);
  await shot(second, "second-logged-in");
});
