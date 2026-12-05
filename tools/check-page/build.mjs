#!/usr/bin/env node
// Builds the check page (design §8.1): one self-contained HTML file, script and styles inline, loading nothing from
// anywhere. The same sources give the same bytes every time (no timestamps), so the SHA-256 written in README.md can be
// compared by anyone.
//
//   node tools/check-page/build.mjs           writes the page and README.md
//   node tools/check-page/build.mjs --check   writes nothing; fails when the committed page is not what the sources give
//
// Output: docs/book-spec/check/onedesk-check.html, and its SHA-256 and size in docs/book-spec/check/README.md.
import { createHash } from "node:crypto";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { build } from "vite";

const here = dirname(fileURLToPath(import.meta.url));
const repo = resolve(here, "../..");
const outDir = join(repo, "docs/book-spec/check");
const outFile = join(outDir, "onedesk-check.html");

const result = await build({
  configFile: false,
  root: here,
  logLevel: "warn",
  publicDir: false,
  build: {
    write: false,
    target: "es2020",
    minify: true,
    sourcemap: false,
    reportCompressedSize: false,
    lib: { entry: join(here, "src/main.ts"), formats: ["iife"], name: "OneDeskCheck", fileName: () => "check.js" },
  },
});
const outputs = (Array.isArray(result) ? result : [result]).flatMap((r) => r.output);
const chunk = outputs.find((o) => o.type === "chunk");
if (!chunk) throw new Error("no script was built");
// Inside a <script> element, `</script` would end it early.
const script = chunk.code.replace(/<\/(script)/gi, "<\\/$1").trim();

// The registry (§12.10) the page may ask, only if one is set; otherwise the page may connect nowhere.
const registry = /export const REGISTRY = "([^"]*)"/.exec(readFileSync(join(here, "src/check.ts"), "utf8"))?.[1] ?? "";
const connect = registry ? new URL(registry).origin : "'none'";

const template = readFileSync(join(here, "index.html"), "utf8");
const html = template.replace("__CONNECT__", () => connect).replace("__SCRIPT__", () => script);
if (process.argv.includes("--check")) {
  let committed = "";
  try {
    committed = readFileSync(outFile, "utf8");
  } catch {
    // missing
  }
  if (committed !== html) {
    console.error(`${outFile} is not what the sources give: run node tools/check-page/build.mjs`);
    process.exit(1);
  }
  console.log("up to date");
  process.exit(0);
}
mkdirSync(outDir, { recursive: true });
writeFileSync(outFile, html);

const bytes = Buffer.from(html, "utf8");
const sha = createHash("sha256").update(bytes).digest("hex");
const readme = `# 核对页 · Check page

\`onedesk-check.html\` 是公开规范 §25（可读件）附带的核对页：一个单文件的网页，脚本和样式都在文件里，不从别处加载任何东西，不用 cookie，不做统计。
选一个可读件（装着签了名的 OneDesk 来件的 PDF），它在浏览器里按 §25.4 的 C1–C4 核对，显示签名人、签名时间、核对号和签名里的内容；文件不离开这台设备。
可以存到自己的电脑上双击打开（\`file://\` 也能用）。

\`onedesk-check.html\` is the check page that comes with section 25 (readable letters) of the public specification: one
self-contained web page (script and styles inline, nothing loaded from anywhere, no cookies, no analytics). Pick a
readable letter (a PDF carrying a signed OneDesk letter); it checks C1–C4 of §25.4 in the browser and shows who signed,
when, the check number and what was signed. The file never leaves the device. It works when saved and opened from disk.

| | |
|---|---|
| SHA-256 | \`${sha}\` |
| Size | ${bytes.length} bytes |

The bytes are the same on every build of the same sources, so the SHA-256 above can be checked: \`shasum -a 256 onedesk-check.html\`.

## Build

Sources: \`tools/check-page/\` (TypeScript; Ed25519 and SHA-256 from the bundled \`@noble/ed25519\` and \`@noble/hashes\`).

\`\`\`bash
node tools/check-page/build.mjs      # or: pnpm build:check-page
\`\`\`

Tests (\`pnpm test\`) check it against the specification's samples in \`crates/formats/tests/data/readable/\`, the same
files the reference implementation (\`crates/formats/src/readable.rs\`) is tested with.
`;
writeFileSync(join(outDir, "README.md"), readme);
console.log(`${outFile}\n${bytes.length} bytes\nsha256 ${sha}`);
