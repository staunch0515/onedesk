/**
 * Walks trial/stage6/试用说明.txt in the Chinese interface, two workspaces (two devhosts, temporary data folders, the
 * in-memory keychain), one temporary folder standing in for the 坚果云 shared folder. Native dialogs (choosing a folder,
 * choosing a file) cannot be clicked here: those steps go through the same protocol call the dialog ends in.
 * First it makes the sample “两个人试用” (D591, 书-24) in a third workspace: the registers, a small ledger, a book for
 * receipts and a document template, published as a starter; both people import it and start from there. The sample is
 * written to test-results/s6-trial-sample/ (the trial package takes it from there).
 * Screenshots: test-results/screenshots/s6-trial-*.png (not checked in).
 */
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { DEVHOST, OUT, openKernel, rpc, startHost, stopHost, type Host } from "./kernel-host";

test.use({ viewport: { width: 1440, height: 900 }, locale: "zh-CN" });
test.describe.configure({ mode: "serial" });
test.setTimeout(240_000);
test.use({ actionTimeout: 20_000 });

let a: Host;
let b: Host;
let maker: Host;
let base: string;
let shared: string;
/** The sample, once made (test 1). */
const SAMPLE = path.join(OUT, "..", "s6-trial-sample", "两个人试用.odpack");

test.beforeAll(async () => {
  test.skip(!existsSync(DEVHOST), `onedesk-devhost not built at ${DEVHOST}`);
  base = realpathSync(mkdtempSync(path.join(tmpdir(), "od-trial-")));
  a = await startHost(path.join(base, "a"));
  b = await startHost(path.join(base, "b"));
  maker = await startHost(path.join(base, "maker"));
  shared = path.join(base, "OneDesk 信箱");
  mkdirSync(shared, { recursive: true });
});
test.afterEach(async ({ page }, info) => {
  if (info.status !== info.expectedStatus) await page.screenshot({ path: path.join(OUT, "s6-trial-failed.png") });
});
test.afterAll(async () => {
  if (a) await stopHost(a);
  if (b) await stopHost(b);
  if (maker) await stopHost(maker);
  if (base) rmSync(base, { recursive: true, force: true });
});

const F = "org.onedesk.box.folder";
let n = 0;
const shot = (page: Page, name: string) => page.screenshot({ path: path.join(OUT, `s6-trial-${String(++n).padStart(2, "0")}-${name}.png`) });
async function palette(page: Page, text: string) {
  await page.keyboard.press("ControlOrMeta+Shift+p");
  await page.keyboard.type(text);
  await page.keyboard.press("Enter");
}
/** Opens a workspace in Chinese (the language button at the bottom right). */
async function openZh(page: Page, h: Host) {
  await openKernel(page, h);
  const lang = page.getByRole("button", { name: /^(Language|语言)$/ });
  if ((await page.getByText("简体中文", { exact: true }).count()) === 0) {
    await lang.click();
    await page.getByRole("menuitem", { name: "简体中文" }).click();
  }
  await expect(page.getByRole("button", { name: "新建" }).first()).toBeVisible({ timeout: 15_000 });
}
async function workspaceSettings(page: Page) {
  await page.getByRole("button", { name: "设置" }).first().click();
  await page.getByRole("menuitem", { name: "工作区", exact: true }).click();
  await expect(page.getByText("和别人共用的信箱", { exact: true })).toBeVisible({ timeout: 15_000 });
}

type Node = { key: string; label: string };
const kids = async (page: Page, h: Host, parent?: string) => (await rpc<{ nodes: Node[] }>(page, h, "tree.children", parent ? { tree: "resources", parent } : { tree: "resources" })).nodes;
const idOf = async (page: Page, h: Host, label: string, parent?: string) => (await kids(page, h, parent)).find((x) => x.label === label)!.key;
/** A page of the imported sample “两个人试用”. */
const inSample = async (page: Page, h: Host, label: string) => idOf(page, h, label, await idOf(page, h, "两个人试用"));
const action = (page: Page, name: string) => page.locator(".od-titlebar__actions").getByRole("button", { name, exact: true });
const mailboxId = async (page: Page, h: Host) => (await rpc<{ mailboxes: { id: string }[] }>(page, h, "post.status", {})).mailboxes[0]!.id;
const look = async (page: Page, h: Host) => rpc(page, h, "post.now", { id: await mailboxId(page, h) });
/** 新建: click the place in the tree first (or nothing for the top), then the tree's 新建, the kind, a name, ⌘S. */
async function create(page: Page, inside: string | null, kind: string, name: string, fill?: () => Promise<void>) {
  const tree = page.getByRole("complementary", { name: "资源" });
  if (inside) {
    await tree.getByRole("button", { name: "全部展开" }).click();
    await tree.getByRole("treeitem", { name: inside, exact: true }).first().click();
  }
  await tree.getByRole("button", { name: "新建", exact: true }).click();
  await page.getByRole("menuitem", { name: kind, exact: true }).click();
  await page.getByRole("textbox", { name: "名称", exact: true }).fill(name);
  if (fill) await fill();
  await page.keyboard.press("ControlOrMeta+s");
  await expect(page.getByText("还没保存")).toHaveCount(0, { timeout: 15_000 });
}
async function openNode(page: Page, name: string, last = false) {
  const tree = page.getByRole("complementary", { name: "资源" });
  if (!(await tree.waitFor({ timeout: 5_000 }).then(() => true, () => false))) await page.getByRole("navigation", { name: "视图" }).getByRole("button", { name: /^资源/ }).click();
  await tree.getByRole("button", { name: "全部展开" }).click();
  const items = tree.getByRole("treeitem", { name, exact: true });
  await (last ? items.last() : items.first()).click();
  await expect(page.getByRole("heading", { level: 1, name })).toBeVisible({ timeout: 15_000 });
}

const B = "org.onedesk.book";
/** A button on the page's bar, or in its 更多 menu. */
async function press(page: Page, name: string) {
  const direct = action(page, name);
  if (await direct.waitFor({ state: "visible", timeout: 3_000 }).then(() => true, () => false)) return direct.click();
  await action(page, "更多").click();
  await page.getByRole("menuitem", { name, exact: true }).click();
}
/** 版权页 → 发布新版: the file it writes (the first time the system asks for a folder; here that answer is given ahead). */
async function publish(page: Page, _h: Host, out: string) {
  const before = new Set(readdirSync(out));
  await openNode(page, "版权页", true); // the sample's own 版权页 comes first
  await press(page, "发布新版");
  await expect.poll(() => readdirSync(out).filter((f) => f.endsWith(".odpack") && !f.startsWith("._") && !before.has(f)).length, { timeout: 30_000 }).toBeGreaterThan(0);
  await expect(page.getByText(/当前：第 \d+ 版/).first()).toBeVisible({ timeout: 15_000 });
  return path.join(out, readdirSync(out).find((f) => f.endsWith(".odpack") && !f.startsWith("._") && !before.has(f))!);
}

const I = "org.onedesk.inbox";
const L = "org.onedesk.ledger";
const D = "org.onedesk.document";
async function make(page: Page, h: Host, kind: string, parent: string | null, changes: Record<string, unknown>): Promise<string> {
  const target = parent ? `new:${kind}?parent=${parent}` : `new:${kind}`;
  return (await rpc<{ page: { resourceId: string } }>(page, h, "page.save", { target, changes })).page.resourceId;
}

test("样本：做一本“两个人试用”，发成样本", async ({ page }) => {
  const out = path.join(base, "样本");
  mkdirSync(out, { recursive: true });
  await openZh(page, maker);
  await rpc(page, maker, "app.identityCreate", { name: "OneDesk" });
  const book = await make(page, maker, `${B}:book`, null, { name: "两个人试用", description: "两个人试用 OneDesk 寄文件：收文簿、发文簿、一本小账簿、票据册、一个文书模板都备好了。" });
  await expect.poll(async () => (await kids(page, maker, book)).length).toBe(2);
  await make(page, maker, `${I}:inbox`, book, { name: "我的收文簿" });
  await make(page, maker, `${I}:outbox`, book, { name: "我的发文簿" });
  const ledger = await make(page, maker, `${B}:book`, book, { name: "进销存账" });
  await expect.poll(async () => (await kids(page, maker, ledger)).length).toBe(2);
  await make(page, maker, `${L}:setup`, ledger, { name: "启用表", "body.method": "moving", "body.started": "2026-12-01" });
  for (const [name, code, unit, qty, price] of [["A4 纸", "P-A4", "箱", 100, 32], ["签字笔", "P-PEN", "支", 200, 2.5], ["订书机", "P-STP", "个", 20, 18]] as const) {
    await make(page, maker, `${L}:item`, ledger, { name, "body.code": code, "body.unit": unit, "body.openQty": qty, "body.openPrice": price });
  }
  await make(page, maker, `${L}:vouchers`, ledger, { name: "入库单据" });
  await make(page, maker, `${L}:vouchers`, ledger, { name: "出库单据" });
  const receipts = await make(page, maker, `${B}:book`, book, { name: "票据册" });
  await expect.poll(async () => (await kids(page, maker, receipts)).length).toBe(2);
  await make(page, maker, `${D}:template`, book, { name: "采购申请模板", "body.text": "请购买：{{?物品 | 文字}}\n\n数量：{{?数量 | 数字}}" });
  await make(page, maker, `${B}:colophon`, book, { name: "版权页", "body.publisher": "OneDesk", "body.starter": true });
  await rpc(page, maker, "plugin.grantFolder", { plugin: B, path: out });
  await page.reload();
  const file = await publish(page, maker, out);
  mkdirSync(path.dirname(SAMPLE), { recursive: true });
  copyFileSync(file, SAMPLE);
});

test("第二步、第三步：领身份、放好信箱、互相认一下", async ({ page }) => {
  for (const [h, name, who] of [[a, "张老师", "a"], [b, "李明", "b"]] as const) {
    await openZh(page, h);
    // 第二步 4：⌘K → 我的身份 → 名字 → 领一个身份
    await palette(page, "我的身份");
    await page.getByLabel("名字").fill(name);
    if (who === "a") await shot(page, "identity-form");
    await page.getByRole("button", { name: "领一个身份" }).click();
    await expect(page.getByText("你的恢复卡")).toBeVisible({ timeout: 15_000 });
    if (who === "a") await shot(page, "recovery-card");
    // Copied on paper: the groups as the card shows them ("1 A2B76" …).
    const card = await page.getByRole("dialog").innerText();
    const groups = new Map([...card.matchAll(/(\d+)\s+([0-9A-Z]{5})\b/g)].map((m) => [m[1]!, m[2]!]));
    await page.getByRole("button", { name: "我抄好了" }).click();
    await expect(page.getByText("输入其中两组")).toBeVisible({ timeout: 15_000 });
    for (const label of await page.getByRole("dialog").getByText(/^第 \d+ 组$/).allInnerTexts()) {
      const k = label.match(/\d+/)![0];
      await page.getByRole("dialog").getByLabel(label).fill(groups.get(k)!);
    }
    if (who === "a") await shot(page, "recovery-check");
    await page.getByRole("button", { name: "核对" }).click();
    await expect(page.getByRole("heading", { name: "你的身份" })).toBeVisible({ timeout: 15_000 });
    if (who === "a") await shot(page, "identity-made");

    // 第三步 1–3：齿轮 → 工作区 → 新建信箱（文件夹）→ 选文件夹… → 保存 → 用这个信箱
    await workspaceSettings(page);
    if (who === "a") await shot(page, "workspace-mailboxes");
    await page.getByRole("button", { name: "新建信箱（文件夹）" }).click();
    await expect(page.getByRole("button", { name: "选文件夹…" })).toBeVisible({ timeout: 15_000 });
    if (who === "a") await shot(page, "mailbox-new");
    // The system's folder dialog ends in this call.
    await rpc(page, h, "plugin.grantFolder", { plugin: F, path: shared });
    await page.getByRole("combobox", { name: "文件夹" }).click();
    await page.getByRole("option", { name: /OneDesk 信箱/ }).click();
    if (who === "a") await shot(page, "mailbox-folder");
    await page.getByRole("button", { name: "保存", exact: true }).click();
    await expect(page.getByText("还没保存")).toHaveCount(0, { timeout: 15_000 });
    await page.getByRole("tab", { name: "工作区" }).click();
    await page.getByRole("button", { name: "用这个信箱" }).click();
    await expect(page.getByText("信收到这台电脑")).toBeVisible({ timeout: 15_000 });
    if (who === "a") await shot(page, "mailbox-used");
  }
  // 第三步 4：信箱里的人 → 对得上，加入（两边各一次）
  for (const [h, other, who] of [[a, "李明", "a"], [b, "张老师", "b"]] as const) {
    await openZh(page, h);
    await workspaceSettings(page);
    await page.getByRole("button", { name: "现在看一次" }).first().click();
    await page.getByRole("button", { name: "信箱里的人" }).first().click();
    await expect(page.getByText(other, { exact: true })).toBeVisible({ timeout: 15_000 });
    if (who === "a") await shot(page, "card-check");
    await page.getByRole("button", { name: "对得上，加入" }).click();
    await expect(page.getByText("信箱里没有新的人。")).toBeVisible({ timeout: 15_000 });
  }
});

test("第二步 7：导入样本“两个人试用”", async ({ page }) => {
  for (const [h, who] of [[a, "a"], [b, "b"]] as const) {
    await openZh(page, h);
    // ⌘⇧P → 导入文件… opens the system's file dialog; the file chosen there ends in this call.
    await page.keyboard.press("ControlOrMeta+Shift+p");
    await page.keyboard.type("导入文件");
    if (who === "a") await shot(page, "import-command");
    await page.keyboard.press("Escape");
    await rpc(page, h, "package.import", { path: SAMPLE });
    await page.reload();
    await openNode(page, "两个人试用");
    await page.getByRole("complementary", { name: "资源" }).getByRole("button", { name: "全部展开" }).click();
    await expect(page.getByRole("treeitem", { name: "我的收文簿", exact: true })).toBeVisible({ timeout: 15_000 });
    await expect(page.getByRole("treeitem", { name: "A4 纸", exact: true })).toBeVisible();
    if (who === "a") await shot(page, "sample-imported");
  }
});

test("第四步：出库单发给对方留存，对方归档；再冲销一次", async ({ page }) => {
  // 张老师 (a): the sample's ledger is there; an issue note in 出库单据.
  await openZh(page, a);
  const field = (label: string) => page.getByLabel(label, { exact: true });
  await create(page, "出库单据", "出库单", "出库给李明", async () => {
    await field("日期").fill("2026-12-05");
    await page.getByRole("combobox", { name: "往来人" }).click();
    await page.getByRole("option", { name: /李明/ }).first().click();
    await page.getByRole("button", { name: "加一行" }).click();
    await page.getByRole("combobox").filter({ hasText: "选择" }).last().click();
    await page.getByRole("option", { name: /A4 纸/ }).first().click();
    await page.getByLabel(/数量/).last().fill("2");
  });
  await shot(page, "issue-note");
  // 签名人 is the identity's name unless typed (D591): 审核 straight away.
  await action(page, "审核").click();
  await expect(page.getByText("张老师 已审核").first()).toBeVisible({ timeout: 15_000 });
  await shot(page, "issue-audited");
  await action(page, "记账").click();
  await expect.poll(async () => (await rpc<{ stamps: unknown[] }>(page, a, "resource.get", { id: await idOf(page, a, "出库给李明", await idOf(page, a, "出库单据", await inSample(page, a, "进销存账"))) })).stamps.length, { timeout: 30_000 }).toBeGreaterThan(1);
  await page.reload();
  await openNode(page, "出库给李明");
  await shot(page, "issue-posted");
  await action(page, "发给对方").click();
  await expect(page.getByRole("combobox", { name: "经由" })).toBeVisible({ timeout: 15_000 });
  await shot(page, "issue-compose");
  await action(page, "寄出…").click();
  await expect(page.getByText(/回复：0\/1|0 \/ 1|回了 0/).first()).toBeVisible({ timeout: 15_000 }).catch(() => undefined);
  await shot(page, "issue-sent");
  await look(page, a);

  // 李明 (b): the 收文簿 has a line “留存”; a book 票据册; 归档 into it.
  await openZh(page, b);
  await expect.poll(async () => {
    await look(page, b);
    const inbox = await inSample(page, b, "我的收文簿");
    return (await kids(page, b, inbox)).length;
  }, { timeout: 30_000 }).toBeGreaterThan(0);
  await page.reload();
  await openNode(page, "我的收文簿");
  await expect(page.getByRole("row", { name: /留存/ })).toBeVisible({ timeout: 15_000 });
  await shot(page, "register-kept");
  // The letter (first “出库给李明” under 我的收文簿): 归档到 → 票据册 → 归档.
  await openNode(page, "出库给李明");
  await shot(page, "letter-kept");
  await page.getByLabel("归档到", { exact: true }).click();
  await page.keyboard.type("票据册");
  await page.getByRole("option", { name: /票据册/ }).first().click();
  await page.keyboard.press("ControlOrMeta+s");
  await action(page, "归档").click();
  const receipts = await inSample(page, b, "票据册");
  await expect.poll(async () => (await kids(page, b, receipts)).map((x) => x.label), { timeout: 15_000 }).toContain("出库给李明");
  await page.reload();
  await openNode(page, "票据册");
  await shot(page, "filed");

  // “发错了”：张老师 on the original: 冲销 makes a red voucher; 审核, 记账, 发给对方 as before.
  await openZh(page, a);
  await openNode(page, "出库给李明"); // the voucher in 出库单据, above 我的发文簿 (its 发件 has the same name)
  await action(page, "冲销").click();
  await expect(page.getByRole("heading", { level: 1, name: "冲销 出库给李明" })).toBeVisible({ timeout: 15_000 });
  await shot(page, "reversal-made");
  await action(page, "审核").click();
  await expect(page.getByText("张老师 已审核").first()).toBeVisible({ timeout: 15_000 });
  await action(page, "记账").click();
  await expect(page.getByText(/记账/).first()).toBeVisible();
  await page.reload();
  await openNode(page, "冲销 出库给李明");
  await action(page, "发给对方").click();
  await expect(page.getByRole("combobox", { name: "经由" })).toBeVisible({ timeout: 15_000 });
  await action(page, "寄出…").click();
  await look(page, a);
  await openZh(page, b);
  await expect.poll(async () => {
    await look(page, b);
    return (await kids(page, b, await inSample(page, b, "我的收文簿"))).length;
  }, { timeout: 30_000 }).toBeGreaterThan(1);
  await page.reload();
  await openNode(page, "我的收文簿");
  await expect(page.getByText(/已被 .* 冲销/).first()).toBeVisible({ timeout: 15_000 });
  await shot(page, "register-reversed");
});

test("第五步：发一份要签的文书，对方审签、回件", async ({ page }) => {
  await openZh(page, a);
  const field = (label: string) => page.getByLabel(label, { exact: true });
  await create(page, null, "文书", "采购申请", async () => {
    await page.getByRole("combobox", { name: "模板" }).click();
    await page.getByRole("option", { name: /采购申请模板/ }).first().click();
  });
  await shot(page, "document-made");
  await field("物品").fill("椅子");
  await field("数量").fill("12");
  await page.keyboard.press("ControlOrMeta+s");
  await expect(page.getByText("还没保存")).toHaveCount(0, { timeout: 15_000 });
  await shot(page, "document-filled");
  await create(page, "我的发文簿", "发件", "采购申请会签", async () => {
    await field("事由").fill("采购申请会签");
    // 收件人: 加一行 → 谁; then 附件和要做的事: 加一行 → 页, 要做的事.
    await page.getByRole("button", { name: "加一行" }).first().click();
    await page.getByRole("combobox", { name: "谁" }).last().click();
    await page.getByRole("option", { name: /李明/ }).first().click();
    await page.getByRole("button", { name: "加一行" }).nth(1).click();
    await page.getByRole("combobox", { name: "页" }).last().click();
    await page.getByRole("option", { name: /采购申请$/ }).first().click();
    await page.getByRole("combobox", { name: "要做的事" }).last().click();
    await page.getByRole("option", { name: "审签", exact: true }).click();
  });
  await shot(page, "sign-letter");
  await action(page, "寄出…").click();
  await shot(page, "sign-sent");
  await look(page, a);

  await openZh(page, b);
  await expect.poll(async () => {
    await look(page, b);
    return (await kids(page, b, await inSample(page, b, "我的收文簿"))).map((x) => x.label);
  }, { timeout: 30_000 }).toContain("采购申请会签");
  await page.reload();
  await openNode(page, "我的收文簿");
  await shot(page, "sign-arrived");
  await openNode(page, "采购申请");
  await page.getByRole("combobox", { name: "意见" }).click();
  await page.getByRole("option", { name: "同意", exact: true }).click();
  await page.getByRole("textbox", { name: "审签意见" }).fill("同意购买");
  // 签名人: the identity's name unless typed (D591).
  await action(page, "审签").click();
  await expect(page.getByText(/已审签：同意/).first()).toBeVisible({ timeout: 15_000 });
  await shot(page, "signed");
  await openNode(page, "采购申请会签");
  await action(page, "回件…").click();
  // D798: 回件 saves, then writes the reply in a run; the mailbox is looked at once that run has put it there (looked at
  // before, under load, the reply stayed here until the next automatic look, after the 30 s below).
  await expect(page.getByText(/回件已放进信箱/).first()).toBeVisible({ timeout: 30_000 });
  await shot(page, "sign-replied");
  await look(page, b);

  await openZh(page, a);
  // The reply may still be on its way (the other computer's look and this one's are separate): look until it is here.
  const doc = `resource:${await idOf(page, a, "采购申请")}`;
  await expect.poll(async () => {
    await look(page, a);
    return JSON.stringify((await rpc<{ view: unknown }>(page, a, "page.resolve", { target: doc, context: { locale: "zh-CN", params: {} } })).view);
  }, { timeout: 30_000, intervals: [1_000] }).toMatch(/李明：同意.*签名有效/);
  await page.reload();
  await openNode(page, "采购申请会签");
  await shot(page, "sign-back");
  await openNode(page, "采购申请");
  await expect(page.getByText(/李明：同意.*签名有效/).first()).toBeVisible({ timeout: 30_000 });
  await shot(page, "sign-record");
});

test("第六步：读者给作者寄修改意见，被采纳", async ({ page }) => {
  const out = path.join(base, "出版");
  mkdirSync(out, { recursive: true });
  await openZh(page, a);
  const field = (label: string) => page.getByLabel(label, { exact: true });
  await create(page, null, "书", "野外手册");
  await create(page, "野外手册", "正文页", "鸟", async () => {
    await field("内容").fill("鸟有羽毛。\n\n大多数鸟会飞。");
  });
  await create(page, "野外手册", "正文页", "树", async () => {
    await field("内容").fill("树是高大的植物。");
  });
  await create(page, "野外手册", "版权页", "版权页", async () => {
    await field("出版者").fill("张老师");
  });
  await rpc(page, a, "plugin.grantFolder", { plugin: B, path: out });
  const first = await publish(page, a, out);
  await shot(page, "edition-published");

  // 李明: ⌘⇧P → 导入文件… → the file (the system's file dialog ends in this call).
  await openZh(page, b);
  await rpc(page, b, "package.import", { path: first });
  await page.reload();
  await openNode(page, "鸟");
  await press(page, "提出修改");
  await expect(page.getByText("正在给《野外手册》提修改")).toBeVisible({ timeout: 15_000 });
  await page.getByRole("textbox").filter({ hasText: "大多数鸟会飞。" }).first().fill("鸟有羽毛。\n\n大多数鸟会飞；企鹅和鸵鸟不会。");
  await page.keyboard.press("ControlOrMeta+s");
  await expect(page.getByText(/已改 1 处/)).toBeVisible({ timeout: 15_000 });
  await shot(page, "proposing");
  await page.getByRole("button", { name: "寄给作者…" }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog.getByRole("combobox", { name: "怎么寄" })).toContainText("通过信箱");
  await dialog.getByRole("textbox").first().fill("补一句企鹅。");
  await shot(page, "proposal-send");
  await dialog.getByRole("button", { name: "寄出", exact: true }).click();
  await expect(page.getByText(/已寄出/).first()).toBeVisible({ timeout: 15_000 });
  await look(page, b);

  // 张老师: 待审的修改 → 野外手册 → 接受, 审阅意见.
  await openZh(page, a);
  await expect.poll(async () => {
    await look(page, a);
    return (await rpc<{ pending: number }>(page, a, "proposal.count", {})).pending;
  }, { timeout: 30_000 }).toBe(1);
  await page.reload();
  await page.getByRole("navigation", { name: "视图" }).getByRole("button", { name: /^待审的修改/ }).click();
  await page.getByRole("complementary", { name: "待审的修改" }).getByRole("treeitem", { name: /野外手册/ }).first().click()
    .catch(async () => page.getByRole("treeitem", { name: /野外手册/ }).first().click());
  await expect(page.getByText("补一句企鹅。").first()).toBeVisible({ timeout: 15_000 });
  await shot(page, "proposal-review");
  await page.getByRole("textbox", { name: "审阅意见" }).fill("谢谢，已采纳。");
  await page.getByRole("button", { name: "接受", exact: true }).first().click();
  await expect(page.getByText(/已接受/).first()).toBeVisible({ timeout: 15_000 });
  await shot(page, "proposal-accepted");
  await look(page, a);
  const second = await publish(page, a, out);

  // 李明: the answer under 我提的修改; the new edition has the change.
  await openZh(page, b);
  await look(page, b);
  await page.reload();
  await page.getByRole("navigation", { name: "视图" }).getByRole("button", { name: /^待审的修改/ }).click();
  // It sits under 我提的修改: 全部展开 first.
  await page.getByRole("button", { name: "全部展开" }).first().click();
  await page.getByRole("treeitem", { name: /野外手册/ }).first().click();
  await expect(page.getByText(/张老师全部采纳了/).first()).toBeVisible({ timeout: 30_000 });
  await shot(page, "proposal-answer");
  await rpc(page, b, "package.import", { path: second });
  await page.reload();
  await openNode(page, "鸟");
  await expect(page.getByText(/企鹅和鸵鸟不会/).first()).toBeVisible({ timeout: 15_000 });
  await shot(page, "new-edition");
});

test("第七步：给没装 OneDesk 的人开一张单据（可读件），再核对它", async ({ page }) => {
  // 张老师: a 发件 with nobody in 收件人, the issue note of step 4 attached.
  await openZh(page, a);
  const field = (label: string) => page.getByLabel(label, { exact: true });
  await create(page, "我的发文簿", "发件", "出库单给买家", async () => {
    await field("事由").fill("出库单 出库给李明");
    await page.getByRole("button", { name: "加一行" }).nth(1).click();
    await page.getByRole("combobox", { name: "页" }).last().click();
    await page.getByRole("option", { name: /^出库给李明/ }).first().click();
  });
  await expect(page.getByRole("combobox", { name: "页" }).last()).toContainText("出库给李明", { timeout: 15_000 });
  await shot(page, "readable-letter");
  // The first time the system asks for a folder (as 发布新版 does); here that answer is given ahead.
  const pdfs = path.join(base, "可读件");
  mkdirSync(pdfs, { recursive: true });
  await rpc(page, a, "plugin.grantFolder", { plugin: I, path: pdfs });
  await press(page, "发给没装 OneDesk 的人…");
  await expect(page.getByText(/它不加密/).first()).toBeVisible();
  await page.waitForTimeout(300); // the dialog's fade-in, for the picture
  await shot(page, "readable-confirm");
  await page.getByRole("button", { name: "确定", exact: true }).click();
  // In a browser (the web version) there is no PDF maker: it says to use the desktop version; nothing is sent.
  await expect(page.getByText("可读件在桌面版里做（网页版做不了 PDF）。").first()).toBeVisible({ timeout: 30_000 });

  // The workspace page: the check page address, empty by default (nothing printed on the PDF).
  await workspaceSettings(page);
  const address = page.getByRole("textbox", { name: "核对页地址" });
  await address.scrollIntoViewIfNeeded();
  await expect(address).toHaveValue("");
  await shot(page, "readable-setting");

  // 李明 (or anyone with OneDesk): ⌘⇧P → 核对一份单据… → put the PDF in. A sample readable letter stands in for the
  // one the desktop version makes.
  await openZh(page, b);
  await palette(page, "核对一份单据");
  const frame = page.frameLocator("iframe.od-page-frame");
  await frame.locator("#od-file").setInputFiles(path.join(process.cwd(), "crates/formats/tests/data/readable/good.pdf"));
  await expect(frame.getByText("KST7-72Z6-2Y9D").first()).toBeVisible({ timeout: 15_000 });
  await shot(page, "readable-check");
});
