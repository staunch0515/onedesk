/**
 * Stage 6 §10 (D578) against the REAL kernel and the real runbook and inbox plugins, two workspaces (two devhosts): the
 * teacher sends a letter with a deadline; the student takes it, makes a schedule (a line every day at the reminder hour,
 * deadlines from the inbox), gives it an environment and saves: it says when it wakes next, and the letter's deadline is
 * among this week's. Then the student's clock is moved to just after that hour, the day before the deadline: the alarm
 * rings by itself and the reminders come up as notices.
 * Screenshots (not checked in): test-results/screenshots/s6-8-*.png.
 */
import { existsSync, mkdirSync, mkdtempSync, readdirSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { DEVHOST, OUT, openKernel, rpc, startHost, stopHost, type Host } from "./kernel-host";

test.use({ viewport: { width: 1440, height: 900 }, locale: "en-US" });
test.describe.configure({ mode: "serial" });
test.setTimeout(240_000);
test.use({ actionTimeout: 20_000 });

let a: Host;
let b: Host;
let base: string;
let outA: string;
let clock: string;

test.beforeAll(async () => {
  test.skip(!existsSync(DEVHOST), `onedesk-devhost not built at ${DEVHOST}`);
  base = realpathSync(mkdtempSync(path.join(tmpdir(), "od-s6s-")));
  clock = path.join(base, "clock-shift");
  writeFileSync(clock, "0");
  a = await startHost(path.join(base, "a"));
  b = await startHost(path.join(base, "b"), { ONEDESK_TEST_HOOKS: "1", ONEDESK_TEST_CLOCK_FILE: clock });
  outA = path.join(base, "outA");
  mkdirSync(outA, { recursive: true });
});
test.afterAll(async () => {
  if (a) await stopHost(a);
  if (b) await stopHost(b);
  if (base) rmSync(base, { recursive: true, force: true });
});

const I = "org.onedesk.inbox";
const X = "org.onedesk.exercise";
const s6 = (page: Page, name: string) => page.screenshot({ path: path.join(OUT, `s6-8-${name}.png`) });
const info = (page: Page) => page.getByRole("complementary", { name: "Info" });
async function make(page: Page, h: Host, kind: string, parent: string | null, changes: Record<string, unknown>): Promise<string> {
  const target = parent ? `new:${kind}?parent=${parent}` : `new:${kind}`;
  return (await rpc<{ page: { resourceId: string } }>(page, h, "page.save", { target, changes })).page.resourceId;
}
async function open(page: Page, name: string) {
  await page.getByRole("button", { name: "Expand all" }).first().click();
  await page.getByRole("treeitem", { name, exact: true }).first().click();
  await expect(page.getByRole("heading", { level: 1, name })).toBeVisible({ timeout: 15_000 });
}
const pad = (n: number) => String(n).padStart(2, "0");
const day = (d: Date) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;

/** The reminder hour: the next whole hour at least two hours away, so nothing rings while the page is being set up. */
const ring = new Date();
ring.setHours(ring.getHours() + 2, 0, 0, 0);
const HOUR = `${pad(ring.getHours())}:00`;
/** The deadline: the day after the ring, so the ring is “one day before”. */
const due = new Date(ring);
due.setDate(due.getDate() + 1);
const DUE = day(due);

test("the teacher sends a letter with a deadline; the student takes it", async ({ page }) => {
  await openKernel(page, a);
  await rpc(page, a, "app.identityCreate", { name: "Teacher Zhang" });
  await rpc(page, a, "app.identityExportCard", { path: path.join(base, "zhang.odid") });
  await rpc(page, a, "plugin.grantFolder", { plugin: I, path: outA });
  await openKernel(page, b);
  await rpc(page, b, "app.identityCreate", { name: "Li Ming" });
  await rpc(page, b, "app.identityExportCard", { path: path.join(base, "li.odid") });
  const zhang = (await rpc<{ id: string }>(page, b, "contact.importCard", { path: path.join(base, "zhang.odid") })).id;
  await rpc(page, b, "contact.setChecked", { id: zhang, checked: true });
  await make(page, b, `${I}:inbox`, null, { name: "Letters received" });

  await openKernel(page, a);
  const toB = (await rpc<{ id: string }>(page, a, "contact.importCard", { path: path.join(base, "li.odid") })).id;
  await rpc(page, a, "contact.setChecked", { id: toB, checked: true });
  const quiz = await make(page, a, `${X}:test`, null, { name: "Unit 2 quiz", "body.timing": "submit" });
  await make(page, a, `${X}:question`, quiz, { name: "Times", "body.type": "fill", "body.stem": "6 × 7 = {{?}}", "body.answers": "42", "body.rule": "number" });
  const outbox = await make(page, a, `${I}:outbox`, null, { name: "Letters sent" });
  await make(page, a, `${I}:sent`, outbox, { name: "Homework 2", "body.subject": "Homework 2", "body.due": DUE, "body.to": [{ who: toB }], "body.pages": [{ page: quiz, task: "answer" }] });
  await page.reload();
  await open(page, "Homework 2");
  await page.locator(".od-titlebar__actions").getByRole("button", { name: "Send…", exact: true }).click();
  await expect.poll(() => readdirSync(outA).filter((f) => f.endsWith(".odletter")), { timeout: 30_000 }).toEqual(["Homework 2.odletter"]);

  await openKernel(page, b);
  await page.getByRole("button", { name: "Settings" }).first().click();
  await page.getByRole("menuitem", { name: "Import file…" }).click();
  await page.getByRole("textbox", { name: "Package file" }).fill(path.join(outA, "Homework 2.odletter"));
  await page.getByRole("button", { name: "Look inside" }).click();
  const dialog = page.getByRole("dialog", { name: /Letter: Homework 2/ });
  await expect(dialog).toContainText(`Due: ${DUE}`, { timeout: 15_000 });
  await dialog.getByRole("button", { name: "Take it" }).click();
  await expect(page.getByText(/What is asked of you/)).toBeVisible({ timeout: 15_000 });
});

test("the student makes a schedule: a line every day, deadlines from the inbox; saved, it says when it wakes", async ({ page }) => {
  await openKernel(page, b);
  await page.getByRole("button", { name: "New", exact: true }).first().click();
  await page.getByRole("menuitem", { name: "Schedule", exact: true }).click();
  await info(page).getByRole("textbox", { name: "Name" }).fill("My day");
  // Unsaved: only Save (where it wakes is chosen once it is saved).
  await expect(page.getByRole("button", { name: "Wake on this computer" })).toHaveCount(0);

  await page.getByRole("button", { name: "Add a line" }).click();
  await page.getByRole("combobox", { name: "How often" }).click();
  await page.getByRole("option", { name: "Every day" }).click();
  await page.getByRole("textbox", { name: "Time" }).fill(HOUR);
  await page.getByRole("textbox", { name: "Remind me" }).fill("Look at the letters");
  await page.getByRole("button", { name: "Remind me of deadlines from" }).or(page.getByRole("combobox", { name: "Remind me of deadlines from" })).click();
  await page.getByRole("menuitemcheckbox", { name: "Letters" }).click();
  await page.keyboard.press("Escape");
  await page.getByRole("textbox", { name: "Reminders at" }).fill(HOUR);
  await page.keyboard.press("ControlOrMeta+s");
  // Without an environment it does not wake: the page says so; one chosen in the Info panel, saved again, it does.
  await expect(page.getByText(/no environment, so it will not wake/)).toBeVisible({ timeout: 15_000 });
  await info(page).getByRole("combobox", { name: "Default environment" }).click();
  await page.getByRole("option", { name: /Default/ }).first().click();
  await page.keyboard.press("ControlOrMeta+s");
  await expect(page.getByText(/Wakes next (today|tomorrow) \d\d:00, on this computer\./)).toBeVisible({ timeout: 15_000 });
  // The letter's deadline is among this week's, from the inbox.
  const week = page.getByRole("row", { name: new RegExp(`due ${DUE} Answer: Homework 2`) });
  await expect(week).toBeVisible({ timeout: 15_000 });
  // The daily line once, under “Routine” (not a line a day among the deadlines).
  await expect(page.getByRole("row", { name: new RegExp(`Every day ${HOUR}, next (today|tomorrow) Look at the letters`) })).toHaveCount(1);
  await expect(page.getByRole("row", { name: /^(today|tomorrow|\d{4}-\d\d-\d\d) \d\d:00 Look at the letters/ })).toHaveCount(0);
  await s6(page, "1-schedule");
  await week.scrollIntoViewIfNeeded();
  await s6(page, "2-this-week");
});

test("the day before the deadline, at the hour: the alarm rings by itself and the reminders come up", async ({ page }) => {
  await openKernel(page, b);
  await open(page, "My day");
  // Just after the hour (within the five minutes that still count as on time).
  writeFileSync(clock, String(ring.getTime() - Date.now() + 2_000));
  const notices = page.locator(".od-toast-viewport");
  await expect(notices.getByText("Look at the letters")).toBeVisible({ timeout: 30_000 });
  await expect(notices.getByText(`Deadline: Answer: Homework 2 (due ${DUE})`)).toBeVisible({ timeout: 15_000 });
  // The open page is drawn again: the alarm is set for the next day.
  await expect(page.getByText(/Wakes next tomorrow \d\d:00, on this computer\./)).toBeVisible({ timeout: 15_000 });
  await s6(page, "3-rung");
});
