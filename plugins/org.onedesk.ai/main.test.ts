import { readFileSync } from "node:fs";
import { describe, expect, it, vi } from "vitest";
// @ts-ignore plain JS module, no types
import plugin, { audit, buildRequest, estimateTokens, isSensitiveColumn, markdownTable, maskText, parseExtra, pickConnection, policyOf, redactTable, syncDocs } from "./main.js";
import { checkActionResult, checkView, hostError, registry } from "../_testing/view-check";

const load = (f: string) => JSON.parse(readFileSync(new URL(`./locales/${f}.json`, import.meta.url), "utf8")) as Record<string, string>;
const EN = load("en-US");
const ZH = load("zh-CN");
const JA = load("ja-JP");
const t = (key: string) => ({ "en-US": EN[key], "zh-CN": ZH[key], "ja-JP": JA[key] });
const manifest = JSON.parse(readFileSync(new URL("./manifest.json", import.meta.url), "utf8"));

type Host = Record<string, any>;
const table = {
  type: "table",
  columns: [
    { key: "c0", label: "id" },
    { key: "c1", label: "Email" },
    { key: "c2", label: "note" },
    { key: "c3", label: "apiKey" },
  ],
  rows: [["1", "a@b.com", "call 4111 1111 1111 1111 or a@b.com", "k"], ["2", "c@d.org", "ok", "k2"]],
  total: 2,
};
const reply = { text: "It looks fine.", model: "claude-haiku-5-5", usage: { input: 100, output: 20 }, stop: "end" };

function fakeHost(over: Host = {}, opts: { env?: Record<string, string>; settings?: Record<string, string>; cfg?: Record<string, string> } = {}): Host {
  const store = new Map<string, string>();
  const bodies = new Map<string, any>();
  const env: Record<string, string> = { "ai.connection": "c1", ...(opts.env || {}) };
  const settings = opts.settings || {};
  const cfg = opts.cfg || {};
  return {
    params: { config: vi.fn(async (n: string) => (cfg[n] ? { found: true, value: cfg[n], sourceName: "Workspace" } : { found: false, value: "", sourceName: "" })), get: vi.fn(async (n: string) => (env[n] ? { found: true, value: env[n], sourceName: "Env" } : { found: false, value: "", sourceName: "" })) },
    settings: { get: vi.fn(async (n: string) => settings[n] ?? "") },
    storage: { get: vi.fn(async (k: string) => store.get(k) ?? null), set: vi.fn(async (k: string, v: string) => void store.set(k, v)), remove: vi.fn(async (k: string) => void store.delete(k)) },
    runs: { read: vi.fn(async () => ({ output: table, meta: { plugin: "org.onedesk.sql", kind: "query", resource: "q1", at: 1 } })) },
    resources: {
      // another plugin's resource is not readable (the connections come from interfaces.resources)
      get: vi.fn(async (id: string) => bodies.get(id) ?? (id === "d1" ? { id: "d1", body: { text: "Orders hold one row per order." } } : null)),
      list: vi.fn(async () => []),
      search: vi.fn(async (q: any) => (q.ids ? { items: [{ id: q.ids[0], name: "Orders report" }], total: 1 } : [{ id: "d1", kind: "org.onedesk.ai:doc", name: "orders.md", snippet: "Orders hold", score: 3 }])),
      remove: vi.fn(async () => undefined),
      create: vi.fn(async (r: any) => {
        bodies.set("a1", { id: "a1", name: r.name, body: r.body });
        return { id: "a1", name: r.name };
      }),
      update: vi.fn(async () => undefined),
      upsertByKey: vi.fn(async () => ({ ids: {} })),
    },
    interfaces: { call: vi.fn(async () => reply), list: vi.fn(async () => [{ plugin: "org.onedesk.ai.x", kind: "org.onedesk.ai.x:connection", label: "X" }]), resources: vi.fn(async () => [{ id: "c1", name: "Local AI", kind: "org.onedesk.ai.x:connection", fields: { model: "llama3" } }]) },
    files: { roots: vi.fn(async () => [{ path: "/docs" }]), list: vi.fn(async () => ({ entries: [] })), readText: vi.fn(async () => ({ text: "x" })) },
    ...over,
  };
}
const ctxOf = (host: Host, extra: Record<string, unknown> = {}) => ({ target: "core:none", locale: "en-US", host, t, params: {}, progress: vi.fn(), cancelled: () => false, ...extra });
const A = (host: Host, name: string, input: unknown = {}, extra: Record<string, unknown> = {}) => registry(plugin).actions[name](ctxOf(host, extra), input);

describe("ai: masking (K4)", () => {
  it("masks whole columns by name: a lower-cased substring of the label or the key; Chinese and Japanese words too; the user's own names", () => {
    for (const n of ["password", "passwordhash", "accessToken", "emailaddress", "Email", "contactEmail", "phone_number", "mobile", "api_key", "secret", "密码", "用户邮箱", "手机号", "身份证号", "银行卡", "電話番号", "パスワード"]) expect(isSensitiveColumn(n, []), n).toBe(true);
    expect(isSensitiveColumn(["c3", "PasswordHash"], [])).toBe(true); // the key counts as well as the label
    expect(isSensitiveColumn(["id", "c0"], [])).toBe(false);
    for (const n of ["id", "name", "created_at", "total", "city", "salary"]) expect(isSensitiveColumn(n, []), n).toBe(false);
    expect(isSensitiveColumn("Salary", parseExtra("Salary, bank_x"))).toBe(true);
    expect(parseExtra(" a, B ;c\n")).toEqual(["a", "b", "c"]);
  });
  it("masks emails and numbers with any separators (cards, phone numbers) in any cell, keeps dates, and cuts cells", () => {
    expect(maskText("write to a.b@c.co now", 200)).toBe("write to [email] now");
    expect(maskText("card 4111 1111 1111 1111!", 200)).toBe("card [number]!");
    for (const ph of ["+81 90-1234-5678", "(415) 555-2671", "138 0013 8000", "+44 (0)20 7946 0958", "13800138000", "010.1234.5678"]) expect(maskText(`call ${ph} now`, 200), ph).toBe("call [number] now");
    expect(maskText("order 1234567", 200)).toBe("order 1234567"); // 7 digits is not long
    expect(maskText("on 2026-11-22 at 10", 200)).toBe("on 2026-11-22 at 10");
    expect(maskText("x".repeat(30), 10)).toBe(`${"x".repeat(10)}…`);
    expect(maskText(null, 10)).toBe("");
  });
  it("keeps only the first rows and masks sensitive columns as a whole", () => {
    const rows = Array.from({ length: 50 }, (_, i) => [String(i), `u${i}@x.io`, "n", "k"]);
    const r = redactTable({ ...table, rows, total: 50 }, { maxRows: 20, maxCell: 200 });
    expect(r.shown).toBe(20);
    expect(r.total).toBe(50);
    expect(r.masked).toEqual(["Email", "apiKey"]);
    expect(r.rows[0]).toEqual(["0", "***", "n", "***"]);
    expect(JSON.stringify(r)).not.toContain("@");
  });
  it("the Markdown request says what was cut and masked, and never has the raw values", () => {
    const md = buildRequest(ctxOf(fakeHost()), { output: table, meta: { plugin: "org.onedesk.sql", kind: "query" } }, { maxRows: 1, maxCell: 200, extra: [] });
    expect(md).toContain("| id | Email | note | apiKey |");
    expect(md).toContain("Only the first 1 of 2 rows");
    expect(md).toContain("Masked columns: Email, apiKey");
    expect(md).not.toMatch(/a@b\.com|4111|c@d\.org/);
    expect(markdownTable({ columns: ["a|b"], rows: [["x\ny"]] })).toContain("a\\|b");
  });
  it("text results are masked and cut too", () => {
    const md = buildRequest(ctxOf(fakeHost()), { output: { type: "text", text: `mail me@x.io ${"y".repeat(5000)}` }, meta: {} }, {});
    expect(md).toContain("[email]");
    expect(md).toContain("cut at 4000");
  });
  it("estimates tokens: ASCII by 4, other characters one each", () => {
    expect(estimateTokens("abcdefgh")).toBe(2);
    expect(estimateTokens("日本語")).toBe(3);
    expect(estimateTokens("")).toBe(0);
  });
});

describe("ai: reference documents (K2)", () => {
  it("sync: reads the authorized folder's .md/.txt files into document resources, replacing the old set", async () => {
    const lists: Record<string, any> = {
      "/docs": { entries: [{ name: "a.md", path: "/docs/a.md" }, { name: "b.png", path: "/docs/b.png" }, { name: ".hid.md", path: "/docs/.hid.md" }, { name: "sub", path: "/docs/sub", dir: true }] },
      "/docs/sub": { entries: [{ name: "c.txt", path: "/docs/sub/c.txt" }] },
    };
    const host = fakeHost({ files: { roots: vi.fn(async () => [{ path: "/docs" }]), list: vi.fn(async (d: string) => lists[d]), readText: vi.fn(async (p: string) => ({ text: `text of ${p}` })) } }, { settings: { docFolder: "/docs" } });
    expect(await syncDocs(ctxOf(host))).toBe(2);
    expect(host.resources.upsertByKey).toHaveBeenCalledWith("doc", [{ key: "/docs/a.md", name: "a.md", body: { path: "/docs/a.md", text: "text of /docs/a.md" } }, { key: "/docs/sub/c.txt", name: "c.txt", body: { path: "/docs/sub/c.txt", text: "text of /docs/sub/c.txt" } }], { othersMissing: true });
    const res = await A(host, "syncDocs");
    expect(checkActionResult(res)).toEqual([]);
    // The same from the command palette: a toast says how many.
    expect(await registry(plugin).commands.syncDocs(ctxOf(host), {})).toEqual([{ type: "toast", message: "2 documents updated.", tone: "success" }]);
    const none = await registry(plugin).commands.syncDocs(ctxOf(fakeHost()), {});
    expect(none[0]).toMatchObject({ type: "toast", tone: "danger" });
    expect(none[0].message).toContain("No document folder");
  });
  it("sync refuses a folder that was not authorized, or none set", async () => {
    await expect(syncDocs(ctxOf(fakeHost({}, { settings: { docFolder: "/etc" } })))).rejects.toThrow("not a folder you authorized");
    await expect(syncDocs(ctxOf(fakeHost()))).rejects.toThrow("No document folder");
  });
});

describe("ai: policy and connection (K10)", () => {
  it("ai.policy: the environment's value; anything else is preview", async () => {
    expect(await policyOf(ctxOf(fakeHost()))).toBe("preview");
    for (const p of ["off", "preview", "allow"]) expect(await policyOf(ctxOf(fakeHost({}, { env: { "ai.policy": p } })))).toBe(p);
    expect(await policyOf(ctxOf(fakeHost({}, { env: { "ai.policy": "yolo" } })))).toBe("preview");
  });
  it("the connection: page, then the environment's ai.connection, then the workspace config, then the setting; says where a stale one came from", async () => {
    expect(await pickConnection(ctxOf(fakeHost()))).toEqual({ id: "c1", name: "Local AI", model: "llama3" });
    expect(await pickConnection(ctxOf(fakeHost({}, { env: { "ai.connection": "" } })), "c1")).toMatchObject({ id: "c1" }); // the page's own choice
    const cfg = fakeHost({}, { env: { "ai.connection": "" }, cfg: { "ai.connection": "c1" }, settings: { connection: "ghost" } });
    expect((await pickConnection(ctxOf(cfg))).id).toBe("c1");
    expect(cfg.params.config).toHaveBeenCalledWith("ai.connection");
    expect((await pickConnection(ctxOf(fakeHost({}, { env: { "ai.connection": "" }, settings: { connection: "c1" } })))).id).toBe("c1");
    await expect(pickConnection(ctxOf(fakeHost({}, { env: { "ai.connection": "" } })))).rejects.toThrow("No AI connection");
    await expect(pickConnection(ctxOf(fakeHost({}, { env: { "ai.connection": "ghost" } })))).rejects.toThrow("(from the environment) was not found");
    await expect(pickConnection(ctxOf(fakeHost({}, { env: { "ai.connection": "" }, cfg: { "ai.connection": "ghost2" } })))).rejects.toThrow("(the workspace default) was not found");
    await expect(pickConnection(ctxOf(fakeHost({}, { env: { "ai.connection": "" }, settings: { connection: "ghost3" } })))).rejects.toThrow("(from the AI workbench settings) was not found");
  });
  it("connections come only from interfaces.resources (never resources.get/list of another plugin); a name works too; none when the host cannot say", async () => {
    const host = fakeHost({}, { env: { "ai.connection": "My AI" } });
    host.interfaces.resources = vi.fn(async () => [{ id: "c9", name: "My AI", kind: "x:connection", fields: {} }]);
    expect((await pickConnection(ctxOf(host))).id).toBe("c9");
    expect(host.interfaces.resources).toHaveBeenCalledWith("onedesk.ai.chat/1");
    expect(host.resources.list).not.toHaveBeenCalled();
    expect((await pickConnection(ctxOf(host))).model).toBe("");
    host.interfaces.resources = vi.fn(async () => { throw hostError("denied"); });
    await expect(pickConnection(ctxOf(host))).rejects.toThrow("was not found");
  });
});

describe("ai: analyze (K1) makes a chat about the result (D479)", () => {
  it("analyze reads the run's result (only now) and makes a chat with the masked result as material; nothing is sent", async () => {
    const host = fakeHost();
    const res = await A(host, "analyze", { runId: "run1" });
    expect(host.runs.read).toHaveBeenCalledWith("run1");
    expect(host.interfaces.call).not.toHaveBeenCalled();
    expect(checkActionResult(res)).toEqual([]);
    expect(res.output).toEqual({ type: "link", label: "Analysis " + new Date().toISOString().slice(0, 10), target: "resource:a1" });
    const made = host.resources.create.mock.calls.map((c: any) => c[0]).find((r: any) => r.kind === "analysis");
    expect(made.description).toContain("Analyze the result below");
    expect(made.body.runText).toContain("Masked columns: Email, apiKey");
    expect(made.body.runText).not.toMatch(/a@b\.com|4111/);
    expect(made.body).toMatchObject({ mode: "", runId: "run1", refs: ["q1"], turns: [], target: "" });
    // another plugin's resource body is not read
    expect(host.resources.get).not.toHaveBeenCalledWith("q1");
  });
  it("uses the settings for rows, cell length and the user's sensitive columns", async () => {
    const host = fakeHost({}, { settings: { maxRows: "1", maxCell: "5", sensitiveColumns: "note" } });
    await A(host, "analyze", { runId: "run1" });
    const text = host.resources.create.mock.calls.map((c: any) => c[0]).find((r: any) => r.kind === "analysis").body.runText;
    expect(text).toContain("Only the first 1 of 2 rows");
    expect(text).toContain("Masked columns: Email, note, apiKey");
  });
  it("is refused when the environment says off; without a run there is nothing to analyze", async () => {
    await expect(A(fakeHost({}, { env: { "ai.policy": "off" } }), "analyze", { runId: "r" })).rejects.toThrow("(ai.policy = off), so nothing was read or sent");
    const off = fakeHost({}, { env: { "ai.policy": "off" } });
    await expect(A(off, "analyze", { runId: "r" })).rejects.toThrow();
    expect(off.runs.read).not.toHaveBeenCalled();
    await expect(A(fakeHost(), "analyze", {})).rejects.toThrow("no result");
    const none = fakeHost();
    none.runs.read = vi.fn(async () => { throw hostError("denied", { reason: "notInResultAction" }); });
    await expect(A(none, "analyze", { runId: "r" })).rejects.toMatchObject({ code: "denied" });
  });
  it("the doc page shows the file's text", async () => {
    const out = await registry(plugin).pages.doc.render(ctxOf(fakeHost(), { resource: { id: "d1", body: { path: "/docs/a.md", text: "# A" } } }));
    expect(checkView(out.view)).toEqual([]);
    expect(out.view[1]).toMatchObject({ text: "# A", format: "markdown" });
  });
});

describe("ai: the audit", () => {
  it("the audit keeps the last 200 only and never fails the answer", async () => {
    const host = fakeHost();
    for (let i = 0; i < 205; i++) await audit(ctxOf(host), { kind: "analyze", n: i });
    const log = JSON.parse((await host.storage.get("audit"))!);
    expect(log).toHaveLength(200);
    expect(log[199].n).toBe(204);
    const broken = fakeHost({ storage: { get: vi.fn(async () => { throw new Error("x"); }), set: vi.fn() } });
    await expect(audit(ctxOf(broken), {})).resolves.toBeUndefined();
  });
});

describe("ai: manifest and text", () => {
  it("asks for the chat interface, adds the Analyze result action for tables and text, and keeps settings for K10", () => {
    expect(manifest.uses).toEqual(["onedesk.ai.chat/1"]);
    expect(manifest.contributes.resultActions).toEqual([{ id: "analyze", label: "action.analyze", icon: "sparkles", outputTypes: ["table", "text"], action: "analyze" }]);
    expect(manifest.contributes.settings.map((s: any) => s.name)).toEqual(["connection", "sensitiveColumns", "maxRows", "maxCell", "docFolder"]);
    expect(manifest.requires).toEqual({ files: true, resources: true });
  });
  it("names no provider; the plugin has no CSS or TSX; every key the code and manifest use exists in all languages", () => {
    const src = ["./main.js", "./chat.js"].map((f) => readFileSync(new URL(f, import.meta.url), "utf8")).join("\n");
    expect(src).not.toMatch(/anthropic|ollama|claude/i);
    const keys = new Set<string>();
    for (const m of src.matchAll(/\b(?:tr\(ctx, |ctx\.t\()[`"]([\w.]+)[`"]/g)) keys.add(m[1]!);
    for (const m of JSON.stringify(manifest).matchAll(/"((?:plugin|kind|action|tab|setting|doc|analysis|command|confirm)\.[\w.]+)"/g)) keys.add(m[1]!);
    for (const k of keys) for (const L of [EN, ZH, JA]) expect(L[k], k).toBeTruthy();
    // dynamic keys
    for (const k of ["info.policy.off", "info.policy.preview", "info.policy.allow", "error.chat.auth", "error.chat.rateLimit", "error.chat.overloaded", "error.chat.timeout", "error.chat.tooLong", "error.chat.refusal", "error.chat.network", "error.chat.other", "error.connectionMissingEnv", "error.connectionMissingDefault"]) expect(EN[k], k).toBeTruthy();
  });
});

describe("ai: the request and the documents are templates (D466)", () => {
  it("a document shows {{name}} with the environment's value", async () => {
    const host = fakeHost({}, { env: { team: "Data" } });
    const out = await registry(plugin).pages.doc.render(ctxOf(host, { resource: { id: "d1", body: { path: "/docs/a.md", text: "Owner: {{team}}" } } }));
    expect(checkView(out.view)).toEqual([]);
    expect(out.view.at(-1).text).toBe("Owner: Data");
  });
});
