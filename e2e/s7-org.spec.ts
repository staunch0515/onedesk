/**
 * Stage 7 §13 (D740, D849) against the REAL kernel, two workspaces (two devhosts): Ann holds the seal of “Acme” and,
 * under Settings → My identity, gives Bo (a contact) a membership as accountant and saves it as a file; Bo takes it
 * and is a member who may keep Acme's books; Ann revokes it and the list says from when.
 * Screenshots (not checked in): test-results/screenshots/s7-org-*.png.
 */
import { existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { DEVHOST, OUT, openKernel, rpc, startHost, stopHost, type Host } from "./kernel-host";

test.use({ viewport: { width: 1440, height: 900 }, locale: "en-US" });
test.describe.configure({ mode: "serial" });
test.setTimeout(240_000);

let a: Host;
let b: Host;
let base: string;
let out: string;

test.beforeAll(async () => {
  test.skip(!existsSync(DEVHOST), `onedesk-devhost not built at ${DEVHOST}`);
  base = realpathSync(mkdtempSync(path.join(tmpdir(), "od-s7-org-")));
  a = await startHost(path.join(base, "a"));
  b = await startHost(path.join(base, "b"));
  out = path.join(base, "out");
  mkdirSync(out, { recursive: true });
});
test.afterAll(async () => {
  if (a) await stopHost(a);
  if (b) await stopHost(b);
  if (base) rmSync(base, { recursive: true, force: true });
});

const shot = (page: Page, name: string) => page.screenshot({ path: path.join(OUT, `s7-org-${name}.png`) });
async function settings(page: Page, item: string) {
  await page.getByRole("button", { name: "Settings" }).first().click();
  await page.getByRole("menuitem", { name: item }).click();
}
async function typePath(page: Page, file: string) {
  await page.getByRole("textbox", { name: "File path" }).fill(file);
  await page.getByRole("button", { name: "Use", exact: true }).click();
}

const memberFile = () => path.join(out, "bo.odmember.json");

test("Ann gives Bo a membership of Acme; Bo takes it; Ann revokes it", async ({ browser }) => {
  const pa = await browser.newPage();
  const pb = await browser.newPage();
  await openKernel(pa, a);
  await openKernel(pb, b);
  await rpc(pa, a, "app.identityCreate", { name: "Ann" });
  await rpc(pb, b, "app.identityCreate", { name: "Bo" });
  await rpc(pa, a, "app.orgCreate", { name: "Acme" });
  // Bo's card in Ann's contacts.
  const boCard = path.join(out, "bo.odid");
  await rpc(pb, b, "app.identityExportCard", { path: boCard });
  await rpc(pa, a, "contact.importCard", { path: boCard });

  // Ann: Acme's members — give Bo a membership as accountant, saved as a file.
  await settings(pa, "My identity");
  await pa.getByRole("button", { name: "Give someone a membership…" }).click();
  const d = pa.getByRole("dialog", { name: "A membership of Acme" });
  await expect(d).toBeVisible();
  await d.getByRole("combobox").first().click();
  await pa.getByRole("option", { name: "Bo" }).click();
  await d.getByRole("textbox", { name: "Title" }).fill("Accountant");
  await shot(pa, "give");
  await d.getByRole("button", { name: "Sign and save…" }).click();
  await typePath(pa, memberFile());
  await expect.poll(() => existsSync(memberFile()), { timeout: 15_000 }).toBe(true);
  expect(JSON.parse(readFileSync(memberFile(), "utf8")).format).toBe("onedesk-member-file/1");
  await expect(pa.getByRole("cell", { name: "Accountant" })).toBeVisible({ timeout: 15_000 });
  await shot(pa, "members");

  // Bo: takes it; Acme is listed with what he may do in its name.
  await settings(pb, "My identity");
  await pb.getByRole("button", { name: "Take a membership…" }).click();
  await typePath(pb, memberFile());
  await expect(pb.getByText("Acme", { exact: true })).toBeVisible({ timeout: 15_000 });
  await expect(pb.getByText(/You are a member: .*keeping its books/)).toBeVisible();
  await shot(pb, "member");

  // Ann revokes it.
  await pa.getByRole("button", { name: "Revoke", exact: true }).click();
  await pa.getByRole("dialog").getByRole("button", { name: "Revoke", exact: true }).click();
  await expect(pa.getByText(/^Revoked from/)).toBeVisible({ timeout: 15_000 });
  await shot(pa, "revoked");
});
