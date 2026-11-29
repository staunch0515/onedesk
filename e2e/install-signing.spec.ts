/**
 * Stage 1 (D-5, design §4.7, §4.10) against the REAL kernel: what the install confirmation says about a package's
 * signature. Three packages in a folder the plugin market may read: one signed (by a key made here, in memory), one
 * changed after it was signed, one never signed. Screenshots: test-results/screenshots/install-signing-*.png.
 */
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { createHash, generateKeyPairSync, sign } from "node:crypto";
import { tmpdir } from "node:os";
import path from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { DEVHOST, OUT, ROOT, openKernel, rpc, startHost, stopHost, type Host } from "./kernel-host";
// @ts-ignore plain JS module, no types
import { packageEntries, zip } from "../scripts/plugin-tool.mjs";

test.use({ viewport: { width: 1280, height: 800 }, locale: "en-US" });
test.describe.configure({ mode: "serial" });
test.setTimeout(150_000);

const HELLO_DIR = path.join(ROOT, "e2e/fixtures/market/com.example.hello/0.1.0");
const MARKET_ID = "org.onedesk.distribution"; // stage 3: the local market is part of the release plugin (插-30)

let host: Host;
let base: string;
let pkgs: string;

const sha256 = (b: Buffer | string) => createHash("sha256").update(b).digest("hex");
const { publicKey, privateKey } = generateKeyPairSync("ed25519");
const publicHex = (publicKey.export({ format: "der", type: "spki" }) as Buffer).subarray(-32).toString("hex");
const fingerprint = createHash("sha256").update(Buffer.from(publicHex, "hex")).digest("hex").slice(0, 32).toUpperCase().match(/.{4}/g)!.join(" ");

/** A copy of the hello package as `<id>@<version>`, signed (spec §15.4) when asked, with `after` applied last. */
function make(id: string, version: string, signed: boolean, after?: (dir: string) => void): string {
  const dir = path.join(base, `src-${id}-${version}`);
  cpSync(HELLO_DIR, dir, { recursive: true });
  const m = JSON.parse(readFileSync(path.join(dir, "manifest.json"), "utf8"));
  writeFileSync(path.join(dir, "manifest.json"), JSON.stringify({ ...m, id, version }, null, 2));
  if (signed) {
    const files = (packageEntries(dir) as [string, string][]).filter(([n]) => n !== "signature.json");
    const message = ["onedesk-plugin/1", id, version, ...files.map(([n, f]) => `${n} ${sha256(readFileSync(f))}`)].join("\n");
    const signature = sign(null, Buffer.from(message), privateKey).toString("hex");
    writeFileSync(path.join(dir, "signature.json"), JSON.stringify({ format: 1, publisher: "Example Press", publicKey: publicHex, fingerprint, signature }, null, 2));
  }
  after?.(dir);
  const entries = (packageEntries(dir) as [string, string][]).map(([n, f]) => [n, readFileSync(f)]);
  const out = path.join(pkgs, `${id}-${version}.odplugin`);
  writeFileSync(out, zip(entries));
  return out;
}

test.beforeAll(async () => {
  test.skip(!existsSync(DEVHOST), `onedesk-devhost not built at ${DEVHOST}`);
  base = realpathSync(mkdtempSync(path.join(tmpdir(), "od-signing-")));
  pkgs = path.join(base, "packages");
  mkdirSync(pkgs);
  make("com.example.signed", "0.1.0", true);
  make("com.example.changed", "0.1.0", true, (d) => writeFileSync(path.join(d, "main.js"), readFileSync(path.join(d, "main.js"), "utf8") + "\n// changed\n"));
  make("net.example.plain", "0.1.0", false);
  host = await startHost(path.join(base, "data"));
});
test.afterAll(async () => {
  if (host) await stopHost(host);
  if (base) rmSync(base, { recursive: true, force: true });
});

const call = <T = unknown>(page: Page, method: string, params: unknown = null) => rpc<T>(page, host, method, params);
const shot = async (page: Page, name: string) => {
  await page.mouse.move(640, 2);
  await page.waitForTimeout(400);
  await page.screenshot({ path: path.join(OUT, `install-signing-${name}.png`) });
};
const sideTab = (page: Page, name: string) => page.getByRole("navigation", { name: "Views" }).getByRole("button", { name, exact: true });

async function openDialogFor(page: Page, id: string) {
  const row = page.getByRole("row", { name: new RegExp(id) });
  await row.click();
  await page.getByRole("button", { name: "Get", exact: true }).click();
  return page.getByRole("dialog");
}

test("the confirmation names the signer, refuses a changed package, and marks an unsigned one", async ({ page }) => {
  await page.goto("/workbench.html?reset&quiet");
  await call(page, "plugin.grantFolder", { plugin: MARKET_ID, path: pkgs });
  await openKernel(page, host);
  await sideTab(page, "Market").click();
  await page.locator("[data-tree-key]", { hasText: "All" }).first().dblclick();

  // Signed by a publisher nobody here knows: its own name, the fingerprint to compare, the first of this publisher.
  let dialog = await openDialogFor(page, "com.example.signed");
  await expect(dialog).toContainText("Publisher: Example Press (not checked");
  await expect(dialog).toContainText(fingerprint);
  await expect(dialog).toContainText("The first version of this plugin from this publisher.");
  await shot(page, "signed");
  await dialog.getByRole("button", { name: "Install", exact: true }).click();
  await expect(dialog).toHaveCount(0);
  await expect.poll(async () => (await call<{ versions: { version: string; signing?: { status: string } }[] }>(page, "plugin.get", { plugin: "com.example.signed" })).versions[0]?.signing?.status).toBe("valid");

  // Changed after signing: refused, Install not available.
  dialog = await openDialogFor(page, "com.example.changed");
  await expect(dialog).toContainText("This package was changed after it was signed");
  await expect(dialog.getByRole("button", { name: "Install", exact: true })).toBeDisabled();
  await shot(page, "changed");
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await expect(dialog).toHaveCount(0);

  // Never signed (the market comes with OneDesk, so it may still ask): a warning of its own. (After a request that
  // ended without an install, the same plugin waits 30 s before asking again, D349.)
  await page.waitForTimeout(31_000);
  dialog = await openDialogFor(page, "net.example.plain");
  await expect(dialog).toContainText("Not signed.");
  await expect(dialog).toContainText("Every later version of this plugin will need your confirmation.");
  await shot(page, "unsigned");
  await dialog.getByRole("button", { name: "Cancel" }).click();
});
