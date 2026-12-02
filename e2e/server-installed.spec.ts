/**
 * Stage 4.5 a7: an INSTALLED web host (`deploy/linux/install.sh`, docs/manual/server.md), reached the way people reach
 * it — through its reverse proxy, at its address. Skipped unless ONEDESK_INSTALLED_URL names one:
 *
 *   ONEDESK_INSTALLED_URL=https://desk.example.com         the address people open
 *   ONEDESK_INSTALLED_REGISTRY=https://…                    the registry the computers use (default: <url>/registry)
 *   ONEDESK_INSTALLED_ADMIT='ssh host sudo runuser -u onedesk -- /opt/onedesk/onedesk-server admin {op} {number} --data /srv/onedesk'
 *                                                           how to run an admin command there ({op}: add, remove, online)
 *   ONEDESK_INSTALLED_INSECURE=1                            accept a self-signed certificate (a trial proxy only)
 *
 * Two people (two computers here, each a new identity at that registry) sign in at the same time, each into their own
 * folder; the administrator sees both online, takes one off the list, and that one cannot get back in while the other
 * still can. Screenshots: test-results/screenshots/installed-*.png.
 */
import { execSync } from "node:child_process";
import { mkdirSync, mkdtempSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { expect, test, type Browser, type Page } from "@playwright/test";
import { OUT, rpc, startHost, stopHost, type Host } from "./kernel-host";

const SITE = (process.env.ONEDESK_INSTALLED_URL ?? "").replace(/\/+$/, "");
const REGISTRY = process.env.ONEDESK_INSTALLED_REGISTRY ?? `${SITE}/registry`;
const ADMIT = process.env.ONEDESK_INSTALLED_ADMIT ?? "";

test.use({ viewport: { width: 1280, height: 860 }, locale: "en-US", ignoreHTTPSErrors: process.env.ONEDESK_INSTALLED_INSECURE === "1" });
test.describe.configure({ mode: "serial" });
test.setTimeout(240_000);

type Person = { computer: Host; number: string; name: string };
let base = "";
const people: Person[] = [];

const admin = (op: string, number = "") => execSync(ADMIT.replaceAll("{op}", op).replaceAll("{number}", number), { encoding: "utf8" });

const shot = async (page: Page, name: string) => {
  await page.waitForTimeout(400);
  await page.screenshot({ path: path.join(OUT, `installed-${name}.png`) });
};

async function newPerson(browser: Browser, name: string): Promise<Person> {
  const computer = await startHost(path.join(base, name), { ONEDESK_REGISTRY: REGISTRY });
  const page = await browser.newPage();
  await page.goto("/workbench.html?quiet");
  await rpc(page, computer, "app.identityCreate", { name, deviceName: `${name}'s Mac` });
  const number = (await rpc<{ person: { number: string } }>(page, computer, "app.identity", {})).person.number;
  await page.close();
  return { computer, number, name };
}

async function signIn(browser: Browser, p: Person): Promise<Page> {
  const ctx = await browser.newContext({ locale: "en-US", viewport: { width: 1280, height: 860 }, ignoreHTTPSErrors: process.env.ONEDESK_INSTALLED_INSECURE === "1" });
  const page = await ctx.newPage();
  await page.goto(SITE);
  await expect(page.getByRole("heading", { name: /^Sign in to / })).toBeVisible();
  await page.getByRole("textbox", { name: "Your identity number" }).fill(p.number);
  await page.getByRole("button", { name: "Ask my computer" }).click();
  await expect(page.getByRole("heading", { name: "Approve this browser on your computer" })).toBeVisible();
  const check = (await page.locator(".od-sign-in__code").textContent())!.trim();
  // On the person's computer: the request shows up; they compare the code and agree.
  await expect
    .poll(async () => (await rpc<Array<{ check: string }>>(page, p.computer, "app.loginRequests", {})).some((r) => r.check === check), { timeout: 30_000 })
    .toBe(true);
  const req = (await rpc<Array<{ check: string; device: string }>>(page, p.computer, "app.loginRequests", {})).find((r) => r.check === check)!;
  await rpc(page, p.computer, "app.loginApprove", { device: req.device, check });
  await expect(page.locator(".od-wb__topbar")).toBeVisible({ timeout: 60_000 });
  return page;
}

test.beforeAll(async ({ browser }) => {
  test.skip(!SITE, "ONEDESK_INSTALLED_URL is not set: no installed host to check");
  test.skip(!ADMIT, "ONEDESK_INSTALLED_ADMIT is not set: no way to let the test people in");
  base = realpathSync(mkdtempSync(path.join(tmpdir(), "od-installed-")));
  mkdirSync(OUT, { recursive: true });
  for (const name of ["Ann", "Bo"]) {
    const p = await newPerson(browser, name);
    admin("add", p.number);
    people.push(p);
  }
});

test.afterAll(async () => {
  for (const p of people) {
    try {
      admin("remove", p.number);
    } catch {
      // already taken off
    }
    await stopHost(p.computer);
  }
  if (base) rmSync(base, { recursive: true, force: true });
});

test("two people sign in at once, each into their own; one taken off the list cannot get back in", async ({ browser }) => {
  const [ann, bo] = people as [Person, Person];
  const healthz = await fetch(`${SITE}/healthz`).then((r) => r.json()).catch(() => null);
  if (process.env.ONEDESK_INSTALLED_INSECURE !== "1") expect(healthz).toEqual({ ok: true });

  const a = await signIn(browser, ann);
  await shot(a, "1-ann");
  const b = await signIn(browser, bo);
  await shot(b, "2-bo");

  // Each session is its own person's: the host says whose it is.
  const whoA = await a.evaluate(() => fetch("/api/session").then((r) => r.json()));
  const whoB = await b.evaluate(() => fetch("/api/session").then((r) => r.json()));
  expect(JSON.stringify(whoA)).toContain(ann.number);
  expect(JSON.stringify(whoB)).toContain(bo.number);
  expect(JSON.stringify(whoA)).not.toContain(bo.number);

  // The administrator sees both online.
  const online = admin("online");
  expect(online).toContain(ann.number);
  expect(online).toContain(bo.number);

  // Bo taken off the list: his page is stopped and a reload does not get him in; Ann carries on.
  admin("remove", bo.number);
  await b.reload();
  await expect(b.locator(".od-wb__topbar")).toHaveCount(0, { timeout: 30_000 });
  await shot(b, "3-bo-removed");
  await a.reload();
  await expect(a.locator(".od-wb__topbar")).toBeVisible({ timeout: 30_000 });
  await shot(a, "4-ann-still-in");
});
