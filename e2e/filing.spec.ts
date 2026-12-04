/**
 * Stage 6 §8.3–§8.4 (D574) against the REAL kernel and the real letters plugin: a bill the user has only as a PDF file
 * is registered from the register of letters received — "Register a voucher…" opens the form above the list (only then;
 * "Cancel" closes it), the file dropped on it, a few facts typed, "Register"; then the form is closed again.
 * The filing opens: not signed, "registered by me from the file …"; the register's row says so with the issuer,
 * number and amount; the voucher's page lists the original (PDF, its size) with "Save as…", which downloads it here
 * (a plain browser); "File into" moves the voucher into a book, still a read-only copy.
 * Screenshots (not checked in): test-results/screenshots/filing-*.png.
 */
import { existsSync, mkdtempSync, readFileSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { expect, test, type Locator, type Page } from "@playwright/test";
import { DEVHOST, OUT, openKernel, rpc, startHost, stopHost, type Host } from "./kernel-host";

test.use({ viewport: { width: 1440, height: 900 }, locale: "en-US" });
test.describe.configure({ mode: "serial" });
test.setTimeout(180_000);
test.use({ actionTimeout: 20_000 });

let h: Host;
let base: string;

test.beforeAll(async () => {
  test.skip(!existsSync(DEVHOST), `onedesk-devhost not built at ${DEVHOST}`);
  base = realpathSync(mkdtempSync(path.join(tmpdir(), "od-filing-")));
  h = await startHost(path.join(base, "w"));
});
test.afterAll(async () => {
  if (h) await stopHost(h);
  if (base) rmSync(base, { recursive: true, force: true });
});

const I = "org.onedesk.inbox";
type Node = { key: string; label: string };
const shot = (page: Page, name: string) => page.screenshot({ path: path.join(OUT, `filing-${name}.png`) });
const action = (page: Page, name: string) => page.locator(".od-titlebar__actions").getByRole("button", { name, exact: true });
async function make(page: Page, kind: string, changes: Record<string, unknown>): Promise<string> {
  return (await rpc<{ page: { resourceId: string } }>(page, h, "page.save", { target: `new:${kind}`, changes })).page.resourceId;
}
/** Opens a resource by its name in the tree (`last`: the deepest of the same name — a voucher below its filing). */
async function open(page: Page, name: string, last = false) {
  await page.getByRole("button", { name: "Expand all" }).first().click();
  const items = page.getByRole("treeitem", { name, exact: true });
  await (last ? items.last() : items.first()).click();
  await expect(page.getByRole("heading", { level: 1, name })).toBeVisible({ timeout: 15_000 });
}
const kids = async (page: Page, parent: string) => (await rpc<{ nodes: Node[] }>(page, h, "tree.children", { tree: "resources", parent })).nodes;

/** A small but real PDF: what the kernel recognizes by its first bytes. */
const PDF = "%PDF-1.4\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n2 0 obj << /Type /Pages /Kids [] /Count 0 >> endobj\ntrailer << /Root 1 0 R >>\n%%EOF\n";

/** Drops a file on an element, as the system would. */
async function drop(target: Locator, text: string, name: string, type: string) {
  await target.evaluate(
    (el, { text, name, type }) => {
      const dt = new DataTransfer();
      dt.items.add(new File([text], name, { type }));
      el.dispatchEvent(new DragEvent("drop", { bubbles: true, cancelable: true, dataTransfer: dt }));
    },
    { text, name, type },
  );
}

let inbox = "";
let book = "";

test("register a bill from a PDF file: the filing opens, not signed, from the file", async ({ page }) => {
  await openKernel(page, h);
  inbox = await make(page, `${I}:inbox`, { name: "Letters received" });
  book = await make(page, "org.onedesk.book:book", { name: "Bills" });
  await page.reload();
  await open(page, "Letters received");
  // Only the list until asked for: “Register a voucher…” opens the form above it; “Cancel” closes it, emptied.
  await expect(page.getByRole("group", { name: "Originals" })).toHaveCount(0);
  await expect(action(page, "Register")).toHaveCount(0);
  await action(page, "Register a voucher…").click();
  await expect(page.getByText("Register a voucher", { exact: true })).toBeVisible();
  await page.getByRole("textbox", { name: "Issuer" }).fill("Someone");
  await action(page, "Cancel").click();
  await expect(page.getByRole("group", { name: "Originals" })).toHaveCount(0);
  await expect(action(page, "Register a voucher…")).toBeVisible();
  await action(page, "Register a voucher…").click();
  await expect(page.getByRole("textbox", { name: "Issuer" })).toHaveValue("");
  await expect(action(page, "Register a voucher…")).toHaveCount(0);
  const zone = page.getByRole("group", { name: "Originals" });
  await drop(zone, PDF, "power-2026-12.pdf", "application/pdf");
  await expect(page.getByText("power-2026-12.pdf", { exact: true })).toBeVisible();
  await expect(page.getByText(/^PDF · /)).toBeVisible();
  await page.getByRole("textbox", { name: "Issuer" }).fill("City Power");
  await page.getByRole("textbox", { name: "Number" }).fill("E-2026-12");
  await page.getByRole("textbox", { name: "Amount" }).fill("86.40");
  await page.getByRole("textbox", { name: "Currency" }).fill("CNY");
  await shot(page, "form");
  await action(page, "Register").click();
  // The filing opens by itself.
  await expect(page.getByRole("heading", { level: 1, name: "City Power E-2026-12" })).toBeVisible({ timeout: 15_000 });
  await expect(page.getByText(/Not signed · Registered by me from the file power-2026-12\.pdf/)).toBeVisible();
  await expect(page.getByText(/Number: E-2026-12/).first()).toBeVisible();
  await expect(page.getByText(`Received no. ${new Date().getFullYear()}-0001`)).toBeVisible();
  await shot(page, "letter");
});

test("the register: from me, not signed, with the bill's facts; the form closed again", async ({ page }) => {
  await openKernel(page, h);
  await open(page, "Letters received");
  await expect(page.getByRole("group", { name: "Originals" })).toHaveCount(0);
  await expect(action(page, "Register a voucher…")).toBeVisible();
  const row = page.getByRole("row").filter({ hasText: "City Power E-2026-12" });
  await expect(row).toContainText("Me (registered, not signed)");
  await expect(row).toContainText("86.40 CNY");
  await expect(row).toContainText("Kept");
  // 书-29 (D588): its 收文号, first in the row; worked out by the register, the same on the letter.
  const no = `${new Date().getFullYear()}-0001`;
  await expect(page.getByRole("columnheader", { name: "Reg. no." })).toBeVisible();
  await expect(row.getByRole("cell").first()).toHaveText(no);
  await page.screenshot({ path: path.join(OUT, "s6-12-register.png") });
  // Fixed for good (D589): deleted, its row stays with its number; back from the recycle bin, the same number.
  const filing = (await kids(page, inbox))[0]!.key;
  await rpc(page, h, "resource.delete", { id: filing });
  const gone = page.getByRole("row").filter({ hasText: "Deleted" });
  await expect(gone).toBeVisible({ timeout: 15_000 });
  await expect(gone.getByRole("cell").first()).toHaveText(no);
  await page.screenshot({ path: path.join(OUT, "s6-12-deleted.png") });
  await rpc(page, h, "resource.undelete", { id: filing });
  await expect(row.getByRole("cell").first()).toHaveText(no, { timeout: 15_000 });
  await expect(page.getByRole("row").filter({ hasText: "Deleted" })).toHaveCount(0);
  await expect(page.getByText("power-2026-12.pdf")).toHaveCount(0);
  await shot(page, "register");
});

test("the voucher: its original listed, saved as a file; filed into a book, still a read-only copy", async ({ page }) => {
  await openKernel(page, h);
  const filing = (await kids(page, inbox))[0]!;
  const voucher = (await kids(page, filing.key))[0]!;
  await open(page, voucher.label, true);
  await expect(page.getByText("Not signed", { exact: true })).toBeVisible();
  await expect(page.getByText("power-2026-12.pdf", { exact: true })).toBeVisible();
  const download = page.waitForEvent("download");
  await page.getByRole("button", { name: "Save as…: power-2026-12.pdf" }).click();
  const d = await download;
  expect(d.suggestedFilename()).toBe("power-2026-12.pdf");
  expect(readFileSync((await d.path())!, "utf8")).toBe(PDF);
  await shot(page, "voucher");

  // File it into “Bills” from the filing.
  await rpc(page, h, "page.save", { target: `resource:${filing.key}`, changes: { "body.fileTo": book } });
  await page.reload();
  await open(page, filing.label);
  await action(page, "File").click();
  await expect(page.getByText(/filed into “Bills”/).first()).toBeVisible({ timeout: 15_000 });
  expect((await kids(page, book)).map((n) => n.label)).toContain(voucher.label);
  await page.reload();
  await open(page, voucher.label, true);
  await expect(page.getByText("power-2026-12.pdf", { exact: true })).toBeVisible();
  await expect(page.getByRole("button", { name: "Remove: power-2026-12.pdf" })).toHaveCount(0);
  await shot(page, "filed");
});
