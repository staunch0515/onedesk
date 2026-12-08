/**
 * Stage 7: what the user is told when a shared book refuses a change, takes changes back, or its host returns a change
 * of theirs. Against the demo data; the demo stands in for the other copies with a `od-mock-event` window event.
 */
import { expect, test, type Page } from "@playwright/test";

test.use({ locale: "en-US" });

async function open(page: Page) {
  await page.goto("/workbench.html?reset&quiet");
  await expect(page.getByRole("heading", { level: 1 }).first()).toBeVisible();
}

async function notice(page: Page, code: string, params: Record<string, unknown> = {}) {
  await page.evaluate(([c, p]) => window.dispatchEvent(new CustomEvent("od-mock-event", { detail: { topic: "journal.notice", payload: { code: c, params: p } } })), [code, params] as const);
}

test("a refused change, changes taken back, and a returned change are each shown, with the host's reason", async ({ page }) => {
  await open(page);
  await notice(page, "memberRefused", { unit: "u", writer: "w", seq: 3, why: "noRight" });
  await expect(page.getByText("Some changes to a shared book were not taken: its members page does not allow them.").first()).toBeVisible();
  await notice(page, "retracted", { unit: "u" });
  await expect(page.getByText(/no longer count; they are kept as a proposal to review/).first()).toBeVisible();
  await notice(page, "handedBack", { unit: "u", code: "noRight", text: "You may only propose changes in this book." });
  await expect(page.getByText("The host of a shared book returned a change of yours: You may only propose changes in this book.").first()).toBeVisible();
  await notice(page, "handedBack", { unit: "u" });
  await expect(page.getByText("The host of a shared book returned a change of yours.", { exact: true }).first()).toBeVisible();
});

test("several refusals at once make one notice with how many", async ({ page }) => {
  await open(page);
  for (let i = 0; i < 3; i++) await notice(page, "memberRefused", { unit: "u", writer: "w", seq: i, why: "noRight" });
  await expect(page.getByText(/were not taken: its members page does not allow them\. \(3 times\)/).first()).toBeVisible();
});
