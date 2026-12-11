#!/usr/bin/env node
/**
 * Architecture boundary check (fails closed: when unsure, reject).
 *  1. crates/kernel, crates/worker, crates/protocol, crates/host, src-tauri: source (not tests/fixtures)
 *     must not mention any plugin id under plugins/ or its kind names, nor the banned tool words
 *     (note, sql, postgres, ssh, docker, psql, video, ffmpeg) as whole words.
 *     crates/formats (stage 1) counts as kernel-side.
 *  2. crates/kernel must not depend on tauri.
 *  2b. crates/formats depends only on its six packages, and only it reads or writes zip files (stage 1 §3.10).
 *  3. src/workbench must not import plugins/; only main.tsx may import protocol/mock.
 *  3d. crates/kernel/src: system calls only in platform/ (stage 4 §16.3).
 *  3f. an envelope `Recipient` is built only in crates/kernel/src/locks.rs (8-0 §8.1).
 *  4. plugins/<id> and plugins-external/<id>: no imports outside the package, no browser/sandbox-absent globals
 *     (the rule itself is in plugin-rules.mjs, shared with `pnpm plugin:check`).
 */
import { readFileSync, readdirSync, statSync, existsSync } from "node:fs";
import { stripAllowedAi } from "./check-arch-ai.mjs";
import { archProblems } from "./plugin-rules.mjs";
import { join, relative, resolve, dirname, sep } from "node:path";

const root = resolve(dirname(new URL(import.meta.url).pathname), "..");
const errors = [];
const rel = (p) => relative(root, p);
const walk = (dir, re) =>
  !existsSync(dir)
    ? []
    : readdirSync(dir).flatMap((n) => {
        if (n === "node_modules" || n === "target" || n === "generated") return [];
        const p = join(dir, n);
        return statSync(p).isDirectory() ? walk(p, re) : re.test(n) ? [p] : [];
      });
const importsOf = (code) =>
  [...code.matchAll(/(?:import|export)\s[^'"]*?from\s*['"]([^'"]+)['"]|import\(\s*['"]([^'"]+)['"]\s*\)|^\s*import\s*['"]([^'"]+)['"]/gm)].map((m) => m[1] ?? m[2] ?? m[3]);
const esc = (s) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

// ---- plugins: ids and kind names come from the manifests every run (bundled and external, D456)
const pluginRoots = [join(root, "plugins"), join(root, "plugins-external")];
const plugins = [];
for (const pluginsDir of pluginRoots) {
  if (!existsSync(pluginsDir)) continue;
  for (const d of readdirSync(pluginsDir)) {
    const mf = join(pluginsDir, d, "manifest.json");
    if (!existsSync(mf)) continue;
    try {
      const m = JSON.parse(readFileSync(mf, "utf8"));
      const kinds = (m.contributes?.kinds ?? []).map((k) => k.id);
      plugins.push({ dir: join(pluginsDir, d), id: m.id, kinds });
    } catch (e) {
      errors.push(`${rel(mf)}: manifest.json 不是合法 JSON（${e.message}）`);
    }
  }
}

// ---- 1: kernel-side sources know no concrete plugin
const BANNED_WORDS = ["note", "sql", "postgres", "postgresql", "ssh", "docker", "psql", "video", "ffmpeg", "bash", "pg_dump", "pg_restore", "disk-file", "anthropic", "ollama", "claude", "ai", "sse", "ndjson", "sqlpool", "list_tables", "run_sql", "search_queries", "describe_query", "run_query"]; // round 19: + sqlpool and its five tool names (the generic tools are search/describe/run/get_run; `mcp` itself stays allowed: it is the kernel's generic command prefix). round 18: + anthropic, ollama, claude, ai, sse, ndjson (whole words, case-insensitive; `ai` also matches the id segment in org.onedesk.ai). round 17: + bash, pg_dump, pg_restore, disk-file (ssh and docker were already here)
const wordRe = new RegExp(`(?<![A-Za-z0-9_])(${BANNED_WORDS.join("|")})(?![A-Za-z0-9_])`, "i");
const wordReNoSql = new RegExp(`(?<![A-Za-z0-9_])(${BANNED_WORDS.filter((w) => w !== "sql").join("|")})(?![A-Za-z0-9_])`, "i");
// Round 15 (D412): the kernel's own SQLite layer makes the word `sql` unusable as a ban there, so what is
// banned in crates/kernel is what only a database plugin would write: a "sql" string (a language or kind
// name), PostgreSQL's words, and read-only transaction / timeout statements.
const kernelDbRe = /["'`]sql["'`]|postgres|pg_dump|pg_restore|statement_timeout|BEGIN\s+READ\s+ONLY|READ\s+ONLY\s*;/i;
// Stage 2: the identity registry knows no plugin either (服-4).
const kernelSide = ["crates/kernel", "crates/worker", "crates/protocol", "crates/formats", "crates/host", "crates/registry", "src-tauri"].map((d) => join(root, d));
const isFixture = (f) => f.includes(`${sep}tests${sep}fixtures${sep}`) || f.includes(`${sep}gen${sep}`);
// Doc comments and `#[cfg(test)]` modules (last in the file by convention) are not scanned for words.
const stripRust = (f, code) => {
  if (!f.endsWith(".rs")) return code;
  const cut = code.indexOf("#[cfg(test)]");
  return (cut >= 0 ? code.slice(0, cut) : code).replace(/\/\/.*$/gm, "");
};
let scanned = 0;
for (const dir of kernelSide) {
  for (const f of walk(dir, /\.(rs|toml|json|sql|ts|js|mjs)$/)) {
    if (isFixture(f) || /(^|\/)(Cargo\.lock|package-lock\.json)$/.test(f)) continue;
    scanned++;
    const code = stripRust(f, readFileSync(f, "utf8"));
    const errors_ = errors;
    for (const p of plugins) {
      if (p.id && code.includes(p.id)) errors_.push(`${rel(f)}: 出现内置插件 id "${p.id}"`);
      for (const k of p.kinds) {
        if (new RegExp(`${esc(p.id)}:${esc(k)}\\b`).test(code)) errors_.push(`${rel(f)}: 出现内置类型 "${p.id}:${k}"`);
      }
    }
    // `sql` is a database word in crates/kernel (SQLite layer), and tests use made-up plugin ids such as
    // org.test.note; the real-id/kind checks above still apply to both.
    const isTestFile = f.includes(`${sep}tests${sep}`);
    const re = f.includes(`${sep}crates${sep}kernel${sep}`) ? wordReNoSql : wordRe;
    if (isTestFile) continue;
    const inKernel = f.includes(`${sep}crates${sep}kernel${sep}`) && f.endsWith(".rs");
    code.split("\n").forEach((rawLine, i) => {
      // Migration file names (`include_str!("migrations/0003_x.sql")`) and the SQLite binding's own names
      // (`rusqlite`, `SQLITE_*`) belong to the kernel's storage layer, not to a database plugin.
      const line = stripAllowedAi(rawLine, f).replace(/include_str!\s*\([^)]*\)/g, "").replace(/\brusqlite\b|\bSQLITE_[A-Z0-9_]+/g, "");
      const m = re.exec(line);
      if (m) errors_.push(`${rel(f)}:${i + 1}: 出现具体插件相关的词 "${m[1]}"`);
      const k = inKernel ? kernelDbRe.exec(line) : null;
      if (k) errors_.push(`${rel(f)}:${i + 1}: 内核里出现数据库插件才会写的内容 "${k[0]}"`);
    });
  }
}

// ---- 2: kernel must not depend on tauri
const kernelToml = join(root, "crates/kernel/Cargo.toml");
if (existsSync(kernelToml) && /^\s*tauri[\w-]*\s*[=.{]/m.test(readFileSync(kernelToml, "utf8"))) errors.push("crates/kernel/Cargo.toml: 内核不得依赖 tauri");
for (const f of walk(join(root, "crates/kernel"), /\.rs$/)) {
  if (/\btauri\b/.test(readFileSync(f, "utf8").replace(/\/\/.*$/gm, ""))) errors.push(`${rel(f)}: 内核源码不得使用 tauri`);
}

// ---- 2b: the format library (stage 1 §3.10): pure reading and writing of bytes, and the only zip code.
const formatsToml = join(root, "crates/formats/Cargo.toml");
if (existsSync(formatsToml)) {
  // Stage 2 (D-9): hpke and the content key's cipher for envelopes; getrandom for that key.
  const ALLOWED = ["serde", "serde_json", "sha2", "ed25519-dalek", "flate2", "crc32fast", "hpke", "chacha20poly1305", "getrandom", "blind-rsa-signatures"];
  // Stage 6.5 (D705): blind-rsa-signatures, the ballots of a call (RFC 9474).
  const TSA = ["der", "cms", "x509-cert", "rsa", "p256", "p384"];
  const toml = readFileSync(formatsToml, "utf8");
  const section = toml.match(/^\[dependencies\]\s*$([\s\S]*?)(?=^\[|(?![\s\S]))/m);
  for (const line of (section ? section[1] : "").split("\n")) {
    const m = line.replace(/#.*$/, "").match(/^\s*([A-Za-z0-9_-]+)\s*[=.]/);
    // 7-0 §8.3 (D627): reading RFC 3161 time-stamp tokens, only as the optional module `tsa` (原-22).
    const optional = /optional\s*=\s*true/.test(line);
    if (m && !ALLOWED.includes(m[1]) && !(optional && TSA.includes(m[1]))) errors.push(`crates/formats/Cargo.toml: 格式库不得依赖 "${m[1]}"（只许 ${ALLOWED.join("、")}；${TSA.join("、")} 只能是可选的）`);
  }
} else errors.push("crates/formats/Cargo.toml: 格式库不见了");
const ZIP_SIGNATURES = /0x0403_?4b50|0x0201_?4b50|0x0605_?4b50|\[0x50,\s*0x4b,\s*0x0[135],\s*0x0[246]\]/i;
for (const dir of ["crates/kernel", "crates/host", "crates/worker", "crates/mcp", "crates/protocol", "src-tauri"]) {
  for (const f of walk(join(root, dir), /\.rs$/)) {
    readFileSync(f, "utf8").split("\n").forEach((line, i) => {
      if (ZIP_SIGNATURES.test(line.replace(/\/\/.*$/, ""))) errors.push(`${rel(f)}:${i + 1}: zip 的读写只许在格式库 crates/formats 里（第二份 zip 读取）`);
    });
  }
}

// ---- 2c: 7-0 §13 step 5 (D656): the drill algorithms never reach a release build. The format library's `drill` feature
// is never a default, and a crate asks for it only among its dev-dependencies or behind a feature of its own that is
// not a default (the debug worker for interface tests).
for (const toml of [join(root, "Cargo.toml"), ...walk(join(root, "crates"), /Cargo\.toml$/), join(root, "src-tauri/Cargo.toml")]) {
  if (!existsSync(toml)) continue;
  let section = "";
  readFileSync(toml, "utf8").split("\n").forEach((line, i) => {
    const h = line.match(/^\s*\[([^\]]+)\]\s*$/);
    if (h) {
      section = h[1];
      return;
    }
    const code = line.replace(/#.*$/, "");
    if (!/\bdrill\b/.test(code)) return;
    const where = `${rel(toml)}:${i + 1}`;
    if (section === "features" && /^\s*default\s*=/.test(code)) errors.push(`${where}: 演习算法（drill）不得是缺省的特性`);
    else if (section !== "features" && section !== "dev-dependencies") errors.push(`${where}: 演习算法（drill）只能在 dev-dependencies 或不是缺省的特性里要`);
  });
}

// ---- 3: workbench imports
const wb = join(root, "src/workbench");
for (const f of walk(wb, /\.(ts|tsx)$/)) {
  const isMain = f === join(wb, "main.tsx");
  const isTest = /\.test\.tsx?$/.test(f);
  for (const spec of importsOf(readFileSync(f, "utf8"))) {
    if (/(^|\/)plugins(-external)?(\/|$)/.test(spec) && spec.startsWith(".")) errors.push(`${rel(f)}: 外壳不得 import plugins/ ("${spec}")`);
    const toMock = /(^|\/)mock(\/|$)/.test(spec) && (/protocol\/mock/.test(spec) || f.includes(`${sep}protocol${sep}`));
    if (toMock && !isMain && !isTest && !f.includes(`${sep}protocol${sep}mock${sep}`)) errors.push(`${rel(f)}: 只有 main.tsx 可以 import protocol/mock ("${spec}")`);
  }
}

// ---- 3b: tests never reach the real data folder or the real keychain (hard rule 8).
// Rust tests pass their own temp folder and an in-memory secret store; these two calls are the only way to the
// per-user defaults, so test code must not contain them. (Debug builds also use `onedesk-dev`, D264, D305.)
for (const crate of ["host", "kernel", "worker", "mcp", "protocol"]) {
  for (const f of walk(join(root, "crates", crate, "tests"), /\.rs$/)) {
    const code = readFileSync(f, "utf8").replace(/\/\/.*$/gm, "");
    for (const call of ["default_data_dir", "SecretStoreHandle::from_env", "SecretStoreHandle::system", "system_data_dir"]) {
      if (code.includes(call)) errors.push(`${rel(f)}: 测试不得使用 ${call}（硬性规则 8：测试只用临时目录和内存里的钥匙保管处）`);
    }
  }
}

// ---- 3c: stage 4 §14 (同-20): every table a migration makes says what it is for sync (crates/kernel/src/sync_classes.rs).
{
  const classes = readFileSync(join(root, "crates/kernel/src/sync_classes.rs"), "utf8");
  const listed = new Set([...classes.matchAll(/^\s*\("([a-z0-9_]+)",\s*Class::/gm)].map((m) => m[1]));
  for (const f of walk(join(root, "crates/kernel/migrations"), /\.sql$/)) {
    const sql = readFileSync(f, "utf8").replace(/--.*$/gm, "");
    for (const m of sql.matchAll(/CREATE\s+(?:VIRTUAL\s+)?TABLE\s+(?:IF\s+NOT\s+EXISTS\s+)?([A-Za-z0-9_]+)/gi)) {
      if (!listed.has(m[1].toLowerCase())) errors.push(`${rel(f)}: 表 ${m[1]} 没有写进 crates/kernel/src/sync_classes.rs（阶段 4 §14：新表要写明归哪一类）`);
    }
  }
}

// ---- 3d: stage 4 §16.3 (核-15): the kernel calls the system only through its platform layer (crates/kernel/src/platform/),
// so the same kernel builds for macOS, iOS and Linux. The worker's socket stays in transport.rs (the `socket` feature).
{
  const BANNED = [/\blibc::/, /\bobjc2/, /\bkeyring::/, /\bsecurity_framework\b/, /\/usr\/bin\/open/, /cfg!?\(\s*(?:not\(\s*)?target_os/];
  const SOCKET = /\bUnix(?:Stream|Listener)\b/;
  const platform = join(root, "crates/kernel/src/platform");
  for (const f of walk(join(root, "crates/kernel/src"), /\.rs$/)) {
    if (f.startsWith(platform + sep)) continue;
    readFileSync(f, "utf8").split("\n").forEach((line, i) => {
      const code = line.replace(/\/\/.*$/, "");
      if (BANNED.some((re) => re.test(code))) errors.push(`${rel(f)}:${i + 1}: 系统调用只许在 crates/kernel/src/platform/ 里（阶段 4 §16.3）`);
      if (SOCKET.test(code) && !f.endsWith(`${sep}transport.rs`)) errors.push(`${rel(f)}:${i + 1}: Unix 套接字只许在 transport.rs 里（阶段 4 §16.3）`);
    });
  }
}

// ---- 3e: a JS runtime's context exists once and is shared through `sandbox::SharedContext`: two clones of an rquickjs
// `AsyncContext` dropped at the same moment can leave the QuickJS context unfreed and abort the process (原-35, 2026-12-05).
for (const crate of ["kernel", "worker", "host"]) {
  for (const f of walk(join(root, "crates", crate), /\.rs$/)) {
    if (f === join(root, "crates/kernel/src/sandbox.rs")) continue;
    const code = readFileSync(f, "utf8").replace(/\/\/.*$/gm, "");
    if (/\bAsyncContext\b/.test(code)) errors.push(`${rel(f)}: 不要直接用 AsyncContext，用 sandbox::SharedContext（两份同时放掉会让 QuickJS 中止进程）`);
  }
}

// ---- 3f: 8-0 §8.1 (D867): one place picks each device's lock. Outside tests, only crates/kernel/src/locks.rs builds an
// envelope `Recipient`; everything else goes through `locks::seal` / `locks::key_file`.
{
  const locks = join(root, "crates/kernel/src/locks.rs");
  for (const crate of ["kernel", "worker", "host"]) {
    for (const f of walk(join(root, "crates", crate, "src"), /\.rs$/)) {
      if (f === locks) continue;
      const raw = readFileSync(f, "utf8");
      const cut = raw.indexOf("#[cfg(test)]");
      const code = (cut >= 0 ? raw.slice(0, cut) : raw).replace(/\/\/.*$/gm, "");
      if (/\bRecipient\s*\{/.test(code)) errors.push(`${rel(f)}: 加密的收件设备只在 crates/kernel/src/locks.rs 里挑（8-0 §8.1）：用 locks::seal / locks::key_file`);
    }
  }
}

// ---- 4: plugin packages
let pluginFiles = 0;
for (const p of plugins) {
  pluginFiles += walk(p.dir, /\.(js|mjs|ts|tsx)$/).length;
  errors.push(...archProblems(p.dir, rel));
}

if (errors.length) {
  console.error(`架构检查失败（${errors.length}）：\n- ${errors.join("\n- ")}`);
  process.exit(1);
}
console.log(`架构检查通过（内核侧 ${scanned} 个文件，内置插件 ${plugins.length} 个，插件文件 ${pluginFiles} 个）`);
