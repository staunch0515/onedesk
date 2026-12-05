# 核对页 · Check page

`onedesk-check.html` 是公开规范 §25（可读件）附带的核对页：一个单文件的网页，脚本和样式都在文件里，不从别处加载任何东西，不用 cookie，不做统计。
选一个可读件（装着签了名的 OneDesk 来件的 PDF），它在浏览器里按 §25.4 的 C1–C4 核对，显示签名人、签名时间、核对号和签名里的内容；文件不离开这台设备。
可以存到自己的电脑上双击打开（`file://` 也能用）。

`onedesk-check.html` is the check page that comes with section 25 (readable letters) of the public specification: one
self-contained web page (script and styles inline, nothing loaded from anywhere, no cookies, no analytics). Pick a
readable letter (a PDF carrying a signed OneDesk letter); it checks C1–C4 of §25.4 in the browser and shows who signed,
when, the check number and what was signed. The file never leaves the device. It works when saved and opened from disk.

| | |
|---|---|
| SHA-256 | `af0e5275667715814b0794ebda79228ee91a15aaea6a3f867b03e9dc0f74d95b` |
| Size | 78374 bytes |

The bytes are the same on every build of the same sources, so the SHA-256 above can be checked: `shasum -a 256 onedesk-check.html`.

## Build

Sources: `tools/check-page/` (TypeScript; Ed25519 and SHA-256 from the bundled `@noble/ed25519` and `@noble/hashes`).

```bash
node tools/check-page/build.mjs      # or: pnpm build:check-page
```

Tests (`pnpm test`) check it against the specification's samples in `crates/formats/tests/data/readable/`, the same
files the reference implementation (`crates/formats/src/readable.rs`) is tested with.
