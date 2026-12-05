/**
 * Readable letters (readable-letter design §3.1, D594–D598) against the REAL kernel and the real letters and document
 * plugins, in a browser (the web version): the letter page offers “Send to people without OneDesk…” only for a letter
 * to anyone, asks first (not encrypted, anyone who gets it can read it), and — the web version cannot make a PDF of a
 * page — says to make it in the desktop version; the letter stays unsent. The workspace page has the check page
 * address, empty by default. (The PDF itself is made by the desktop app's WKWebView; the kernel's part is tested in
 * crates/kernel/tests/letters.rs, the window's in readable-letter.test.tsx.)
 * Screenshots (not checked in): test-results/screenshots/s6-rl-*.png.
 */
import { existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { DEVHOST, OUT, openKernel, rpc, startHost, stopHost, type Host } from "./kernel-host";

test.use({ viewport: { width: 1440, height: 900 }, locale: "en-US" });
test.describe.configure({ mode: "serial" });
test.setTimeout(180_000);
test.use({ actionTimeout: 20_000 });

let a: Host;
let base: string;
let out: string;

test.beforeAll(async () => {
  test.skip(!existsSync(DEVHOST), `onedesk-devhost not built at ${DEVHOST}`);
  base = realpathSync(mkdtempSync(path.join(tmpdir(), "od-s6rl-")));
  a = await startHost(path.join(base, "a"));
  out = path.join(base, "out");
  mkdirSync(out, { recursive: true });
});
test.afterAll(async () => {
  if (a) await stopHost(a);
  if (base) rmSync(base, { recursive: true, force: true });
});

const I = "org.onedesk.inbox";
const D = "org.onedesk.document";
const shot = (page: Page, name: string) => page.screenshot({ path: path.join(OUT, `s6-rl-${name}.png`) });
const bar = (page: Page) => page.locator(".od-titlebar__actions");
async function make(page: Page, kind: string, parent: string | null, changes: Record<string, unknown>): Promise<string> {
  const target = parent ? `new:${kind}?parent=${parent}` : `new:${kind}`;
  return (await rpc<{ page: { resourceId: string } }>(page, a, "page.save", { target, changes })).page.resourceId;
}
async function open(page: Page, name: string) {
  await page.getByRole("button", { name: "Expand all" }).first().click();
  await page.getByRole("treeitem", { name, exact: true }).first().click();
  await expect(page.getByRole("heading", { level: 1, name })).toBeVisible({ timeout: 15_000 });
}
async function find(page: Page, name: string) {
  const direct = bar(page).getByRole("button", { name, exact: true });
  if (await direct.waitFor({ state: "visible", timeout: 5_000 }).then(() => true, () => false)) return direct;
  await bar(page).getByRole("button", { name: "More" }).click();
  return page.getByRole("menuitem", { name, exact: true });
}

test("a letter to anyone: “Send to people without OneDesk…” asks first; the web version says to use the desktop version", async ({ page }) => {
  await openKernel(page, a);
  await rpc(page, a, "app.identityCreate", { name: "Shop" });
  await rpc(page, a, "plugin.grantFolder", { plugin: I, path: out });
  const tpl = await make(page, `${D}:template`, null, { name: "Issue note template", "body.text": "Issue note {{?Number | text}}, total {{?Total | text}}" });
  const doc = await make(page, `${D}:document`, null, { name: "Issue note CK-003", "body.template": tpl, "body.v.Number": "CK-003", "body.v.Total": "1280.00" });
  const outbox = await make(page, `${I}:outbox`, null, { name: "Letters sent" });
  await make(page, `${I}:sent`, outbox, { name: "CK-003 for the buyer", "body.subject": "Issue note CK-003", "body.pages": [{ page: doc }] });
  await make(page, `${I}:sent`, outbox, { name: "To Bo", "body.subject": "Hello", "body.to": [{ who: "ABCD" }], "body.pages": [{ page: doc }] });
  await page.reload();

  // A letter to chosen people: no such button.
  await open(page, "To Bo");
  await expect(bar(page).getByRole("button", { name: "Send to people without OneDesk…" })).toHaveCount(0);

  await open(page, "CK-003 for the buyer");
  await (await find(page, "Send to people without OneDesk…")).click();
  await expect(page.getByText(/It is not encrypted: whoever gets it can read it/)).toBeVisible();
  await page.waitForTimeout(300); // the dialog's fade-in, for the picture
  await shot(page, "1-confirm");
  await page.getByRole("button", { name: "Confirm", exact: true }).click();
  await expect(page.getByText("Readable letters are made in the desktop version (the web version cannot make a PDF).").first()).toBeVisible({ timeout: 30_000 });
  await shot(page, "2-web");
  // Not taken as sent.
  const sent = await rpc<{ nodes: { key: string; label: string }[] }>(page, a, "tree.children", { tree: "resources", parent: outbox });
  const id = sent.nodes.find((n) => n.label === "CK-003 for the buyer")!.key;
  const r = await rpc<{ body: Record<string, unknown> }>(page, a, "resource.get", { id });
  expect(r.body.sentAt).toBeUndefined();
});

test("the workspace page: the check page address is empty by default; a good one is kept", async ({ page }) => {
  await openKernel(page, a);
  await page.getByRole("button", { name: "Settings" }).first().click();
  await page.getByRole("menuitem", { name: "Workspace", exact: true }).click();
  const field = page.getByRole("textbox", { name: "Check page address" });
  await field.scrollIntoViewIfNeeded();
  await expect(field).toHaveValue("");
  await expect(page.getByText(/carries no address or QR code/)).toBeVisible();
  await shot(page, "3-setting");
  await field.fill("https://check.example");
  await field.blur();
  await expect.poll(async () => rpc(page, a, "workspace.getConfig", { name: "letters.checkPage" })).toBe("https://check.example");
});

test("“Check a document…” opens the check page that comes with OneDesk; a readable letter put in it holds", async ({ page }) => {
  await openKernel(page, a);
  await page.keyboard.press("ControlOrMeta+Shift+p");
  const box = page.getByPlaceholder("Type a command");
  await expect(box).toBeVisible();
  await box.fill("Check a document");
  await page.getByRole("option", { name: "Check a document…" }).click();
  const frame = page.frameLocator("iframe.od-page-frame");
  const sample = path.join(process.cwd(), "crates/formats/tests/data/readable/good.pdf");
  await frame.locator("#od-file").setInputFiles(sample);
  await expect(frame.getByText("✓ The signature holds").first()).toBeVisible({ timeout: 15_000 });
  await expect(frame.getByText("KST7-72Z6-2Y9D").first()).toBeVisible();
  await shot(page, "4-check");
});
