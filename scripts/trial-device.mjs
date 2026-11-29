#!/usr/bin/env node
// Stage 2 “用过” (design §19): another “computer” on this Mac, for trying identities out — its own data folder and its
// own keychain entries (ONEDESK_KEYCHAIN_SERVICE), opened in the browser (the app itself runs once per Mac).
//
//   node scripts/trial-device.mjs --dir <folder> --port <kernel port> --keychain <service> [--fresh] [--bundled-only]
//
// Stage 3: `--bundled-only` gives it only the plugins OneDesk comes with (as a colleague who just installed OneDesk):
// the official external plugins are to be got from the market.
//
// It reaches the identity registry at ONEDESK_REGISTRY (default http://127.0.0.1:47830: scripts/registry-local.sh).
// Ctrl+C ends it.

import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, readdirSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import net from "node:net";
import path from "node:path";
import { randomBytes } from "node:crypto";

const ROOT = path.resolve(import.meta.dirname, "..");
const args = process.argv.slice(2);
const opt = (n, d) => (args.includes(n) ? args[args.indexOf(n) + 1] : d);
const DIR = path.resolve(opt("--dir", path.join(ROOT, "test-results", "trial-device")));
const PORT = Number(opt("--port", "47821"));
const SERVICE = opt("--keychain", "onedesk-trial-2");
const WEB_PORT = 1420;
const say = (s) => console.log(`\x1b[36m[试用]\x1b[0m ${s}`);

if (args.includes("--fresh")) {
  rmSync(DIR, { recursive: true, force: true });
  // Its keys go too: the keychain entries of this service.
  for (const acc of ["#person/root", "#device/sign", "#device/box"]) spawnSync("security", ["delete-generic-password", "-s", SERVICE, "-a", acc], { stdio: "ignore" });
}
mkdirSync(DIR, { recursive: true });
const DATA = path.join(DIR, "数据");
mkdirSync(DATA, { recursive: true });

say("编译（第一次会久一点）…");
const r = spawnSync("cargo", ["build", "-q", "-p", "onedesk-worker", "-p", "onedesk-host"], { cwd: ROOT, stdio: "inherit" });
if (r.status !== 0) process.exit(r.status ?? 1);
const target = JSON.parse(spawnSync("cargo", ["metadata", "--format-version", "1", "--no-deps"], { cwd: ROOT, encoding: "utf8" }).stdout).target_directory;
const bin = path.join(target, "debug", "onedesk-devhost");

const plugins = path.join(DIR, ".plugins");
rmSync(plugins, { recursive: true, force: true });
mkdirSync(plugins, { recursive: true });
const sources = args.includes("--bundled-only") ? ["plugins"] : ["plugins", "plugins-external"];
for (const d of sources) for (const n of readdirSync(path.join(ROOT, d))) if (!n.startsWith(".") && !n.startsWith("_") && existsSync(path.join(ROOT, d, n, "manifest.json"))) symlinkSync(path.join(ROOT, d, n), path.join(plugins, n));

const tokenFile = path.join(DIR, ".token");
const token = existsSync(tokenFile) ? readFileSync(tokenFile, "utf8").trim() : randomBytes(16).toString("hex");
writeFileSync(tokenFile, token);
const host = spawn(bin, ["--data-dir", DATA, "--port", String(PORT), "--token", token, "--plugins", plugins], {
  env: { ...process.env, ONEDESK_DATA_DIR: DATA, ONEDESK_KEYCHAIN_SERVICE: SERVICE, ONEDESK_REGISTRY: process.env.ONEDESK_REGISTRY ?? "http://127.0.0.1:47830" },
  stdio: ["ignore", "pipe", "inherit"],
});
await new Promise((resolve, reject) => {
  host.stdout.on("data", (d) => String(d).includes("READY") && resolve());
  host.on("exit", (c) => reject(new Error(`主进程退出了（${c}）`)));
});
const up = () => new Promise((res) => net.connect(WEB_PORT, "127.0.0.1").on("connect", function () { this.end(); res(true); }).on("error", () => res(false)));
let web = null;
if (!(await up())) {
  say("启动界面…");
  web = spawn("pnpm", ["exec", "vite", "--port", String(WEB_PORT), "--strictPort"], { cwd: ROOT, stdio: "ignore" });
  for (let i = 0; i < 120 && !(await up()); i++) await new Promise((r) => setTimeout(r, 500));
}
const url = `http://localhost:${WEB_PORT}/workbench.html?kernel=${encodeURIComponent(`ws://127.0.0.1:${PORT}`)}&token=${token}&lang=zh-CN`;
say(`开好了：${url}`);
spawnSync("open", [url]);
const end = () => {
  host.kill("SIGTERM");
  web?.kill("SIGTERM");
  process.exit(0);
};
process.on("SIGINT", end);
process.on("SIGTERM", end);
