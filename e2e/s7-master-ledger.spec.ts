/**
 * Stage 7 §14.4, the second half of chapter 12's “done” (§8.9, docs/blueprint/stages/7-shared-books.md): against the
 * REAL kernel, the real book, folder and letters plugins and the stock ledger, three people and a host in a fourth
 * process (`onedesk-server host`, paired with Ann's computer through her sync box, D842). Ann keeps a stock ledger whose
 * master copy is on the host; Bo and Cy, the two shifts' storekeepers, may fill, audit and post issue vouchers (the
 * setup lets a maker audit their own: the two shifts keep their own vouchers; “not your own” is tested on its own).
 * A4 paper: 5 packs on hand. Bo and Cy go offline, each fills an issue of 4 packs, audits it and posts it: both are
 * handed in and wait. Bo comes back first, then Cy: the host posts Bo's (1 pack left) and returns Cy's, “not enough in
 * stock”. In the end the three copies are the same, Cy has one item returned with its reason, and the voucher numbers
 * are the host's, one after the other.
 *
 * Deviation (D852): a voucher made by a member is only handed in — nothing is made on their computer until the host
 * makes it and gives it its number (D765, D845) — so the two vouchers are made while everybody is connected, and Bo and
 * Cy go offline to fill, audit and post them.
 * Screenshots (not checked in): test-results/screenshots/s7-ledger-*.png.
 */
import { spawn, spawnSync, type ChildProcess } from "node:child_process";
import { appendFileSync, existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { createInterface } from "node:readline";
import { expect, test, type Page } from "@playwright/test";
import { BIN, DEVHOST, OUT, allPlugins, openKernel, rpc, startHost, stopHost, type Host } from "./kernel-host";

test.use({ viewport: { width: 1440, height: 900 }, locale: "en-US" });
test.describe.configure({ mode: "serial" });
test.setTimeout(300_000);
test.use({ actionTimeout: 20_000 });

const SERVER = path.join(BIN, "onedesk-server");
const WORKER = path.join(BIN, "onedesk-worker");
const PASSPHRASE = "a passphrase only this test knows";

let a: Host;
let b: Host;
let c: Host;
let base: string;
let office: string;
let annBox: string;
let stock: string;
let hostData: string;
let serving: ChildProcess | null = null;

test.beforeAll(async () => {
  test.skip(!existsSync(DEVHOST) || !existsSync(SERVER), `onedesk-devhost / onedesk-server not built in ${BIN}`);
  base = realpathSync(mkdtempSync(path.join(tmpdir(), "od-s7l-")));
  [a, b, c] = (await Promise.all(["a", "b", "c"].map((n) => startHost(path.join(base, n))))) as [Host, Host, Host];
  office = path.join(base, "office");
  annBox = path.join(base, "ann-box");
  hostData = path.join(base, "host");
  stock = path.join(base, "stock");
  for (const d of [office, annBox, stock]) mkdirSync(d, { recursive: true });
});
test.afterAll(async () => {
  if (serving) serving.kill();
  for (const h of [a, b, c]) if (h) await stopHost(h);
  if (base && !process.env.S7_KEEP) rmSync(base, { recursive: true, force: true });
});

const F = "org.onedesk.box.folder";
const I = "org.onedesk.inbox";
const B = "org.onedesk.book";
const L = "org.onedesk.ledger";
type Node = { key: string; label: string; kind?: string };
const shot = (page: Page, name: string) => page.screenshot({ path: path.join(OUT, `s7-ledger-${name}.png`) });
const bar = (page: Page) => page.locator(".od-titlebar__actions");

/** The host program, as `onedesk-server host <args> --data <dir>`; secrets in memory, never the keychain (rule 8). */
const hostEnv = () => ({ ...process.env, ONEDESK_HOST_PASSPHRASE: PASSPHRASE, ONEDESK_SECRET_STORE: "memory" });
function hostCmd(args: string[]): Record<string, any> {
  const r = spawnSync(SERVER, ["host", ...args, "--json", "--data", hostData], { env: hostEnv(), encoding: "utf8", timeout: 120_000 });
  if (r.status !== 0) throw new Error(`host ${args.join(" ")}: ${r.stderr}`);
  return JSON.parse(r.stdout);
}

async function make(page: Page, h: Host, kind: string, parent: string | null, changes: Record<string, unknown>): Promise<string> {
  const target = parent ? `new:${kind}?parent=${parent}` : `new:${kind}`;
  return (await rpc<{ page: { resourceId: string } }>(page, h, "page.save", { target, changes })).page.resourceId;
}
async function open(page: Page, name: string) {
  await page.getByRole("button", { name: "Expand all" }).first().click();
  await page.getByRole("treeitem", { name, exact: true }).first().click();
  await expect(page.getByRole("heading", { level: 1, name })).toBeVisible({ timeout: 15_000 });
}
async function press(page: Page, name: string) {
  const direct = bar(page).getByRole("button", { name, exact: true });
  if (await direct.waitFor({ state: "visible", timeout: 5_000 }).then(() => true, () => false)) return direct.click();
  await bar(page).getByRole("button", { name: "More" }).click();
  await page.getByRole("menuitem", { name, exact: true }).click();
}
const mailbox = async (page: Page, h: Host) => (await rpc<{ mailboxes: { id: string }[] }>(page, h, "post.status", {})).mailboxes[0]!.id;
const look = async (page: Page, h: Host) => rpc(page, h, "post.now", { id: await mailbox(page, h) });
const syncNow = (page: Page, h: Host) => rpc(page, h, "sync.now", {});
async function kids(page: Page, h: Host, parent?: string): Promise<Node[]> {
  return (await rpc<{ nodes: Node[] }>(page, h, "tree.children", { tree: "resources", ...(parent ? { parent } : {}) })).nodes;
}
async function find(page: Page, h: Host, label: string, parent?: string): Promise<Node | undefined> {
  return (await kids(page, h, parent)).find((n) => n.label === label);
}
const body = async (page: Page, h: Host, id: string) => (await rpc<{ body: Record<string, any> }>(page, h, "resource.get", { id })).body;
type Shared = { unit: string; masterHere: boolean; submits: { counts: Record<string, number>; returned: { code: string; text: string | null }[] } };
const shared = async (page: Page, h: Host) => (await rpc<Shared[]>(page, h, "share.list", {})).find((s) => s.unit === book);
/** Rounds of the given people and the host, until `ok` holds. */
async function rounds(page: Page, who: Host[], ok: () => Promise<boolean>) {
  await expect
    .poll(
      async () => {
        for (const h of who) await syncNow(page, h);
        hostCmd(["now"]);
        for (const h of who) await syncNow(page, h);
        return ok();
      },
      { timeout: 120_000, intervals: [500, 1000, 2000] },
    )
    .toBe(true);
}

let book = "";
let paper = "";
let vouchers = "";
let bos = "";
let cys = "";

test("set up: three people, one shared folder as mailbox, each knows the others; the host is paired with Ann's computer", async ({ page }) => {
  for (const [h, name] of [[a, "Ann"], [b, "Bo"], [c, "Cy"]] as const) {
    await openKernel(page, h);
    await rpc(page, h, "app.identityCreate", { name });
    await rpc(page, h, "plugin.grantFolder", { plugin: F, path: office });
    // The book's shared box: a folder everybody and the host reach.
    await rpc(page, h, "plugin.grantFolder", { plugin: F, path: stock });
    await make(page, h, `${F}:box`, null, { name: "Stock box", "body.folder": stock });
    const mb = await make(page, h, `${F}:mailbox`, null, { name: "Office", "body.folder": office });
    await rpc(page, h, "post.setup", { id: mb });
    await make(page, h, `${I}:inbox`, null, { name: "Letters received" });
  }
  for (const h of [a, b, c]) {
    await openKernel(page, h);
    const id = await mailbox(page, h);
    for (const card of await rpc<{ fingerprint: string }[]>(page, h, "post.cards", { id })) await rpc(page, h, "post.addCard", { id, fingerprint: card.fingerprint, checked: true });
  }
  // Ann's own sync box, through which the host is paired with her (D842).
  await openKernel(page, a);
  await rpc(page, a, "plugin.grantFolder", { plugin: F, path: annBox });
  const box = await make(page, a, `${F}:box`, null, { name: "Ann's box", "body.folder": annBox });
  await rpc(page, a, "sync.setup", { boxId: box });
  await syncNow(page, a);
  const init = spawn(
    SERVER,
    ["host", "init", "--name", "Store host", "--box-kind", `${F}:box`, "--box-folder", annBox, "--folder", stock, "--unlock", "env", "--plugins", allPlugins(), "--worker", WORKER, "--data", hostData],
    { env: hostEnv(), stdio: ["ignore", "pipe", "pipe"] },
  );
  let err = "";
  init.stderr!.on("data", (d) => (err += d));
  const code = await new Promise<string>((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`host init never asked\n${err}`)), 120_000);
    createInterface({ input: init.stdout! }).on("line", (line) => {
      const i = line.indexOf("the code is ");
      if (i >= 0) {
        clearTimeout(timer);
        resolve(line.slice(i + "the code is ".length).trim().replace(/\.$/, ""));
      }
    });
  });
  const exited = new Promise<number | null>((resolve) => init.on("exit", resolve));
  let device = "";
  await expect
    .poll(
      async () => {
        await syncNow(page, a);
        const reqs = await rpc<{ device: string }[]>(page, a, "sync.pairRequests", {});
        device = reqs[0]?.device ?? "";
        return device !== "";
      },
      { timeout: 60_000, intervals: [500, 1000] },
    )
    .toBe(true);
  await rpc(page, a, "sync.pairApprove", { device, check: code });
  let done: number | null | undefined;
  void exited.then((x) => (done = x));
  await expect
    .poll(
      async () => {
        await syncNow(page, a);
        return done !== undefined;
      },
      { timeout: 180_000, intervals: [500, 1000, 2000] },
    )
    .toBe(true);
  expect(done, err).toBe(0);
  serving = spawn(SERVER, ["host", "serve", "--plugins", allPlugins(), "--worker", WORKER, "--data", hostData], { env: { ...hostEnv(), RUST_LOG: process.env.RUST_LOG ?? "" }, stdio: ["ignore", "pipe", "pipe"] });
  serving.stderr!.on("data", (d) => process.env.S7_HOST_LOG && appendFileSync(process.env.S7_HOST_LOG, d));
  await new Promise<void>((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error("host serve not READY")), 60_000);
    createInterface({ input: serving!.stdout! }).on("line", (line) => {
      if (line.trim() === "READY") {
        clearTimeout(timer);
        resolve();
      }
    });
  });
  const s = hostCmd(["status"]);
  expect(s.person).toBe("Ann");
  expect(s.device).toBe("Store host");
});

test("Ann: a stock ledger with 5 packs of A4 paper; its members page puts Bo and Cy on as storekeepers and the master copy on the host", async ({ page }) => {
  await openKernel(page, a);
  await page.getByRole("button", { name: "New", exact: true }).first().click();
  await page.getByRole("menuitem", { name: "Book", exact: true }).click();
  await page.getByRole("complementary", { name: "Info" }).getByRole("textbox", { name: "Name" }).fill("Stationery");
  await page.keyboard.press("ControlOrMeta+s");
  await expect(page.getByRole("heading", { level: 1, name: "Stationery" })).toBeVisible({ timeout: 15_000 });
  book = (await find(page, a, "Stationery"))!.key;
  await expect.poll(async () => (await kids(page, a, book)).length).toBeGreaterThan(0);
  for (const n of await kids(page, a, book)) if (n.label === "Contents") await rpc(page, a, "resource.delete", { id: n.key });
  await make(page, a, `${L}:setup`, book, { name: "Setup", "body.method": "moving", "body.started": "2026-12-01", "body.selfAudit": "allow", "body.allowShort": "no" });
  await make(page, a, `${L}:catalog`, book, { name: "Catalog" });
  paper = await make(page, a, `${L}:item`, book, { name: "A4 paper", "body.code": "P-A4", "body.unit": "pack", "body.openQty": 5, "body.openPrice": 20 });
  vouchers = await make(page, a, `${L}:vouchers`, book, { name: "Vouchers" });

  const contact = async (name: string) => (await rpc<{ nodes: Node[] }>(page, a, "tree.children", { tree: "contacts" })).nodes.find((n) => n.label.startsWith(name))!.key;
  const members = await make(page, a, `${B}:members`, book, { name: "Members" });
  await rpc(page, a, "page.save", {
    target: `resource:${members}`,
    changes: {
      "body.people": [{ person: await contact("Bo"), duty: "Storekeeper" }, { person: await contact("Cy"), duty: "Storekeeper" }],
      "body.duties": [{ duty: "Storekeeper", kind: "*", create: true, edit: true, move: false, delete: false, stamp: false, propose: true, submit: true, acts: "fill, audit, post" }],
      "body.place": (await find(page, a, "Stock box"))!.key,
    },
  });
  await page.reload();
  await open(page, "Members");
  await press(page, "Apply");
  await expect(page.getByText(/Applied: version 1 of the list/).first()).toBeVisible({ timeout: 15_000 });
  await press(page, "Send invitations");
  await expect(page.getByText("2 invitations sent.").first()).toBeVisible({ timeout: 15_000 });
  await shot(page, "1-invited");
  await look(page, a);
});

for (const [who, name] of [["Bo", () => b], ["Cy", () => c]] as const) {
  test(`${who}: opens the invitation, chooses the shared box, joins; the ledger comes, its master copy elsewhere`, async ({ page }) => {
    const h = name();
    await openKernel(page, h);
    await expect
      .poll(
        async () => {
          await look(page, a);
          await look(page, h);
          const top = await find(page, h, "Letters received");
          return top ? (await kids(page, h, top.key)).some((n) => n.label === "Members") : false;
        },
        { timeout: 60_000, intervals: [500, 1000, 2000] },
      )
      .toBe(true);
    await page.reload();
    await open(page, "Members");
    await expect(page.getByText(/You are invited to "Stationery" as Storekeeper/)).toBeVisible({ timeout: 15_000 });
    await page.getByRole("combobox", { name: "Shared box" }).click();
    await page.getByRole("option", { name: "Stock box" }).first().click();
    await press(page, "Join");
    await expect(page.getByText(/Joined\. The book is being fetched/).first()).toBeVisible({ timeout: 15_000 });
    await rounds(page, [a, h], async () => (await body(page, h, paper).catch(() => null)) !== null);
  });
}

test("Ann names the host on the members page and applies again: the host connects the book and keeps the master copy", async ({ page }) => {
  await openKernel(page, a);
  const members = (await find(page, a, "Members", book))!.key;
  await rpc(page, a, "page.save", { target: `resource:${members}`, changes: { "body.host": hostCmd(["status"]).deviceId } });
  await page.reload();
  await open(page, "Members");
  await press(page, "Apply");
  await expect(page.getByText(/Applied: version 2 of the list/).first()).toBeVisible({ timeout: 15_000 });
  await shot(page, "1b-host");
  let last: Record<string, any> = {};
  // The host connects the book to its shared box by itself and keeps the master copy (D843).
  await expect
    .poll(
      async () => {
        await syncNow(page, a);
        last = hostCmd(["now"]);
        const books = (last.books ?? []) as { unit: string; masterHere: boolean }[];
        return books.some((x) => x.unit === book && x.masterHere);
      },
      { timeout: 120_000, intervals: [1000, 2000], message: "the host connects the book" },
    )
    .toBe(true)
    .catch((e) => {
      throw new Error(`${e}\nhost now: ${JSON.stringify(last)}\noffice: ${spawnSync("find", [office, annBox, "-maxdepth", "3"], { encoding: "utf8" }).stdout}`);
    });
  await rounds(page, [a, b, c], async () => (await shared(page, b))?.masterHere === false && (await shared(page, c))?.masterHere === false && (await shared(page, a))?.masterHere === false);
});

test("connected, Bo and Cy each start an issue voucher: the host makes them and gives the numbers, one after the other", async ({ page }) => {
  await openKernel(page, b);
  await make(page, b, `${L}:issue`, vouchers, { name: "Issue (Bo)", "body.date": "2026-12-09" });
  await openKernel(page, c);
  await make(page, c, `${L}:issue`, vouchers, { name: "Issue (Cy)", "body.date": "2026-12-09" });
  await rounds(page, [a, b, c], async () => {
    const names = async (h: Host) => (await kids(page, h, vouchers)).map((n) => n.label).sort().join("|");
    const all = await Promise.all([a, b, c].map(names));
    return all.every((x) => x === "Issue (Bo)|Issue (Cy)");
  });
  bos = (await find(page, b, "Issue (Bo)", vouchers))!.key;
  cys = (await find(page, c, "Issue (Cy)", vouchers))!.key;
  // The host numbers them as it makes them; the numbers come with the next round.
  await rounds(page, [a, b, c], async () => !!(await body(page, b, bos)).no && !!(await body(page, c, cys)).no);
  const nos = [(await body(page, b, bos)).no, (await body(page, c, cys)).no].sort();
  expect(nos[0]).toMatch(/^CK-202612-\d{3}$/);
  expect(Number(nos[1].slice(-3)) - Number(nos[0].slice(-3))).toBe(1);
});

test("offline, Bo and Cy each fill 4 packs, audit and post: both see 5 on hand, both are handed in and wait", async ({ page }) => {
  for (const [h, name] of [[b, "Issue (Bo)"], [c, "Issue (Cy)"]] as const) {
    await openKernel(page, h);
    await page.reload();
    await open(page, name);
    await page.getByRole("button", { name: "Add a line" }).click();
    await page.getByRole("combobox", { name: "Item" }).click();
    await page.getByRole("option", { name: "A4 paper" }).click();
    await page.getByRole("textbox", { name: "Quantity" }).fill("4");
    await page.keyboard.press("ControlOrMeta+s");
    await press(page, "Audit");
    await press(page, "Post");
    await expect.poll(async () => (await shared(page, h))?.submits.counts.draft ?? 0, { timeout: 15_000 }).toBeGreaterThanOrEqual(3);
    expect((await body(page, h, paper)).bal?.qty ?? 5).toBe(5);
    await shot(page, `2-handed-in-${h === b ? "bo" : "cy"}`);
  }
});

test("Bo comes back first, then Cy: Bo's is posted (1 pack left), Cy's is returned as not enough in stock; the three copies agree", async ({ page }) => {
  await openKernel(page, b);
  await rounds(page, [b], async () => (await body(page, b, paper)).bal?.qty === 1);
  await rounds(page, [c], async () => ((await shared(page, c))?.submits.returned ?? []).length > 0);
  await rounds(page, [a, b, c], async () => {
    const qty = await Promise.all([a, b, c].map(async (h) => (await body(page, h, paper)).bal?.qty));
    return qty.every((q) => q === 1);
  });
  const returned = (await shared(page, c))!.submits.returned;
  expect(returned.map((r) => r.code)).toContain("short");
  expect(returned.find((r) => r.code === "short")?.text ?? "").toMatch(/A4 paper/);
  expect(((await shared(page, b))!.submits.returned ?? []).length).toBe(0);
  const stamps = async (h: Host, id: string) => ((await rpc<{ stamps?: { label: string }[] }>(page, h, "resource.get", { id })).stamps ?? []).map((s) => s.label);
  expect(await stamps(a, bos)).toEqual(expect.arrayContaining(["Audited", "Posted"]));
  expect(await stamps(a, cys)).not.toContain("Posted");
  // The same ledger on the three computers: every page of it, body for body.
  const all = async (h: Host) => {
    const out: [string, unknown][] = [];
    const walk = async (id: string) => {
      for (const n of await kids(page, h, id)) {
        const r = await rpc<{ body: Record<string, any>; stamps?: { label: string }[] }>(page, h, "resource.get", { id: n.key });
        out.push([n.label, { no: r.body.no, bal: r.body.bal, lines: r.body.lines, stamps: (r.stamps ?? []).map((s) => s.label).sort() }]);
        await walk(n.key);
      }
    };
    await walk(book);
    return out.sort((p, q) => (p[0] < q[0] ? -1 : 1));
  };
  const [x, y, z] = await Promise.all([a, b, c].map(all));
  expect(y).toEqual(x);
  expect(z).toEqual(x);
  await openKernel(page, c);
  await page.reload();
  await open(page, "Issue (Cy)");
  await shot(page, "3-cy-returned");
});
