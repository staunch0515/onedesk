/**
 * Stage 5 §26 (D553) against the REAL kernel and the real book plugin: while reading a book through its contents, the
 * reader selects words and highlights them, or writes a note on its own page; both are drawn on the words, stay after
 * a reload, open when clicked, and go under "Not found where they were" in My notes once the page's words change.
 * Screenshots (not checked in): test-results/screenshots/book-marks-*.png.
 */
import { existsSync, mkdtempSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { DEVHOST, OUT, openKernel, rpc, startHost, stopHost, type Host } from "./kernel-host";

test.use({ viewport: { width: 1440, height: 900 }, locale: "en-US" });
test.describe.configure({ mode: "serial" });
test.setTimeout(180_000);

let host: Host;
let base: string;

test.beforeAll(async () => {
  test.skip(!existsSync(DEVHOST), `onedesk-devhost not built at ${DEVHOST}`);
  base = realpathSync(mkdtempSync(path.join(tmpdir(), "od-marks-")));
  host = await startHost(path.join(base, "data"));
});
test.afterAll(async () => {
  if (host) await stopHost(host);
  if (base) rmSync(base, { recursive: true, force: true });
});

const B = "org.onedesk.book";
const call = <T = unknown>(page: Page, method: string, params: unknown = null) => rpc<T>(page, host, method, params);
type Node = { key: string; label: string };
const kids = async (page: Page, parent?: string) => (await call<{ nodes: Node[] }>(page, "tree.children", { tree: "resources", parent })).nodes;
const shot = (page: Page, name: string) => page.screenshot({ path: path.join(OUT, `book-marks-${name}.png`) });
const action = (page: Page, name: string) => page.locator(".od-titlebar__actions").getByRole("button", { name, exact: true });

async function make(page: Page, kind: string, parent: string | null, changes: Record<string, unknown>): Promise<string> {
  const target = parent ? `new:${kind}?parent=${parent}` : `new:${kind}`;
  const r = await call<{ page: { resourceId: string } }>(page, "page.save", { target, changes });
  return r.page.resourceId;
}

/** Selects `words` inside the reading area (as a reader dragging over them) and lets go of the mouse. */
async function select(page: Page, words: string) {
  await page.evaluate((w) => {
    for (const area of document.querySelectorAll<HTMLElement>("[data-od-marked]")) {
      const walker = document.createTreeWalker(area, NodeFilter.SHOW_TEXT);
      for (let n = walker.nextNode(); n; n = walker.nextNode()) {
        const at = (n as Text).data.indexOf(w);
        if (at < 0) continue;
        const r = document.createRange();
        r.setStart(n, at);
        r.setEnd(n, at + w.length);
        const sel = document.getSelection()!;
        sel.removeAllRanges();
        sel.addRange(r);
        area.dispatchEvent(new MouseEvent("mouseup", { bubbles: true }));
        return;
      }
    }
    throw new Error(`no "${w}" in the book`);
  }, words);
}

/** Opens the book and reads it through its contents (the cover's way in). */
async function read(page: Page) {
  await page.getByRole("treeitem", { name: "Fables", exact: true }).click();
  await page.getByRole("button", { name: /Start reading|Continue reading/ }).click();
  await expect(page.getByRole("navigation", { name: "Contents" })).toBeVisible({ timeout: 15_000 });
}

/** Opens a resource under the book from the tree (the book unfolded). */
async function openUnder(page: Page, name: string) {
  const b = page.getByRole("treeitem", { name: "Fables", exact: true });
  await b.click();
  if ((await b.getAttribute("aria-expanded")) !== "true") await page.keyboard.press("ArrowRight");
  await page.getByRole("treeitem", { name, exact: true }).click();
}

let book = "";
let chapter = "";

test("select words while reading: highlight them, write a note on its own page; both are drawn and stay", async ({ page }) => {
  await openKernel(page, host);
  book = await make(page, `${B}:book`, null, { name: "Fables" });
  await expect.poll(async () => (await kids(page, book)).length).toBe(2);
  chapter = await make(page, `${B}:page`, book, { name: "The fox", "body.text": "A hungry fox saw some grapes hanging high on a vine. He said they were sour." });
  await page.reload();
  await read(page);
  await expect(page.getByText("A hungry fox saw some grapes")).toBeVisible();

  // Nothing selected: the pen says so.
  await action(page, "Highlight").click();
  // Exactly: the screen-reader announcement of the same notice says "Notification …" around it.
  await expect(page.getByText("Select some words in the book first.", { exact: true })).toBeVisible();

  await select(page, "some grapes hanging high");
  await action(page, "Highlight").click();
  await expect(page.locator(".od-marked__mark--yellow").first()).toBeVisible();
  const kinds = async () => {
    const marks = (await kids(page, book)).find((n) => n.label === "My notes");
    return marks ? (await kids(page, marks.key)).map((n) => n.label) : [];
  };
  await expect.poll(kinds).toEqual(["some grapes hanging …"]);

  // A note: it opens on its own page; the reader writes there and saves.
  await select(page, "they were sour");
  await action(page, "Note").click();
  const note = page.getByRole("textbox", { name: "Your note" });
  await expect(note).toBeVisible();
  await expect(page.getByText("they were sour").first()).toBeVisible();
  await note.fill("Sour grapes: wanting what one cannot have.");
  await page.keyboard.press("ControlOrMeta+s");
  await expect.poll(kinds).toEqual(["some grapes hanging …", "they were sour"]);

  // Back in the book: the highlight and the note's underline.
  await read(page);
  await expect(page.locator(".od-marked__mark--yellow").first()).toBeVisible();
  await expect(page.locator(".od-marked__mark--comment").first()).toBeVisible();
  await expect(page.locator(".od-marked__sign")).toHaveCount(1);
  await shot(page, "reading");

  // After a reload they are still there; clicking the highlight opens it, where its colour can change.
  await page.reload();
  await read(page);
  const mark = page.locator(".od-marked__mark--yellow").first();
  await expect(mark).toBeVisible();
  const box = (await mark.boundingBox())!;
  await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
  await expect(page.getByRole("heading", { level: 1, name: "some grapes hanging …" })).toBeVisible();
  await shot(page, "highlight");
});

test("My notes lists them in the book's order; once the page's words change they are 'not found where they were'", async ({ page }) => {
  await openKernel(page, host);
  const marks = (await kids(page, book)).find((n) => n.label === "My notes")!.key;
  await openUnder(page, "My notes");
  const list = page.getByRole("table", { name: "marks" });
  await expect(list.getByText("some grapes hanging high")).toBeVisible();
  await expect(list.getByText("Sour grapes: wanting what one cannot have.")).toBeVisible();
  await expect(page.getByText("Not found where they were", { exact: false })).toHaveCount(0);

  // The author rewrites the page: the note's words are gone, the highlight's stay.
  await call(page, "page.save", { target: `resource:${chapter}`, changes: { "body.text": "A hungry fox saw some grapes hanging high on a vine. He walked away." } });
  await page.reload();
  await openUnder(page, "My notes");
  await expect(page.getByText("Not found where they were", { exact: false })).toBeVisible();
  const lost = page.getByRole("table", { name: "lost" });
  await expect(lost.getByText("they were sour")).toBeVisible();
  await shot(page, "my-notes");
  // In the book the note is no longer drawn; the highlight is.
  await read(page);
  await expect(page.locator(".od-marked__mark--yellow").first()).toBeVisible();
  await expect(page.locator(".od-marked__mark--comment")).toHaveCount(0);
  expect((await kids(page, marks)).length).toBe(2);
});
