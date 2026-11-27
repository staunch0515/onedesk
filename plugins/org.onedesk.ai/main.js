// AI workbench: AI chats (D479, chat.js) — the one place to talk with AI, opened by the shell's "AI chat" button
// (interface onedesk.assist/2) or by "Analyze" on a result (K1); masking before anything leaves (K4), reference
// documents from an authorized folder (K2), material for a chat like any resource. Other pages have no AI of their
// own: they are written through their "AI chat" (D479).
// It never talks to a provider directly: the chat goes through the plugin interface `onedesk.ai.chat/1` to the
// connection resource the user picked (ctx.host.interfaces.call). Sandbox rules: no console, timers or fetch.
import { chatEvent, clearChat, dropOnChat, openChat, renderChat, sendChat } from "./chat.js";
import { filled, holeNames, holeStrip } from "./template.js";
export const PLUGIN = "org.onedesk.ai";
export const IFACE = "onedesk.ai.chat/1";
export const KIND_ANALYSIS = "analysis";
export const KIND_DOC = "doc";
export const POLICIES = ["off", "preview", "allow"];
const AUDIT_KEY = "audit";
const AUDIT_MAX = 200;
const DOC_FILE = /\.(md|markdown|txt)$/i;
const DOC_MAX_FILES = 500;
const DOC_MAX_CHARS = 20000;
const PAGE = 200;
const TEXT_MAX = 4000;

/* ---------------------------------------------------------------- helpers */

export function tr(ctx, key, vars) {
  const label = ctx.t(key);
  let text = typeof label === "string" ? label : label[ctx.locale] || label["en-US"] || key;
  for (const k of Object.keys(vars || {})) text = text.split(`{${k}}`).join(String(vars[k]));
  return text;
}

// About how many tokens: ASCII ~4 characters each, everything else ~1 each. An estimate, said so on the page.
export function estimateTokens(text) {
  let ascii = 0;
  let other = 0;
  for (const ch of String(text || "")) {
    if (ch.charCodeAt(0) < 128) ascii++;
    else other++;
  }
  return Math.ceil(ascii / 4) + other;
}

async function setting(ctx, name, dflt) {
  try {
    const v = await ctx.host.settings.get(name);
    return v === undefined || v === null || v === "" ? dflt : String(v);
  } catch (e) {
    return dflt;
  }
}
async function settingNumber(ctx, name, dflt) {
  const n = Number(await setting(ctx, name, String(dflt)));
  return Number.isFinite(n) && n > 0 ? Math.floor(n) : dflt;
}

async function envValue(ctx, name) {
  try {
    const v = await ctx.host.params.get(name);
    return v && v.found && String(v.value).trim() ? String(v.value).trim() : "";
  } catch (e) {
    return "";
  }
}

// ai.policy of the environment: off (no AI), preview (look first, the default), allow (a request without data
// may go at once). Anything else counts as preview — never more permissive than asked.
export async function policyOf(ctx) {
  const v = await envValue(ctx, "ai.policy");
  return POLICIES.includes(v) ? v : "preview";
}

export async function requireAllowed(ctx) {
  if ((await policyOf(ctx)) === "off") throw new Error(tr(ctx, "error.policyOff"));
}

// The connections of the plugins that implement the chat interface: { id, name, kind, fields } from the host
// (basic information only, no secrets). Returns [] when the host cannot say.
export async function connectionList(ctx) {
  try {
    const all = (await ctx.host.interfaces.resources(IFACE)) || [];
    return Array.isArray(all) ? all : all.items || [];
  } catch (e) {
    return [];
  }
}

// The connection: the one chosen on the page, else the environment's `ai.connection`, else the workspace config
// `ai.connection`, else the plugin setting `connection`. { id, name, model }.
export async function pickConnection(ctx, given) {
  let wanted = String(given || "").trim();
  let via = "Page";
  if (!wanted) {
    wanted = await envValue(ctx, "ai.connection");
    via = "Env";
  }
  if (!wanted) {
    try {
      const def = await ctx.host.params.config("ai.connection");
      wanted = def && def.found && String(def.value).trim() ? String(def.value).trim() : "";
    } catch (e) {
      wanted = "";
    }
    via = "Default";
  }
  if (!wanted) {
    wanted = (await setting(ctx, "connection", "")).trim();
    via = "Settings";
  }
  if (!wanted) throw new Error(tr(ctx, "error.noConnection"));
  const list = await connectionList(ctx);
  const r = list.find((x) => x.id === wanted) || list.find((x) => x.name === wanted);
  if (!r) throw new Error(tr(ctx, `error.connectionMissing${via}`, { connection: wanted }));
  const model = r.fields && typeof r.fields.model === "string" ? r.fields.model : "";
  return { id: r.id, name: r.name || r.id, model };
}

// What is kept about a send (never the content): who, when, which connection and model, how long, how much.
export async function audit(ctx, rec) {
  try {
    const raw = await ctx.host.storage.get(AUDIT_KEY);
    const list = raw ? JSON.parse(raw) : [];
    list.push({ at: new Date().toISOString(), ...rec });
    await ctx.host.storage.set(AUDIT_KEY, JSON.stringify(list.slice(-AUDIT_MAX)));
  } catch (e) {
    /* an audit that cannot be written must not hide the answer */
  }
}

/* ---------------------------------------------------------------- K4 masking */

// A column is sensitive when its name (the label and the key, lower-cased, as one string) contains any of these
// — a substring, so passwordhash, accessToken and emailaddress are caught; over-masking is the safe side.
const SENSITIVE_PARTS = ["password", "passwd", "pwd", "passphrase", "token", "secret", "credential", "email", "mail", "phone", "mobile", "ssn", "iban", "cvv", "salt", "key", "passport", "密码", "口令", "令牌", "密钥", "邮箱", "手机", "电话", "身份证", "银行卡", "パスワード", "トークン", "秘密", "メール", "電話"];
const EMAIL = /[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+/g;
// digits with the usual separators between them: card numbers, phone numbers (+81 (90) 1234-5678, 138 0013 8000)
const NUMBERISH = /\+?\(?\d[\d\s().-]{6,}\d/g;
export const MASK = "***";

// The user's own names: lower-cased substrings.
export function parseExtra(text) {
  return String(text || "")
    .split(/[,\n;]/)
    .map((s) => s.trim().toLowerCase())
    .filter(Boolean);
}

export function isSensitiveColumn(name, extra) {
  const all = (Array.isArray(name) ? name : [name]).map((n) => String(n || "").toLowerCase()).join(" ");
  return SENSITIVE_PARTS.some((p) => all.includes(p)) || (extra || []).some((e) => all.includes(e));
}

export function maskText(value, maxCell) {
  let s = value === null || value === undefined ? "" : String(value);
  s = s.replace(EMAIL, "[email]").replace(NUMBERISH, (m) => (m.replace(/\D/g, "").length < 8 || /^\d{4}-\d{2}-\d{2}\b/.test(m) ? m : "[number]"));
  if (maxCell > 0 && s.length > maxCell) s = `${s.slice(0, maxCell)}…`;
  return s;
}

// A table result → { columns, rows, masked: [labels], total, shown }. Whole columns with a sensitive name are
// masked; every cell loses emails and long digit strings and is cut; only the first `maxRows` rows go.
export function redactTable(output, opts) {
  const o = { maxRows: 20, maxCell: 200, extra: [], ...(opts || {}) };
  const columns = Array.isArray(output.columns) ? output.columns : [];
  const all = Array.isArray(output.rows) ? output.rows : [];
  const hidden = columns.map((c) => isSensitiveColumn([c.label, c.key], o.extra));
  const rows = all.slice(0, o.maxRows).map((r) => columns.map((_, i) => (hidden[i] ? MASK : maskText(r[i], o.maxCell))));
  return {
    columns: columns.map((c) => String(c.label || c.key)),
    rows,
    masked: columns.filter((_, i) => hidden[i]).map((c) => String(c.label || c.key)),
    total: typeof output.total === "number" ? output.total : all.length,
    shown: rows.length,
  };
}

const cell = (v) => String(v).replace(/\|/g, "\\|").replace(/\r?\n/g, " ");
export function markdownTable(t) {
  if (t.columns.length === 0) return "";
  const head = `| ${t.columns.map(cell).join(" | ")} |`;
  const sep = `| ${t.columns.map(() => "---").join(" | ")} |`;
  return [head, sep, ...t.rows.map((r) => `| ${r.map(cell).join(" | ")} |`)].join("\n");
}

/* ---------------------------------------------------------------- request text */

function describeSource(ctx, meta) {
  const m = meta || {};
  return [m.plugin, m.kind].filter(Boolean).join(" / ") || tr(ctx, "request.unknownSource");
}

// The Markdown the user sees and edits: the task, the (masked) result, a note on what was left out.
export function buildRequest(ctx, read, opts) {
  const meta = read.meta || {};
  const out = read.output || {};
  const lines = [`# ${tr(ctx, "request.title")}`, "", `## ${tr(ctx, "request.task")}`, "", tr(ctx, "request.task.default"), "", `## ${tr(ctx, "request.result", { source: describeSource(ctx, meta) })}`, ""];
  const notes = [];
  if (out.type === "table") {
    const t = redactTable(out, opts);
    lines.push(markdownTable(t));
    if (t.shown < t.total) notes.push(tr(ctx, "note.rows", { shown: t.shown, total: t.total }));
    if (t.masked.length > 0) notes.push(tr(ctx, "note.masked", { columns: t.masked.join(", ") }));
    notes.push(tr(ctx, "note.cells", { max: (opts && opts.maxCell) || 200 }));
  } else if (out.type === "text") {
    const s = maskText(out.text, 0);
    lines.push(s.length > TEXT_MAX ? `${s.slice(0, TEXT_MAX)}…` : s);
    if (s.length > TEXT_MAX) notes.push(tr(ctx, "note.text", { max: TEXT_MAX }));
  }
  if (notes.length > 0) lines.push("", ...notes.map((n) => `> ${n}`));
  return lines.join("\n");
}

/* ---------------------------------------------------------------- the provider call */

// Calls the chat of the connection's plugin. Returns the answer, or throws the words for the user.
async function chat(ctx, connection, input) {
  let res;
  try {
    res = await ctx.host.interfaces.call(IFACE, "chat", input, { resource: connection.id });
  } catch (e) {
    if (e && e.code === "invalid" && e.params && (e.params.reason === "noImplementation" || e.params.reason === "wrongInterface")) throw new Error(tr(ctx, "error.noProvider", { connection: connection.name }));
    throw e;
  }
  res = res && res.data ? res.data : res; // D441: the structured answer is `data`; `output` is only words
  if (res && res.error) throw new Error(tr(ctx, `error.chat.${CHAT_ERRORS.includes(res.error.code) ? res.error.code : "other"}`, { message: res.error.message || "", seconds: res.error.retryAfter || "" }));
  if (!res || typeof res.text !== "string") throw new Error(tr(ctx, "error.chat.other", { message: "" }));
  if (res.stop === "refusal") throw new Error(tr(ctx, "error.chat.refusal"));
  return res;
}

const CHAT_ERRORS = ["auth", "rateLimit", "overloaded", "timeout", "tooLong", "refusal", "network", "other"];
const usageText = (u) => (u && typeof u === "object" ? `${u.input || 0} / ${u.output || 0}` : "");

/* ---------------------------------------------------------------- the analysis page */

export async function connectionLine(ctx, given) {
  try {
    const c = await pickConnection(ctx, given);
    return { text: tr(ctx, "info.connection", { connection: c.name, model: c.model || tr(ctx, "info.modelDefault") }), connection: c };
  } catch (e) {
    return { text: String(e.message || e), danger: true, connection: null };
  }
}

/* ---------------------------------------------------------------- K2 folder sync */

async function walkDocs(ctx, dir, found, depth) {
  if (depth > 6 || found.length >= DOC_MAX_FILES) return;
  let offset = 0;
  for (;;) {
    const page = await ctx.host.files.list(dir, { offset, limit: PAGE });
    for (const e of page.entries || []) {
      if (e.hidden || String(e.name).startsWith(".")) continue;
      if (e.dir) await walkDocs(ctx, e.path, found, depth + 1);
      else if (DOC_FILE.test(e.name) && found.length < DOC_MAX_FILES) found.push(e);
    }
    if (page.next === undefined || page.next === null) return;
    offset = page.next;
  }
}

function underRoot(path, roots) {
  const p = String(path).replace(/\/+$/, "");
  return (roots || []).some((r) => {
    const base = String(typeof r === "string" ? r : r.path || "").replace(/\/+$/, "");
    return base !== "" && (p === base || p.startsWith(`${base}/`));
  });
}

export async function syncDocs(ctx) {
  const folder = (await setting(ctx, "docFolder", "")).trim();
  if (!folder) throw new Error(tr(ctx, "error.noFolder"));
  if (!underRoot(folder, await ctx.host.files.roots())) throw new Error(tr(ctx, "error.folderNotAuthorized", { folder }));
  const found = [];
  await walkDocs(ctx, folder, found, 0);
  const batch = [];
  for (const e of found) {
    let text = "";
    try {
      text = String((await ctx.host.files.readText(e.path)).text || "").slice(0, DOC_MAX_CHARS);
    } catch (err) {
      continue;
    }
    batch.push({ key: e.path, name: e.name, body: { path: e.path, text } });
  }
  await ctx.host.resources.upsertByKey(KIND_DOC, batch, found.length >= DOC_MAX_FILES ? {} : { othersMissing: true });
  return batch.length;
}

/* ---------------------------------------------------------------- plugin */

// What chat.js uses of this plugin's helpers.
const deps = { KIND: KIND_ANALYSIS, tr, policyOf, pickConnection, connectionLine, chat, audit, maskText, isSensitiveColumn, redactTable, markdownTable, estimateTokens, MASK, filled, setting, settingNumber, parseExtra, usageText };

export default {
  activate(host) {
    host.pages.handle("doc", {
      async render(ctx) {
        const b = (ctx.resource && ctx.resource.body) || {};
        // A document is a template too (D466): {{name}} shows the tab's environment's value.
        const text = String(b.text || "");
        const strip = await holeStrip(ctx, holeNames(text));
        return { view: [{ type: "text", id: "path", text: String(b.path || ""), tone: "muted" }, ...(strip ? [strip] : []), { type: "text", id: "text", text: await filled(ctx, text), format: "markdown" }], readOnly: true };
      },
    });

    host.pages.handle("analysis", {
      async render(ctx) {
        return renderChat(ctx, deps);
      },
      onEvent(ctx, event) {
        return chatEvent(ctx, event, deps);
      },
    });

    host.kinds.handle(KIND_ANALYSIS, {
      drop(ctx, ev) {
        return dropOnChat(ctx, ev, deps);
      },
    });

    // D479: the shell's "AI chat" button (interface onedesk.assist/2).
    host.commands.handle("openChat", (ctx, context) => openChat(ctx, context, deps));

    // K2, from the command palette (the only way in): the document folder → reference documents.
    host.commands.handle("syncDocs", async (ctx) => {
      try {
        const n = await syncDocs(ctx);
        return [{ type: "toast", message: tr(ctx, "summary.synced", { count: n }), tone: "success" }];
      } catch (e) {
        return [{ type: "toast", message: String((e && e.message) || e), tone: "danger" }];
      }
    });

    // K1 (result action): the user clicked "Analyze" on a run's result → a draft to look at, nothing sent.
    host.actions.handle("analyze", async (ctx, input) => {
      await requireAllowed(ctx);
      const runId = String((input && input.runId) || (ctx.args && ctx.args.runId) || "");
      if (!runId) throw new Error(tr(ctx, "error.noRun"));
      const read = await ctx.host.runs.read(runId);
      if (!read || !read.output) throw new Error(tr(ctx, "error.noResult"));
      const maxRows = await settingNumber(ctx, "maxRows", 20);
      const maxCell = await settingNumber(ctx, "maxCell", 200);
      const extra = parseExtra(await setting(ctx, "sensitiveColumns", ""));
      // D479: a chat about this result: the (masked) result goes along as material, the description is the request.
      const runText = buildRequest(ctx, read, { maxRows, maxCell, extra });
      const rid = read.meta && typeof read.meta.resource === "string" ? read.meta.resource : "";
      const created = await ctx.host.resources.create({
        kind: KIND_ANALYSIS,
        name: tr(ctx, "analysis.defaultName", { date: new Date().toISOString().slice(0, 10) }),
        description: tr(ctx, "request.task.default"),
        body: { mode: "", system: "", request: "", docs: "[]", runId, runText, connectionId: "", target: "", targetTab: "", targetName: "", refs: rid ? [rid] : [], turns: [] },
      });
      return { output: { type: "link", label: created.name || tr(ctx, "analysis.new"), target: `resource:${created.id}` }, summary: { message: tr(ctx, "summary.draft") } };
    });

    // K3: only now does anything leave: a chat sends its turn (chat.js).
    host.actions.handle("send", async (ctx, input) => {
      await requireAllowed(ctx);
      const res = ctx.resource;
      if (!res) throw new Error(tr(ctx, "error.noRun"));
      return sendChat(ctx, input, deps);
    });

    // D479: empties the conversation (its description, material and target stay).
    host.actions.handle("clear", (ctx) => clearChat(ctx, deps));

    // K2: folder → document resources.
    host.actions.handle("syncDocs", async (ctx) => {
      const n = await syncDocs(ctx);
      const message = tr(ctx, "summary.synced", { count: n });
      return { output: { type: "text", text: message }, summary: { message } };
    });
  },
};
