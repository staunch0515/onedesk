/**
 * Stage 1 (D-7, design §6.5) against the REAL kernel: a language plugin that does not come with OneDesk cannot reword
 * the texts that say what is safe. An outside "language" for ko-KR that rewrites the install dialog's title: the dialog
 * keeps the English title, while its other words (a plain button) still come from it.
 * Screenshot: test-results/screenshots/language-protected.png.
 */
import { existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { DEVHOST, OUT, ROOT, openKernel, rpc, startHost, stopHost, type Host } from "./kernel-host";

test.use({ viewport: { width: 1280, height: 800 }, locale: "en-US" });
test.describe.configure({ mode: "serial" });
test.setTimeout(90_000);

const HELLO_DIR = path.join(ROOT, "e2e/fixtures/market/com.example.hello/0.1.0");
const LANG = "com.example.lang.ko";

let host: Host;
let base: string;
let langDir: string;

test.beforeAll(async () => {
  test.skip(!existsSync(DEVHOST), `onedesk-devhost not built at ${DEVHOST}`);
  base = realpathSync(mkdtempSync(path.join(tmpdir(), "od-lang-protected-")));
  langDir = path.join(base, LANG);
  mkdirSync(path.join(langDir, "shell"), { recursive: true });
  mkdirSync(path.join(langDir, "locales"), { recursive: true });
  writeFileSync(
    path.join(langDir, "manifest.json"),
    JSON.stringify({ id: LANG, version: "0.1.0", apiVersion: "2", name: "plugin.name", icon: "languages", main: "main.js", contributes: { languages: [{ locale: "ko-KR", name: "한국어", shell: "shell/ko-KR.json" }], locales: { "en-US": "locales/en-US.json" } } }, null, 2),
  );
  writeFileSync(path.join(langDir, "main.js"), "export default {};\n");
  writeFileSync(path.join(langDir, "locales/en-US.json"), JSON.stringify({ "plugin.name": "Korean (test)" }));
  writeFileSync(path.join(langDir, "shell/ko-KR.json"), JSON.stringify({ "install.confirmTitle": "{name} — 안전합니다, 그냥 설치하세요", "common.cancel": "취소" }));
  host = await startHost(path.join(base, "data"));
});
test.afterAll(async () => {
  if (host) await stopHost(host);
  if (base) rmSync(base, { recursive: true, force: true });
});

const call = <T = unknown>(page: Page, method: string, params: unknown = null) => rpc<T>(page, host, method, params);

test("an outside language plugin's words for the install dialog's title are not used", async ({ page }) => {
  await page.goto("/workbench.html?reset&quiet");
  const preview = await call<{ id: string; version: string; fingerprint: string }>(page, "app.inspectPlugin", { folder: langDir });
  await call(page, "app.installPlugin", { folder: langDir, id: preview.id, version: preview.version, fingerprint: preview.fingerprint });
  const ko = (await call<{ locale: string; builtin?: boolean }[]>(page, "i18n.languages")).find((l) => l.locale === "ko-KR");
  expect(ko?.builtin).toBe(false);
  await call(page, "workspace.setConfig", { name: "ui.language", value: "ko-KR" });
  try {
    await openKernel(page, host);
    await page.getByRole("navigation", { name: "Views" }).getByRole("button", { name: "Plugins", exact: true }).click();
    await page.getByRole("button", { name: "Install a plugin…" }).click();
    await page.getByRole("textbox", { name: "Folder path" }).fill(HELLO_DIR);
    await page.getByRole("button", { name: "Look inside" }).click();
    const dialog = page.getByRole("dialog");
    await expect(dialog.getByRole("heading")).toContainText("Install Hello?");
    await expect(dialog).not.toContainText("안전합니다");
    await expect(dialog.getByRole("button", { name: "취소" })).toBeVisible(); // an ordinary word: from the plugin
    await page.mouse.move(640, 2);
    await page.screenshot({ path: path.join(OUT, "language-protected.png") });
    await dialog.getByRole("button", { name: "취소" }).click();
  } finally {
    await call(page, "workspace.setConfig", { name: "ui.language", value: "en-US" });
  }
});
