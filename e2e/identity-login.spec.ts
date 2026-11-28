/**
 * Stage 2 (design §1, §19) against the REAL kernel, in Chinese: a registry and two “computers” (two devhosts). On the
 * first, a person gets an identity — the recovery card, two groups typed back, the identity number. On the second,
 * “log in with an identity I have” by that number: a check code. The first shows the request; the codes match; agree.
 * The second is logged in. The first revokes it; it says it was revoked.
 * Screenshots (not checked in): test-results/screenshots/identity-login-*.png, or the folder `ONEDESK_TRIAL_SHOTS` names
 * (the try-it folder of design §19).
 */
import { spawn, type ChildProcess } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync } from "node:fs";
import net from "node:net";
import { tmpdir } from "node:os";
import path from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { DEVHOST, OUT, openKernel, rpc, startHost, stopHost, type Host } from "./kernel-host";

test.use({ viewport: { width: 1440, height: 900 }, locale: "zh-CN" });
test.describe.configure({ mode: "serial" });
test.setTimeout(240_000);

const REGISTRY = path.join(path.dirname(DEVHOST), "onedesk-registry");
const SHOTS = process.env.ONEDESK_TRIAL_SHOTS ?? OUT;

let reg: ChildProcess;
let registry = "";
let a: Host;
let b: Host;
let base: string;
let number = "";

async function freePort(): Promise<number> {
  return new Promise((resolve) => {
    const s = net.createServer();
    s.listen(0, "127.0.0.1", () => {
      const { port } = s.address() as net.AddressInfo;
      s.close(() => resolve(port));
    });
  });
}

test.beforeAll(async () => {
  test.skip(!existsSync(DEVHOST) || !existsSync(REGISTRY), `onedesk-devhost or onedesk-registry not built next to ${DEVHOST}`);
  base = realpathSync(mkdtempSync(path.join(tmpdir(), "od-identity-login-")));
  mkdirSync(SHOTS, { recursive: true });
  const port = await freePort();
  registry = `http://127.0.0.1:${port}`;
  reg = spawn(REGISTRY, ["--data", path.join(base, "registry"), "--listen", `127.0.0.1:${port}`], { stdio: ["ignore", "ignore", "pipe"] });
  await new Promise<void>((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error("registry did not start")), 20_000);
    reg.stderr!.on("data", (d) => String(d).includes("listening") && (clearTimeout(timer), resolve()));
  });
  a = await startHost(path.join(base, "a"), { ONEDESK_REGISTRY: registry });
  b = await startHost(path.join(base, "b"), { ONEDESK_REGISTRY: registry });
});
test.afterAll(async () => {
  if (a) await stopHost(a);
  if (b) await stopHost(b);
  reg?.kill("SIGTERM");
  if (base) rmSync(base, { recursive: true, force: true });
});

// After the dialogs' opening animation.
const shot = async (page: Page, name: string) => {
  await page.waitForTimeout(600);
  await page.screenshot({ path: path.join(SHOTS, `identity-login-${name}.png`) });
};
async function open(page: Page, h: Host) {
  await openKernel(page, h);
  await page.goto(page.url() + "&lang=zh-CN");
  await page.getByRole("button", { name: "设置" }).first().click();
  await page.getByRole("menuitem", { name: "我的身份" }).click();
}

test("第一台电脑领身份：抄恢复卡、核对两组、拿到身份号", async ({ page }) => {
  await open(page, a);
  await expect(page.getByText("你还没有身份")).toBeVisible({ timeout: 15_000 });
  await shot(page, "1-no-identity");
  await page.getByRole("textbox", { name: "名字" }).fill("张老师");
  await page.getByRole("button", { name: "领一个身份" }).click();
  const card = page.getByRole("dialog", { name: "你的恢复卡" });
  await expect(card).toBeVisible({ timeout: 15_000 });
  await shot(page, "2-recovery-card");
  const groups = (await rpc<{ groups: string[] }>(page, a, "app.recoveryCode", {})).groups;
  await card.getByRole("button", { name: "我抄好了" }).click();
  const check = page.getByRole("dialog", { name: "输入其中两组" });
  const asked = (await check.getByText(/^第 \d+ 组$/).allTextContents()).map((t) => Number(/\d+/.exec(t)![0]));
  const fields = check.getByRole("textbox");
  await fields.nth(0).fill(groups[asked[0]! - 1]!.toLowerCase());
  await fields.nth(1).fill(groups[asked[1]! - 1]!);
  await shot(page, "3-type-two-groups");
  await check.getByRole("button", { name: "核对" }).click();
  await expect(check).toBeHidden();
  const me = await rpc<{ person: { number: string } }>(page, a, "app.identity", {});
  number = me.person.number;
  expect(number).toHaveLength(8);
  await expect(page.getByText(number)).toBeVisible();
  await expect(page.getByText("这台电脑").first()).toBeVisible();
  await shot(page, "4-identity-with-number");
});

test("第二台电脑凭身份号登录；第一台核对后同意", async ({ page }) => {
  await open(page, b);
  await page.getByRole("button", { name: "用已有的身份登录" }).click();
  const join = page.getByRole("dialog", { name: "用已有的身份登录" });
  await join.getByRole("textbox", { name: "身份号" }).fill(`${number.slice(0, 4)}-${number.slice(4)}`.toLowerCase());
  await join.getByRole("textbox", { name: "这台电脑的名字" }).fill("办公室的 MacBook");
  await join.getByRole("button", { name: "登录" }).click();
  await expect(join.getByText("是 张老师 吗？", { exact: false })).toBeVisible({ timeout: 15_000 });
  await shot(page, "5-is-it-you");
  await join.getByRole("button", { name: "是 张老师" }).click();
  await expect(page.getByText("等你的另一台电脑点同意")).toBeVisible({ timeout: 15_000 });
  const code = (await page.locator(".od-section .od-mono").first().textContent())!.trim();
  expect(code).toMatch(/^[0-9A-Z]{4}-[0-9A-Z]{4}-[0-9A-Z]{4}$/);
  await shot(page, "6-waiting-with-code");

  // The first computer: the request, with the same code; agree.
  await open(page, a);
  await expect(page.getByText("一台新电脑想用你的身份登录")).toBeVisible({ timeout: 15_000 });
  await page.getByRole("button", { name: "看一下" }).click();
  const ask = page.getByRole("dialog");
  await expect(ask).toContainText(code);
  await shot(page, "7-agree-with-code");
  await ask.getByRole("button", { name: "一样，同意" }).click();
  await expect(page.getByText("办公室的 MacBook")).toBeVisible({ timeout: 15_000 });
  await shot(page, "8-two-computers");

  // The second computer: logged in.
  await open(page, b);
  await expect(page.getByText(number)).toBeVisible({ timeout: 20_000 });
  await shot(page, "9-second-logged-in");
});

test("第一台作废第二台；第二台知道自己作废了", async ({ page }) => {
  await open(page, a);
  const row = page.getByRole("row", { name: /办公室的 MacBook/ });
  await row.getByRole("button", { name: "更多" }).click();
  await page.getByRole("menuitem", { name: "作废这台电脑…" }).click();
  const dialog = page.getByRole("dialog", { name: /作废“办公室的 MacBook”/ });
  await shot(page, "10-revoke");
  await dialog.getByRole("button", { name: "作废" }).click();
  await expect(page.getByText("已作废")).toBeVisible({ timeout: 15_000 });
  await shot(page, "11-revoked");
  // The second computer takes the card in (the main process does it every minute; here at once).
  const found = await rpc<{ card: string }>(page, b, "app.identityLookup", { number });
  await rpc(page, b, "app.identityMergeCard", { card: found.card });
  await open(page, b);
  await expect(page.getByText("这台电脑已经作废，不能再用这个身份签名。")).toBeVisible({ timeout: 15_000 });
  await shot(page, "12-second-sees-revoked");
});
