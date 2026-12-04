/**
 * Stage 6 §12.4 (D583) against the REAL kernel and the real book and git plugins, with the system's git: a readable
 * mirror of a book in a git repository. Written out twice with one field changed between: the second commit changes
 * only that page's data file and the Markdown, one line each; a file of the user's own in the folder is never touched.
 * The repository reads without OneDesk (`git show`).
 * Screenshots (not checked in): test-results/screenshots/s6-10-*.png.
 */
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { DEVHOST, OUT, openKernel, rpc, startHost, stopHost, type Host } from "./kernel-host";

test.use({ viewport: { width: 1440, height: 900 }, locale: "en-US" });
test.describe.configure({ mode: "serial" });
test.setTimeout(180_000);
test.use({ actionTimeout: 20_000 });

let h: Host;
let base: string;
let repo: string;
const ids: Record<string, string> = {};

const gitOk = (() => {
  try {
    execFileSync("git", ["--version"]);
    return true;
  } catch {
    return false;
  }
})();
const git = (...args: string[]) => execFileSync("git", args, { cwd: repo, encoding: "utf8" });

test.beforeAll(async () => {
  test.skip(!existsSync(DEVHOST), `onedesk-devhost not built at ${DEVHOST}`);
  test.skip(!gitOk, "git is not on this computer");
  base = realpathSync(mkdtempSync(path.join(tmpdir(), "od-s6m-")));
  h = await startHost(path.join(base, "a"));
  repo = path.join(base, "mirror");
  mkdirSync(repo, { recursive: true });
  git("init", "--quiet");
  git("config", "user.name", "Ann");
  git("config", "user.email", "ann@example.com");
  writeFileSync(path.join(repo, "README.txt"), "My own notes about this mirror.\n");
});
test.afterAll(async () => {
  if (h) await stopHost(h);
  if (base) rmSync(base, { recursive: true, force: true });
});

const B = "org.onedesk.book";
const G = "org.onedesk.box.git";
const s6 = (page: Page, name: string) => page.screenshot({ path: path.join(OUT, `s6-10-${name}.png`) });
async function make(page: Page, kind: string, parent: string | null, changes: Record<string, unknown>): Promise<string> {
  const target = parent ? `new:${kind}?parent=${parent}` : `new:${kind}`;
  return (await rpc<{ page: { resourceId: string } }>(page, h, "page.save", { target, changes })).page.resourceId;
}
async function open(page: Page, name: string) {
  await page.getByRole("button", { name: "Expand all" }).first().click();
  await page.getByRole("treeitem", { name, exact: true }).first().click();
  await expect(page.getByRole("heading", { level: 1, name })).toBeVisible({ timeout: 15_000 });
}
async function writeOut(page: Page) {
  await page.locator(".od-titlebar__actions").getByRole("button", { name: "Write out", exact: true }).click();
  await expect(page.getByText(/Wrote \d+ files to/).first()).toBeVisible({ timeout: 60_000 });
}

test("a mirror of a book: written out into the repository and recorded", async ({ page }) => {
  await openKernel(page, h);
  await rpc(page, h, "plugin.grantFolder", { plugin: G, path: repo });
  ids.book = await make(page, `${B}:book`, null, { name: "Maths" });
  ids.one = await make(page, `${B}:page`, ids.book, { name: "Lesson one", "body.text": "Triangles have three sides." });
  await make(page, `${B}:page`, ids.book, { name: "Lesson two", "body.text": "Squares have four." });
  await make(page, `${G}:mirror`, null, { name: "Maths mirror", "body.book": ids.book, "body.folder": repo, "body.mode": "commit", "body.withData": true });
  await page.reload();
  await open(page, "Maths mirror");
  await expect(page.getByRole("combobox", { name: "Book" })).toContainText("Maths");
  await writeOut(page);
  await expect(page.getByText("Recorded in git.").first()).toBeVisible();
  await s6(page, "3-mirror");

  expect(git("log", "--format=%an|%s").trim()).toMatch(/^Ann\|“Maths” · written out \d{4}-\d\d-\d\d \d\d:\d\d$/);
  const md = readFileSync(path.join(repo, "Maths.md"), "utf8");
  expect(md).toContain("Triangles have three sides.");
  const data = JSON.parse(readFileSync(path.join(repo, "data", `${ids.one}.json`), "utf8"));
  expect(data).toMatchObject({ id: ids.one, kind: `${B}:page`, parent: ids.book, name: "Lesson one", body: { text: "Triangles have three sides." } });
  expect(JSON.parse(readFileSync(path.join(repo, ".onedesk-mirror.json"), "utf8")).files).toContain(`data/${ids.one}.json`);
  expect(readFileSync(path.join(repo, "README.txt"), "utf8")).toBe("My own notes about this mirror.\n");
});

test("written out again after one field changed: the commit changes that line only", async ({ page }) => {
  await openKernel(page, h);
  await rpc(page, h, "page.save", { target: `resource:${ids.one}`, changes: { "body.text": "Triangles have exactly three sides." } });
  await page.reload();
  await open(page, "Maths mirror");
  await writeOut(page);
  await expect(page.getByText("Recorded in git.").first()).toBeVisible();
  expect(git("rev-list", "--count", "HEAD").trim()).toBe("2");
  const changed = git("show", "--format=", "--numstat", "HEAD").trim().split("\n").map((l) => l.split("\t"));
  expect(changed.map((c) => c[2]).sort()).toEqual(["Maths.md", `data/${ids.one}.json`].sort());
  for (const [added, removed] of changed) expect([added, removed]).toEqual(["1", "1"]);
  const diff = git("show", "--format=", "HEAD", "--", `data/${ids.one}.json`);
  expect(diff).toContain('-    "text": "Triangles have three sides."');
  expect(diff).toContain('+    "text": "Triangles have exactly three sides."');
  expect(readFileSync(path.join(repo, "README.txt"), "utf8")).toBe("My own notes about this mirror.\n");

  // Nothing changed: no new commit.
  await writeOut(page);
  await expect(page.getByText("Nothing changed since the last time: no new commit.").first()).toBeVisible();
  expect(git("rev-list", "--count", "HEAD").trim()).toBe("2");
  await s6(page, "4-mirror-again");
});
