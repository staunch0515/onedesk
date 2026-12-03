// The jabiz connector (stage 4.5c, docs/blueprint/stages/4-5-web.md §13): jabiz's back office inside OneDesk.
//
// - How jabiz signs in (`onedesk.connector/1` → `describe`): user name and password on the `admin` entry, a code at
//   sign-in when jabiz asks for one (`status: MFA_REQUIRED` + `challenge`), a fresh TOTP code before the actions that
//   need one (403 with the rule `MFA_REQUIRED`), the person's real address. The token stays in the host's memory.
// - Every request goes through the connection ("onedesk.connection/1"): this code never sees a password or a token.
// - The tree grows from jabiz's own description (`GET /api/meta/console`, docs/handoff/jabiz-console-api.md):
//   groups are folders, list pages are tables jabiz pages, sorts and filters, a row opens its detail page; controlled
//   settings are proposed here and published here by another person; pages this connector cannot draw (a `kind` or
//   `format` it does not know) open on the old admin page.
// - "Export" takes the table on screen whole, with its filters and sorts, as jabiz exports it (a file the connection
//   downloads and hands over); "Find" searches an object by the name it is shown by and opens it.
// - jabiz's to-dos are a source of the "To do" list (`onedesk.task-source/1`); an approval is decided here.
// - The three catalogs are asked with `If-None-Match` and kept in memory while OneDesk runs (drawing a page writes
//   nothing, so not in the plugin's storage).
// - Column names are compared without case: jabiz answers rows with lower-case keys.

const CONN = "onedesk.connection/1";
export const ME = "org.onedesk.jabiz";
const TREE = "jabiz";
/** The console description formats this connector draws. */
export const FORMATS = [1];
/** Where jabiz's old admin pages live under the system's address. */
export const ADMIN = "/admin";
/** Rows per page jabiz is asked for (it may give fewer: `maxQueryBatchSize`). */
export const PAGE_SIZE = 50;
const MAX_TASKS = 200;
const MAX_ROW_ACTIONS = 4;
const SEP = "|";

function tr(ctx, key, vars) {
  const label = ctx.t(key);
  let text = typeof label === "string" ? label : (label && (label[ctx.locale] || label["en-US"])) || key;
  for (const k of Object.keys(vars || {})) text = text.split(`{${k}}`).join(String(vars[k]));
  return text;
}

// ---- keys: "<kind>|<connection>|<part>|<part>", each part URI-encoded ----------------------------------------------

export const keyOf = (...parts) => parts.map((p) => encodeURIComponent(String(p))).join(SEP);
export const partsOf = (key) => String(key || "").split(SEP).map((p) => {
  try {
    return decodeURIComponent(p);
  } catch (e) {
    return p;
  }
});
const target = (key) => `node:${ME}:${TREE}/${encodeURIComponent(key)}`;

// ---- how jabiz signs in ------------------------------------------------------------------------------------------

const JSON_HEADERS = { "content-type": "application/json" };

export function describe(ctx) {
  return {
    label: "jabiz",
    logins: [
      {
        id: "password",
        kind: "password",
        label: ctx.t("login.password"),
        request: { method: "POST", path: "/api/auth/login", headers: JSON_HEADERS, body: { userName: "{{user}}", password: "{{once:password|json}}", entry: "admin" } },
        // jabiz's sign-out wants the refresh token: the host keeps it with the session (D566).
        capture: { from: "json:/accessToken", also: { refresh: "json:/refreshToken" } },
        challenge: {
          when: { json: "/status", equals: "MFA_REQUIRED" },
          take: "/challenge",
          request: { method: "POST", path: "/api/auth/challenge/verify", headers: JSON_HEADERS, body: { challenge: "{{challenge}}", code: "{{once:code|json}}" } },
        },
      },
    ],
    // jabiz does not let a back-office sign-in stay on a device.
    sessionStorage: "memory",
    auth: { header: "Authorization", value: "Bearer {{session}}" },
    logout: { method: "POST", path: "/api/auth/logout", headers: { ...JSON_HEADERS, Authorization: "Bearer {{session}}" }, body: { entry: "admin", refreshToken: "{{session.refresh|json}}" } },
    stepUp: {
      when: { status: 403, json: "/violations/0/ruleCode", equals: "MFA_REQUIRED" },
      ask: { title: ctx.t("stepUp.title"), message: ctx.t("stepUp.message"), fields: [{ name: "code", label: ctx.t("stepUp.code"), secret: true, kind: "code" }] },
      request: { method: "POST", path: "/api/auth/step-up", headers: { ...JSON_HEADERS, Authorization: "Bearer {{session}}" }, body: { code: "{{once:code|json}}" } },
      capture: { from: "json:/accessToken" },
    },
    realAddress: true,
  };
}

// ---- talking to jabiz through the connection ---------------------------------------------------------------------

async function connections(ctx) {
  try {
    const list = await ctx.host.interfaces.resources(CONN);
    return (Array.isArray(list) ? list : []).filter((r) => r && r.fields && r.fields.connector === ME);
  } catch (e) {
    return [];
  }
}

// The connection's address when it is a plain one (`{{…}}` parameters are filled by the connection, not here).
export function baseOf(c) {
  const url = c && c.fields && typeof c.fields.url === "string" ? c.fields.url.trim() : "";
  return /^https?:\/\//i.test(url) && !url.includes("{{") ? url.replace(/\/+$/, "") : "";
}

export function legacyUrl(c, path) {
  const base = baseOf(c);
  if (!base || typeof path !== "string" || !path.startsWith("/")) return null;
  return `${base}${ADMIN}${path}`;
}

async function call(ctx, conn, req) {
  const headers = { ...(req.headers || {}), "accept-language": ctx.locale || "en-US" };
  if (req.body !== undefined) headers["content-type"] = "application/json";
  let r;
  try {
    r = await ctx.host.interfaces.call(CONN, "request", { ...req, headers, inline: true }, { resource: conn });
  } catch (e) {
    return { status: 0, error: (e && e.message) || "failed" };
  }
  if (!r || !r.data) return { status: 0, error: "noAnswer" };
  // `toFile`: the answer is a file in this plugin's data folder (the kernel moved it here).
  return r.output && typeof r.output.file === "string" ? { ...r.data, file: r.output.file } : r.data;
}

export function parse(text) {
  try {
    return JSON.parse(text || "null");
  } catch (e) {
    return null;
  }
}

// What jabiz said went wrong, in its own words (it answers in the interface language).
export function problemText(ctx, d) {
  if (!d) return tr(ctx, "error.noAnswer");
  if (d.error === "noSession") return tr(ctx, "error.notSignedIn");
  if (d.error) return tr(ctx, "error.unreachable", { reason: d.error });
  const p = parse(d.body) || {};
  const said = Array.isArray(p.violations) ? p.violations.map((v) => v && v.message).filter((m) => typeof m === "string" && m) : [];
  if (said.length > 0) return said.join("\n");
  if (typeof p.detail === "string" && p.detail) return p.detail;
  if (d.status === 409) return tr(ctx, "error.conflict");
  return tr(ctx, "error.status", { status: d.status });
}

const failed = (d) => !d || d.error || !(d.status >= 200 && d.status < 300);

// The catalogs and the console description, with their ETags, by connection, language and path.
const cache = new Map();

export async function meta(ctx, conn, path) {
  const key = `${conn}${SEP}${ctx.locale || "en-US"}${SEP}${path}`;
  const kept = cache.get(key);
  const d = await call(ctx, conn, { method: "GET", path, ...(kept ? { headers: { "if-none-match": kept.etag } } : {}) });
  if (kept && d.status === 304) return { data: kept.data };
  if (failed(d)) return { problem: problemText(ctx, d) };
  const data = parse(d.body);
  const etag = d.headers && (d.headers.etag || d.headers.ETag);
  if (etag) cache.set(key, { etag, data });
  return { data };
}
export const forgetMeta = () => cache.clear();

// ---- tables jabiz pages, sorts and filters (§8.1 of the API notes ↔ D563) -----------------------------------------

const OPS = { eq: "eq", ne: "ne", in: "in", isNull: "empty", isNotNull: "notEmpty", like: "contains", between: "between" };
const BACK = { eq: "eq", ne: "ne", in: "in", empty: "isNull", notEmpty: "isNotNull", contains: "like", between: "between" };

const lower = (s) => String(s || "").toLowerCase();
export const cell = (row, name) => {
  if (!row) return undefined;
  if (name in row) return row[name];
  const k = Object.keys(row).find((x) => lower(x) === lower(name));
  return k === undefined ? undefined : row[k];
};
const text = (v) => (v === null || v === undefined ? "" : typeof v === "object" ? JSON.stringify(v) : String(v));

// One OneDesk filter as jabiz's: `contains` is a LIKE with `%` around it; `between` gives `from` and `to`.
export function toJabizFilter(f) {
  const op = BACK[f.op];
  if (!op) return null;
  if (op === "isNull" || op === "isNotNull") return { field: f.column, op };
  if (op === "between") return Array.isArray(f.value) ? { field: f.column, op, from: f.value[0], to: f.value[1] } : null;
  if (op === "in") return { field: f.column, op, values: Array.isArray(f.value) ? f.value : [f.value] };
  if (op === "like") return { field: f.column, op, value: `%${String(f.value ?? "")}%` };
  return { field: f.column, op, value: f.value };
}

export function readQuery(ctx, param) {
  const q = parse((ctx.params && ctx.params[param]) || "") || {};
  return { offset: Math.max(0, Number(q.offset) || 0), sorts: Array.isArray(q.sorts) ? q.sorts : [], filters: Array.isArray(q.filters) ? q.filters : [] };
}

// A page of a SQL template as a server-paged table. `opts`: { id, param, params, opens(row) → target, actions, legacy }.
export async function templateTable(ctx, conn, catalog, template, opts) {
  const entry = (catalog || []).find((q) => q && q.id === template);
  if (!entry) return [{ type: "text", id: `${opts.id}-missing`, text: tr(ctx, "error.noTemplate", { id: template }), tone: "muted" }];
  const q = readQuery(ctx, opts.param);
  const results = Array.isArray(entry.results) ? entry.results : [];
  const sortable = new Set((entry.sorts || []).map(lower));
  const filterable = new Set((entry.filters || []).map(lower));
  const sorts = q.sorts.filter((s) => s && sortable.has(lower(s.column)));
  const filters = q.filters.filter((f) => f && filterable.has(lower(f.column)) && BACK[f.op]);
  const body = {
    params: opts.params || {},
    filters: filters.map(toJabizFilter).filter(Boolean),
    sorts: sorts.map((s) => ({ field: s.column, asc: s.asc !== false })),
    offset: q.offset,
    limit: PAGE_SIZE,
    count: true,
  };
  const d = await call(ctx, conn, { method: "POST", path: `/api/queries/${encodeURIComponent(template)}`, body });
  if (failed(d)) return [{ type: "text", id: `${opts.id}-problem`, text: problemText(ctx, d), tone: "danger" }];
  const page = parse(d.body) || {};
  const items = Array.isArray(page.items) ? page.items : [];
  const limit = Math.min(500, Math.max(1, Number(page.limit) || PAGE_SIZE, items.length));
  const node = {
    type: "table",
    id: opts.id,
    columns: results.map((r) => ({ key: r.name, label: String(r.label || r.name) })),
    rows: items.map((row) => results.map((r) => text(cell(row, r.name)))),
    queryParam: opts.param,
    paging: { offset: q.offset, limit, ...(typeof page.total === "number" ? { total: Math.max(page.total, q.offset + items.length) } : {}) },
    sortable: results.filter((r) => sortable.has(lower(r.name))).map((r) => r.name),
    sorts,
    filterable: results
      .filter((r) => filterable.has(lower(r.name)))
      .map((r) => ({ column: r.name, operators: [...new Set((r.operators || ["eq"]).map((o) => OPS[o]).filter(Boolean))] }))
      .filter((f) => f.operators.length > 0),
    filters,
  };
  if (opts.opens) node.rowTargets = items.map((row) => opts.opens(row));
  const actions = (opts.actions || []).slice(0, MAX_ROW_ACTIONS);
  if (actions.length > 0) {
    node.rowActions = actions.map((a, i) => ({ id: `ra${i}`, label: String(a.label || a.process), icon: "play" }));
    // What a row's buttons need, carried back as `ctx.row` (a page event cannot ask jabiz again).
    node.rowKeys = items.map((row) => JSON.stringify(actions.map((a) => prefill(a, row))).slice(0, 1000));
  }
  return [node];
}

// A process to run, filled from a row (or a detail page's summary): `{ p, v, fixed, start }`.
export function prefill(action, row) {
  const fixed = {};
  const start = {};
  for (const [input, from] of Object.entries((action && action.inputs) || {})) {
    if (!from || typeof from.column !== "string") continue;
    const v = cell(row, from.column);
    if (v === undefined) continue;
    if (from.fixed === false) start[input] = text(v);
    else fixed[input] = v;
  }
  return { p: action.process, v: action.version ?? "latest", fixed, start };
}

const formTarget = (conn, pre) => target(keyOf("f", conn, pre.p, pre.v, JSON.stringify(pre.fixed || {})));

// ---- pages -------------------------------------------------------------------------------------------------------

const muted = (id, t) => ({ type: "text", id, text: t, tone: "muted" });

async function consoleOf(ctx, conn) {
  const got = await meta(ctx, conn, "/api/meta/console");
  if (got.problem) return got;
  const d = got.data || {};
  if (!FORMATS.includes(d.format)) return { unknown: true, data: d };
  return { data: { groups: Array.isArray(d.groups) ? d.groups : [], pages: Array.isArray(d.pages) ? d.pages : [] } };
}

const findPage = (desc, id) => (desc.pages || []).find((p) => p && (p.id === id || (Array.isArray(p.formerIds) && p.formerIds.includes(id))));

async function catalogOf(ctx, conn, path) {
  const got = await meta(ctx, conn, path);
  return got.problem ? { problem: got.problem } : { list: Array.isArray(got.data) ? got.data : (got.data && got.data.items) || [] };
}

// A table of buttons that open a process's form (page actions, a detail page's actions), filled from `row`.
function actionsTable(ctx, id, actions, row) {
  if (!Array.isArray(actions) || actions.length === 0) return [];
  return [
    {
      type: "table",
      id,
      columns: [{ key: "action", label: tr(ctx, "col.action") }],
      rows: actions.map((a) => [String(a.label || a.process)]),
      rowKeys: actions.map((a) => JSON.stringify([prefill(a, row || {})]).slice(0, 1000)),
      rowActions: [{ id: "ra0", label: tr(ctx, "action.openForm"), icon: "play" }],
    },
  ];
}

async function listPage(ctx, c, desc, page) {
  const queries = await catalogOf(ctx, c.id, "/api/meta/queries");
  if (queries.problem) return [{ type: "text", id: "problem", text: queries.problem, tone: "danger" }];
  const opens = page.opens && findPage(desc, page.opens.page);
  const sources = Array.isArray(page.tabs) && page.tabs.length > 0 ? page.tabs : [{ id: "main", source: page.source }];
  const view = [];
  for (let i = 0; i < sources.length; i++) {
    const tab = sources[i];
    const src = (tab && tab.source) || {};
    if (sources.length > 1) view.push({ type: "text", id: `h${i}`, text: `### ${tab.label || tab.id}`, format: "markdown" });
    view.push(
      ...(await templateTable(ctx, c.id, queries.list, src.template, {
        id: `t${i}`,
        param: `view.q${i}`,
        params: src.params || {},
        opens: opens && page.opens.column ? (row) => target(keyOf("d", c.id, opens.id, text(cell(row, page.opens.column)))) : null,
        actions: page.rowActions,
      })),
    );
  }
  view.push(...actionsTable(ctx, "page-actions", page.pageActions, {}));
  if (sources.length > 1) {
    const options = sources.map((tab, i) => ({ value: String(i), label: String((tab && (tab.label || tab.id)) || i + 1) }));
    view.push({ type: "form", id: "export", layout: "stack", fields: [{ name: "exportTab", label: tr(ctx, "export.tab"), kind: "enum", param: true, options }] });
  }
  return view;
}

async function detailPage(ctx, c, desc, page, value) {
  const queries = await catalogOf(ctx, c.id, "/api/meta/queries");
  if (queries.problem) return [{ type: "text", id: "problem", text: queries.problem, tone: "danger" }];
  const params = { [page.key]: value };
  const view = [];
  let summary = {};
  if (page.summary && page.summary.template) {
    const entry = queries.list.find((q) => q && q.id === page.summary.template);
    const d = await call(ctx, c.id, { method: "POST", path: `/api/queries/${encodeURIComponent(page.summary.template)}`, body: { params, offset: 0, limit: 1, count: false } });
    if (failed(d)) return [{ type: "text", id: "problem", text: problemText(ctx, d), tone: "danger" }];
    summary = ((parse(d.body) || {}).items || [])[0] || {};
    const results = (entry && entry.results) || Object.keys(summary).map((name) => ({ name, label: name }));
    view.push({
      type: "table",
      id: "summary",
      columns: [{ key: "field", label: tr(ctx, "col.field") }, { key: "value", label: tr(ctx, "col.value") }],
      rows: results.map((r) => [String(r.label || r.name), text(cell(summary, r.name))]),
    });
  }
  const request = page.approval && page.approval.column ? text(cell(summary, page.approval.column)) : "";
  if (request) view.push({ type: "link", id: "approval", label: tr(ctx, "detail.approval"), target: target(keyOf("a", c.id, request)) });
  const legacy = [];
  for (const [i, s] of (page.sections || []).entries()) {
    if (!s) continue;
    if (s.legacy) {
      legacy.push(s);
      continue;
    }
    if (!s.template) continue;
    view.push({ type: "text", id: `sh${i}`, text: `### ${s.label || s.id}`, format: "markdown" });
    view.push(...(await templateTable(ctx, c.id, queries.list, s.template, { id: `s${i}`, param: `view.s${i}`, params })));
  }
  if (legacy.length > 0) {
    view.push({
      type: "table",
      id: "legacy",
      columns: [{ key: "section", label: tr(ctx, "col.elsewhere") }],
      rows: legacy.map((s) => [String(s.label || s.id)]),
      rowKeys: legacy.map((s) => String(s.legacy).split(`{${page.key}}`).join(encodeURIComponent(value)).slice(0, 1000)),
      rowActions: [{ id: "legacy", label: tr(ctx, "action.openLegacy"), icon: "external-link" }],
    });
  }
  view.push(...actionsTable(ctx, "detail-actions", page.actions, summary));
  return view;
}

// The JSON Schema of a process's input as form fields (`param: true`; what a row fixed is shown, not asked).
export function schemaFields(schema, fixed) {
  const props = (schema && schema.properties) || {};
  const required = new Set(Array.isArray(schema && schema.required) ? schema.required : []);
  const fields = [];
  for (const [name, p] of Object.entries(props)) {
    if (Object.prototype.hasOwnProperty.call(fixed || {}, name) || !p || typeof p !== "object") continue;
    const label = typeof p.title === "string" && p.title ? p.title : name;
    const f = { name, label, param: true };
    if (Array.isArray(p.enum)) {
      f.kind = "enum";
      f.options = p.enum.map((v) => ({ value: String(v), label: String(v) }));
    } else if (p.type === "boolean") f.kind = "boolean";
    else if (p.type === "integer" || p.type === "number") f.kind = "number";
    else if (p.format === "date") f.kind = "date";
    else if (p.format === "date-time") f.kind = "datetime";
    else if (p.type === "object" || p.type === "array") f.kind = "code";
    else f.kind = typeof p.maxLength === "number" && p.maxLength <= 200 ? "text" : "longtext";
    if (typeof p.description === "string" && p.description) f.hint = p.description;
    if (required.has(name)) f.required = true;
    fields.push(f);
  }
  return fields;
}

// What the person typed, typed as the schema says (the form holds text).
export function typedInput(schema, fixed, params) {
  const props = (schema && schema.properties) || {};
  const out = { ...(fixed || {}) };
  for (const [name, p] of Object.entries(props)) {
    if (Object.prototype.hasOwnProperty.call(out, name)) continue;
    const raw = params ? params[name] : undefined;
    if (raw === undefined || raw === "") continue;
    if (p && (p.type === "integer" || p.type === "number") && Number.isFinite(Number(raw))) out[name] = Number(raw);
    else if (p && p.type === "boolean") out[name] = raw === "true";
    else if (p && (p.type === "object" || p.type === "array")) out[name] = parse(raw) ?? raw;
    else out[name] = raw;
  }
  return out;
}

async function processOf(ctx, conn, name, version) {
  const cat = await catalogOf(ctx, conn, "/api/meta/processes");
  if (cat.problem) return { problem: cat.problem };
  const all = cat.list.filter((p) => p && p.name === name);
  const entry = version === "latest" ? all.find((p) => p.latest) || all[all.length - 1] : all.find((p) => String(p.version) === String(version));
  return entry ? { entry } : { problem: tr(ctx, "error.noProcess", { name }) };
}

async function formPage(ctx, c, name, version, fixed) {
  const got = await processOf(ctx, c.id, name, version);
  if (got.problem) return { view: [{ type: "text", id: "problem", text: got.problem, tone: "danger" }] };
  const e = got.entry;
  const view = [];
  if (e.requiresMfa) view.push(muted("mfa", tr(ctx, "form.mfa")));
  const given = Object.entries(fixed || {});
  if (given.length > 0) {
    view.push({ type: "table", id: "given", columns: [{ key: "field", label: tr(ctx, "col.field") }, { key: "value", label: tr(ctx, "col.value") }], rows: given.map(([k, v]) => [String(((e.input || {}).properties || {})[k]?.title || k), text(v)]) });
  }
  const fields = schemaFields(e.input, fixed);
  if (fields.length > 0) view.push({ type: "form", id: "input", layout: "stack", fields });
  return { view, title: String(e.label || e.name), actions: ["submit"] };
}

async function tasksOf(ctx, conn) {
  const d = await call(ctx, conn, { method: "GET", path: `/api/tasks/mine?limit=${MAX_TASKS}` });
  if (failed(d)) return { problem: problemText(ctx, d) };
  const body = parse(d.body) || {};
  return { tasks: Array.isArray(body.tasks) ? body.tasks : [] };
}

// Where a to-do opens: an approval on its page here; another kind where jabiz keeps it (its old admin page).
export function taskKey(conn, t) {
  if (t.type === "approval" && t.subjectId) return keyOf("a", conn, t.subjectId, t.taskId);
  return keyOf("t", conn, t.taskId);
}
const taskTarget = (conn, t) => target(taskKey(conn, t));

async function approvalPage(ctx, c, request, taskId) {
  const got = await tasksOf(ctx, c.id);
  if (got.problem) return { view: [{ type: "text", id: "problem", text: got.problem, tone: "danger" }] };
  const t = got.tasks.find((x) => x && (x.taskId === taskId || (x.type === "approval" && x.subjectId === request))) || {};
  const lines = [`### ${t.title || tr(ctx, "approval.title")}`];
  if (t.createdTime) lines.push(tr(ctx, "approval.since", { at: t.createdTime }));
  if (t.dueTime) lines.push(tr(ctx, "approval.due", { at: t.dueTime }));
  return {
    title: String(t.title || tr(ctx, "approval.title")),
    view: [
      { type: "text", id: "what", text: lines.join("\n\n"), format: "markdown" },
      { type: "form", id: "decide", layout: "stack", fields: [{ name: "reason", label: tr(ctx, "approval.reason"), kind: "longtext", param: true, hint: tr(ctx, "approval.reasonHint") }] },
    ],
    actions: ["approve", "reject"],
  };
}

async function taskPage(ctx, c, taskId) {
  const got = await tasksOf(ctx, c.id);
  if (got.problem) return { view: [{ type: "text", id: "problem", text: got.problem, tone: "danger" }] };
  const t = got.tasks.find((x) => x && x.taskId === taskId);
  if (!t) return { view: [muted("gone", tr(ctx, "task.gone"))] };
  const view = [{ type: "text", id: "what", text: `### ${t.title || taskId}`, format: "markdown" }];
  if (t.link) view.push({ type: "table", id: "legacy", columns: [{ key: "section", label: tr(ctx, "col.elsewhere") }], rows: [[String(t.title || taskId)]], rowKeys: [String(t.link).slice(0, 1000)], rowActions: [{ id: "legacy", label: tr(ctx, "action.openLegacy"), icon: "external-link" }] });
  return { view, title: String(t.title || taskId) };
}

// ---- export: the whole table as jabiz exports it, with the filters and sorts on screen (§8.1 of the API notes) ----

/** Most rows a result shows (the rest of a kept export is still saved whole, D566). */
export const MAX_SHOWN = 10000;

// RFC 4180 CSV text → rows of text (a leading byte-order mark is dropped).
export function parseCsv(textIn, max) {
  const t = String(textIn || "").replace(/^﻿/, "");
  const rows = [];
  let row = [];
  let field = "";
  let quoted = false;
  let i = 0;
  const end = () => {
    row.push(field);
    field = "";
  };
  while (i < t.length) {
    const ch = t[i];
    if (quoted) {
      if (ch === '"' && t[i + 1] === '"') {
        field += '"';
        i += 2;
        continue;
      }
      if (ch === '"') quoted = false;
      else field += ch;
      i++;
      continue;
    }
    if (ch === '"') quoted = true;
    else if (ch === ",") end();
    else if (ch === "\n" || ch === "\r") {
      end();
      if (!(row.length === 1 && row[0] === "")) rows.push(row);
      row = [];
      if (ch === "\r" && t[i + 1] === "\n") i++;
      if (max && rows.length > max) return rows;
    } else field += ch;
    i++;
  }
  if (field !== "" || row.length > 0) {
    end();
    rows.push(row);
  }
  return rows;
}

// Whether jabiz marks the template's results as personal information (then the export is shown, not kept).
export const personalTemplate = (entry) => !!(entry && (entry.personal === true || (entry.results || []).some((r) => r && r.personal === true)));

// The request body of a template with the filters and sorts the table holds now (`view.<…>`); jabiz ignores paging.
export function exportBody(ctx, entry, param, params) {
  const q = readQuery(ctx, param);
  const sortable = new Set(((entry && entry.sorts) || []).map(lower));
  const filterable = new Set(((entry && entry.filters) || []).map(lower));
  return {
    params: params || {},
    filters: q.filters.filter((f) => f && filterable.has(lower(f.column)) && BACK[f.op]).map(toJabizFilter).filter(Boolean),
    sorts: q.sorts.filter((x) => x && sortable.has(lower(x.column))).map((x) => ({ field: x.column, asc: x.asc !== false })),
  };
}

// Which table of a page the export takes: a data view has one; a list page with tabs, the one the form names.
async function exportSource(ctx, c, kind, a) {
  if (kind === "q") return { template: a, param: "view.q0", params: {}, title: a };
  const desc = await consoleOf(ctx, c.id);
  if (!desc.data || desc.unknown) return null;
  const page = findPage(desc.data, a);
  if (!page) return null;
  const tabs = Array.isArray(page.tabs) && page.tabs.length > 0 ? page.tabs : [{ id: "main", source: page.source }];
  const i = Math.min(tabs.length - 1, Math.max(0, Number((ctx.params && ctx.params.exportTab) || 0) || 0));
  const src = (tabs[i] && tabs[i].source) || {};
  return { template: src.template, param: `view.q${i}`, params: src.params || {}, title: String(page.label || page.id) };
}

// ---- finding an object by its display field (`GET /api/datasets/{id}/lookup`) and showing it ----------------------

const objectTarget = (conn, ds, id) => target(keyOf("o", conn, ds, id));

// A text jabiz gives in every language (`{ en, zh, ja }`) in the interface language.
export function localized(v, locale) {
  if (!v || typeof v !== "object" || Array.isArray(v)) return text(v);
  const lang = String(locale || "en").slice(0, 2);
  return text(v[lang] ?? v.en ?? Object.values(v)[0]);
}

async function datasetsOf(ctx, conn) {
  return catalogOf(ctx, conn, "/api/meta/datasets");
}

async function findPageView(ctx, c) {
  const ds = await datasetsOf(ctx, c.id);
  if (ds.problem) return { view: [{ type: "text", id: "problem", text: ds.problem, tone: "danger" }], actions: [] };
  const list = ds.list.filter((d) => d && typeof d.id === "string");
  const chosen = String((ctx.params && ctx.params.dataset) || (list[0] && list[0].id) || "");
  const q = String((ctx.params && ctx.params.q) || "").trim();
  const view = [
    {
      type: "form",
      id: "find",
      layout: "stack",
      fields: [
        { name: "dataset", label: tr(ctx, "find.what"), kind: "enum", param: true, options: list.map((d) => ({ value: d.id, label: String(d.label || d.id) })) },
        { name: "q", label: tr(ctx, "find.text"), kind: "text", param: true, hint: tr(ctx, "find.hint") },
      ],
    },
  ];
  if (!q || !chosen) return { title: tr(ctx, "tree.find"), view, actions: [] };
  const d = await call(ctx, c.id, { method: "GET", path: `/api/datasets/${encodeURIComponent(chosen)}/lookup?q=${encodeURIComponent(q.slice(0, 200))}&limit=20` });
  if (failed(d)) return { title: tr(ctx, "tree.find"), view: [...view, { type: "text", id: "problem", text: problemText(ctx, d), tone: "danger" }], actions: [] };
  const items = (parse(d.body) || []).filter((x) => x && x.id !== undefined && x.id !== null);
  if (items.length === 0) return { title: tr(ctx, "tree.find"), view: [...view, muted("none", tr(ctx, "find.none"))], actions: [] };
  view.push({
    type: "table",
    id: "found",
    columns: [{ key: "label", label: tr(ctx, "find.found") }],
    rows: items.map((x) => [localized(x.label, ctx.locale) || text(x.id)]),
    rowTargets: items.map((x) => objectTarget(c.id, chosen, text(x.id))),
  });
  return { title: tr(ctx, "tree.find"), view, actions: [] };
}

async function objectPage(ctx, c, ds, id) {
  const datasets = await datasetsOf(ctx, c.id);
  const entry = (datasets.list || []).find((d) => d && d.id === ds) || {};
  const d = await call(ctx, c.id, { method: "GET", path: `/api/datasets/${encodeURIComponent(ds)}/entities/${encodeURIComponent(id)}` });
  if (failed(d)) return { view: [{ type: "text", id: "problem", text: problemText(ctx, d), tone: "danger" }], actions: [] };
  const inst = parse(d.body) || {};
  const attrs = inst.attributes && typeof inst.attributes === "object" ? inst.attributes : {};
  const em = entry.entity ? await meta(ctx, c.id, `/api/meta/entities/${encodeURIComponent(entry.entity)}`) : {};
  const ent = (em && em.data) || {};
  const fields = Array.isArray(ent.fields) ? ent.fields.filter((f) => f && f.name) : Object.keys(attrs).map((name) => ({ name }));
  const refs = new Map((Array.isArray(ent.references) ? ent.references : []).filter((r) => r && r.field).map((r) => [r.field, r.targetEntity]));
  const title = ent.display ? localized(attrs[ent.display], ctx.locale) : "";
  const view = [
    {
      type: "table",
      id: "fields",
      columns: [{ key: "field", label: tr(ctx, "col.field") }, { key: "value", label: tr(ctx, "col.value") }],
      rows: fields.map((f) => [String(f.label || f.name), localized(attrs[f.name], ctx.locale)]),
    },
  ];
  // Related objects: a reference opens the object it names (in the dataset jabiz reads that entity from by default).
  const related = [];
  for (const [field, entity] of refs) {
    const v = attrs[field];
    if (v === null || v === undefined || v === "") continue;
    const into = (datasets.list || []).filter((x) => x && x.entity === entity).sort((x, y) => (y.isDefault === true) - (x.isDefault === true))[0];
    if (!into) continue;
    const f = fields.find((x) => x.name === field) || { name: field };
    related.push({ label: String(f.label || field), value: text(v), target: objectTarget(c.id, into.id, text(v)) });
  }
  if (related.length > 0) {
    view.push({ type: "text", id: "rh", text: `### ${tr(ctx, "object.related")}`, format: "markdown" });
    view.push({
      type: "table",
      id: "related",
      columns: [{ key: "field", label: tr(ctx, "col.field") }, { key: "value", label: tr(ctx, "col.value") }],
      rows: related.map((r) => [r.label, r.value]),
      rowTargets: related.map((r) => r.target),
    });
  }
  const h = await call(ctx, c.id, { method: "GET", path: `/api/datasets/${encodeURIComponent(ds)}/entities/${encodeURIComponent(id)}/history` });
  view.push({ type: "text", id: "hh", text: `### ${tr(ctx, "object.history")}`, format: "markdown" });
  if (failed(h)) view.push(muted("history", problemText(ctx, h)));
  else {
    const rows = (parse(h.body) || []).filter((x) => x && typeof x === "object").slice(0, 200);
    const keys = [...new Set(rows.flatMap((r) => Object.keys(r)))].slice(0, 12);
    if (rows.length === 0) view.push(muted("history", tr(ctx, "object.noHistory")));
    else view.push({ type: "table", id: "history", columns: keys.map((k) => ({ key: k, label: k })), rows: rows.map((r) => keys.map((k) => text(r[k]))) });
  }
  const legacy = `/data/${ds}/${encodeURIComponent(id)}`;
  view.push({ type: "table", id: "legacy", columns: [{ key: "section", label: tr(ctx, "col.elsewhere") }], rows: [[String(entry.label || ds)]], rowKeys: [legacy], rowActions: [{ id: "legacy", label: tr(ctx, "action.openLegacy"), icon: "external-link" }] });
  return { title: title || `${entry.label || ds} ${id}`, view, actions: [] };
}

// ---- controlled settings: one person proposes, another publishes (jabiz D40, CONTROL_CHANGE_*) ---------------------

export const PARAMS_DATASET = "urn:jabiz:dataset:platform:SysParam";
export const CHANGES_DATASET = "urn:jabiz:dataset:platform:SysControlChange";
const PARAM_ENTITY = "SysParam";

async function datasetQuery(ctx, conn, ds, body) {
  const d = await call(ctx, conn, { method: "POST", path: `/api/datasets/${encodeURIComponent(ds)}/query`, body: { offset: 0, limit: 100, ...body } });
  if (failed(d)) return { problem: problemText(ctx, d) };
  const page = parse(d.body) || {};
  return { items: (Array.isArray(page.items) ? page.items : []).filter((x) => x && x.attributes) };
}

// A proposed change of a parameter, read from its record (`changeValues` is JSON text).
export function changeOf(item) {
  const a = (item && item.attributes) || {};
  const values = (typeof a.changeValues === "string" ? parse(a.changeValues) : a.changeValues) || {};
  return {
    id: text(item.id ?? a.changeId),
    key: text(values.paramKey),
    target: text(a.targetId),
    value: values.value,
    action: text(a.changeAction),
    at: text(a.effectiveTime),
    reason: text(a.reason),
    by: text(a.proposedBy),
    status: text(a.status),
  };
}

async function controlled(ctx, c, page) {
  const keys = (Array.isArray(page.params) ? page.params : []).filter((k) => typeof k === "string").slice(0, 100);
  const params = await datasetQuery(ctx, c.id, PARAMS_DATASET, { filters: [{ field: "paramKey", op: "in", values: keys }] });
  if (params.problem) return { problem: params.problem };
  const current = keys.map((k) => params.items.find((x) => text(x.attributes.paramKey) === k) || { id: "", attributes: { paramKey: k } });
  const ids = new Set(current.map((x) => text(x.id)).filter(Boolean));
  const changes = await datasetQuery(ctx, c.id, CHANGES_DATASET, {
    filters: [{ field: "targetEntity", op: "eq", value: PARAM_ENTITY }, { field: "status", op: "eq", value: "PROPOSED" }],
  });
  const waiting = changes.problem ? null : changes.items.map(changeOf).filter((x) => x.status === "PROPOSED" && (keys.includes(x.key) || ids.has(x.target)));
  return { current, waiting, changesProblem: changes.problem };
}

async function controlledPage(ctx, c, page) {
  const got = await controlled(ctx, c, page);
  if (got.problem) return { view: [{ type: "text", id: "problem", text: got.problem, tone: "danger" }], actions: [] };
  const keyName = (k, id) => (k ? k : got.current.find((x) => text(x.id) === id)?.attributes.paramKey || id);
  const view = [
    muted("how", tr(ctx, "controlled.how")),
    {
      type: "table",
      id: "current",
      columns: [{ key: "key", label: tr(ctx, "controlled.setting") }, { key: "value", label: tr(ctx, "controlled.value") }, { key: "description", label: tr(ctx, "controlled.description") }],
      rows: got.current.map((x) => [text(x.attributes.paramKey), text(x.attributes.value), localized(x.attributes.description, ctx.locale)]),
      rowKeys: got.current.map((x) => JSON.stringify({ k: text(x.attributes.paramKey), id: text(x.id), v: text(x.attributes.value) }).slice(0, 1000)),
      rowActions: [{ id: "propose", label: tr(ctx, "controlled.propose"), icon: "pencil" }],
    },
    { type: "text", id: "wh", text: `### ${tr(ctx, "controlled.waiting")}`, format: "markdown" },
  ];
  if (!got.waiting) view.push({ type: "text", id: "wproblem", text: got.changesProblem, tone: "danger" });
  else if (got.waiting.length === 0) view.push(muted("wnone", tr(ctx, "controlled.none")));
  else
    view.push({
      type: "table",
      id: "waiting",
      columns: [
        { key: "key", label: tr(ctx, "controlled.setting") },
        { key: "value", label: tr(ctx, "controlled.newValue") },
        { key: "at", label: tr(ctx, "controlled.at") },
        { key: "reason", label: tr(ctx, "controlled.reason") },
        { key: "by", label: tr(ctx, "controlled.by") },
      ],
      rows: got.waiting.map((x) => [keyName(x.key, x.target), x.action === "DELETE" ? tr(ctx, "controlled.delete") : text(x.value), x.at || tr(ctx, "controlled.onPublish"), x.reason, x.by]),
      rowTargets: got.waiting.map((x) => target(keyOf("kc", c.id, page.id, x.id))),
    });
  return { title: String(page.label || page.id), view, actions: [] };
}

function proposePage(ctx, key, current) {
  return {
    title: tr(ctx, "controlled.proposeTitle", { key }),
    view: [
      { type: "table", id: "now", columns: [{ key: "field", label: tr(ctx, "col.field") }, { key: "value", label: tr(ctx, "col.value") }], rows: [[tr(ctx, "controlled.setting"), key], [tr(ctx, "controlled.value"), current]] },
      {
        type: "form",
        id: "propose",
        layout: "stack",
        fields: [
          { name: "value", label: tr(ctx, "controlled.newValue"), kind: "text", param: true, required: true },
          { name: "effectiveTime", label: tr(ctx, "controlled.at"), kind: "datetime", param: true, hint: tr(ctx, "controlled.atHint") },
          { name: "reason", label: tr(ctx, "controlled.reason"), kind: "longtext", param: true, required: true },
        ],
      },
      muted("next", tr(ctx, "controlled.next")),
    ],
    actions: ["propose"],
  };
}

async function changePage(ctx, c, page, changeId) {
  const d = await call(ctx, c.id, { method: "GET", path: `/api/datasets/${encodeURIComponent(CHANGES_DATASET)}/entities/${encodeURIComponent(changeId)}` });
  if (failed(d)) return { view: [{ type: "text", id: "problem", text: problemText(ctx, d), tone: "danger" }], actions: [] };
  const x = changeOf({ id: changeId, ...(parse(d.body) || {}) });
  const rows = [
    [tr(ctx, "controlled.setting"), x.key || x.target],
    [tr(ctx, "controlled.newValue"), x.action === "DELETE" ? tr(ctx, "controlled.delete") : text(x.value)],
    [tr(ctx, "controlled.at"), x.at || tr(ctx, "controlled.onPublish")],
    [tr(ctx, "controlled.reason"), x.reason],
    [tr(ctx, "controlled.by"), x.by],
  ];
  const open = x.status === "PROPOSED";
  return {
    title: tr(ctx, "controlled.changeTitle", { key: x.key || String(page.label || page.id) }),
    view: [
      { type: "table", id: "change", columns: [{ key: "field", label: tr(ctx, "col.field") }, { key: "value", label: tr(ctx, "col.value") }], rows },
      muted("rule", open ? tr(ctx, "controlled.publishRule") : tr(ctx, "controlled.closed", { status: x.status })),
    ],
    actions: open ? ["publish", "withdraw"] : [],
  };
}

// ---- files: exports as Excel or PDF, reports, issued reports and documents, the access review (D567) -------------
//
// A file jabiz makes is handed back as a run's file output: kept beside the run (an issued report, a document), or
// held in memory only when the template has personal information. The person saves it from the result area.

export const FILE_FORMATS = {
  xlsx: { ext: ".xlsx", type: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" },
  pdf: { ext: ".pdf", type: "application/pdf" },
  csv: { ext: ".csv", type: "text/csv" },
};
/** Largest file held in memory when it may not be kept (the kernel's limit, D567). */
export const MAX_HELD_FILE = 20 * 1024 * 1024;
export const ACCESS_TEMPLATE = "jabiz.security.access_review";

export const formatOf = (ctx) => {
  const f = ctx.params && ctx.params.exportFormat;
  return Object.prototype.hasOwnProperty.call(FILE_FORMATS, f) ? f : "xlsx";
};
// A plain file name from a title: no folders, no characters file systems refuse, not hidden.
export const fileName = (title, ext) => {
  const base = String(title || "").replace(/[\u0000-\u001f/\\:*?"<>|]+/g, "-").replace(/^[.\s]+/, "").slice(0, 150).replace(/[.\s]+$/, "");
  return (base || "jabiz") + ext;
};
const formatForm = (ctx, formats) => ({
  type: "form",
  id: "format",
  layout: "stack",
  fields: [{ name: "exportFormat", label: tr(ctx, "export.format"), hint: tr(ctx, (formats || []).length === 1 ? "export.formatOnly" : "export.formatHint"), kind: "enum", param: true, options: (formats || Object.keys(FILE_FORMATS)).map((f) => ({ value: f, label: f.toUpperCase() })) }],
});

// What a download answered, as a file output (`personal`: held in memory only).
export function fileOutput(ctx, d, title, format, personal, message) {
  if (failed(d)) throw new Error(problemText(ctx, d));
  if (!d.file) throw new Error(tr(ctx, "error.noAnswer"));
  if (personal && Number(d.bytes) > MAX_HELD_FILE) throw new Error(tr(ctx, "export.tooBig"));
  const f = FILE_FORMATS[format];
  return { output: { type: "file", file: d.file, name: fileName(title, f.ext), mediaType: f.type }, summary: { message }, ...(personal ? { ephemeral: true } : {}) };
}

const when = (ctx, v) => (v ? String(v).replace("T", " ").replace(/(:\d\d)(\.\d+)?Z$/, "$1 UTC") : "");
const fieldRows = (pairs) => pairs.filter(([, v]) => v !== undefined && v !== null && v !== "").map(([k, v]) => [k, text(v)]);
const fieldTable = (ctx, id, pairs) => ({ type: "table", id, columns: [{ key: "field", label: tr(ctx, "col.field") }, { key: "value", label: tr(ctx, "col.value") }], rows: fieldRows(pairs) });
const problemView = (id, said) => ({ type: "text", id, text: said, tone: "danger" });
const heading = (id, said) => ({ type: "text", id, text: `#### ${said.replace(/[#*_`[\]\\]/g, "")}`, format: "markdown" });

async function getJson(ctx, conn, path) {
  const d = await call(ctx, conn, { method: "GET", path });
  if (failed(d)) return { problem: problemText(ctx, d) };
  return { data: parse(d.body) };
}

// -- reports: a template with a `report` header is issued (kept by jabiz, with its content hash) or downloaded now.

async function reportsChildren(ctx, c) {
  const cat = await catalogOf(ctx, c.id, "/api/meta/queries");
  const nodes = cat.problem
    ? [{ key: keyOf("n", c.id, "reports"), label: cat.problem, icon: "triangle-alert", expandable: false }]
    : cat.list.filter((q) => q && q.id && q.report && q.id !== ACCESS_TEMPLATE).map((q) => ({ key: keyOf("r", c.id, q.id), label: String(q.title || q.id), icon: "file-chart-column", expandable: false }));
  nodes.push({ key: keyOf("iR", c.id), label: tr(ctx, "tree.issuedReports"), icon: "archive", expandable: false });
  nodes.push({ key: keyOf("iD", c.id), label: tr(ctx, "tree.issuedDocuments"), icon: "files", expandable: false });
  return nodes;
}

async function reportEntry(ctx, conn, id) {
  const cat = await catalogOf(ctx, conn, "/api/meta/queries");
  if (cat.problem) return { problem: cat.problem };
  const entry = cat.list.find((q) => q && q.id === id);
  return entry ? { entry } : { problem: tr(ctx, "error.noTemplate", { id }) };
}

async function reportPage(ctx, c, id) {
  const got = await reportEntry(ctx, c.id, id);
  if (got.problem) return { view: [problemView("problem", got.problem)], actions: [] };
  const e = got.entry;
  const view = [muted("how", tr(ctx, "report.how"))];
  if (e.description) view.push(muted("description", String(e.description)));
  const fields = schemaFields(e.params, {});
  if (fields.length > 0) view.push({ type: "form", id: "params", layout: "stack", fields });
  view.push(formatForm(ctx));
  return { title: String(e.title || id), view, actions: ["issue", "download"] };
}

const RUN_COLUMNS = (ctx) => [
  { key: "title", label: tr(ctx, "issued.title") },
  { key: "period", label: tr(ctx, "issued.period") },
  { key: "at", label: tr(ctx, "issued.at") },
  { key: "by", label: tr(ctx, "issued.by") },
  { key: "rows", label: tr(ctx, "issued.rows"), numeric: true },
  { key: "note", label: tr(ctx, "issued.note") },
];

async function issuedReportsPage(ctx, c) {
  const got = await getJson(ctx, c.id, "/api/reports/runs?limit=200");
  if (got.problem) return { view: [problemView("problem", got.problem)], actions: [] };
  const runs = Array.isArray(got.data) ? got.data.filter((r) => r && r.runId) : [];
  if (runs.length === 0) return { view: [muted("none", tr(ctx, "issued.none"))], actions: [] };
  return {
    view: [{
      type: "table",
      id: "runs",
      columns: RUN_COLUMNS(ctx),
      rows: runs.map((r) => [text(r.title || r.templateId), text(r.period), when(ctx, r.issuedTime), text(r.issuedBy), r.rowCount ?? "", r.supersededBy ? tr(ctx, "issued.superseded") : ""]),
      rowTargets: runs.map((r) => target(keyOf("ir", c.id, r.runId))),
    }],
    actions: [],
  };
}

async function issuedReportPage(ctx, c, runId) {
  const got = await getJson(ctx, c.id, `/api/reports/runs/${encodeURIComponent(runId)}`);
  if (got.problem) return { view: [problemView("problem", got.problem)], actions: [] };
  const d = got.data || {};
  const r = d.run || {};
  const view = [fieldTable(ctx, "run", [
    [tr(ctx, "issued.title"), r.title || r.templateId],
    [tr(ctx, "issued.period"), r.period],
    [tr(ctx, "issued.asOf"), when(ctx, r.asOf)],
    [tr(ctx, "issued.at"), when(ctx, r.issuedTime)],
    [tr(ctx, "issued.by"), r.issuedBy],
    [tr(ctx, "issued.rows"), r.rowCount],
    [tr(ctx, "issued.hash"), r.contentHash],
    [tr(ctx, "issued.version"), r.templateVersion],
    [tr(ctx, "issued.note"), r.supersededBy ? tr(ctx, "issued.supersededBy", { run: r.supersededBy }) : ""],
  ])];
  const ps = Array.isArray(d.parameters) ? d.parameters : [];
  if (ps.length > 0) view.push({ type: "table", id: "params", columns: [{ key: "field", label: tr(ctx, "issued.parameter") }, { key: "value", label: tr(ctx, "col.value") }], rows: ps.map((p) => [text(p && p.label), text(p && p.value)]) });
  view.push(muted("kept", tr(ctx, "issued.kept")));
  view.push(formatForm(ctx));
  return { title: String(r.title || r.templateId || runId), view, actions: ["download", "verify", "keep"] };
}

async function issuedDocumentsPage(ctx, c) {
  const got = await getJson(ctx, c.id, "/api/documents/runs?limit=200");
  if (got.problem) return { view: [problemView("problem", got.problem)], actions: [] };
  const runs = Array.isArray(got.data) ? got.data.filter((r) => r && r.runId) : [];
  if (runs.length === 0) return { view: [muted("none", tr(ctx, "issued.none"))], actions: [] };
  return {
    view: [{
      type: "table",
      id: "docs",
      columns: [
        { key: "title", label: tr(ctx, "issued.title") },
        { key: "no", label: tr(ctx, "issued.number") },
        { key: "subject", label: tr(ctx, "issued.subject") },
        { key: "at", label: tr(ctx, "issued.at") },
        { key: "by", label: tr(ctx, "issued.by") },
        { key: "pages", label: tr(ctx, "issued.pages"), numeric: true },
      ],
      rows: runs.map((r) => [text(r.title || r.layoutId), text(r.documentNo), [r.subjectEntity, r.subjectId].filter(Boolean).join(" "), when(ctx, r.issuedTime), text(r.issuedBy), r.pages ?? ""]),
      rowTargets: runs.map((r) => target(keyOf("dd", c.id, r.runId))),
    }],
    actions: [],
  };
}

async function documentPage(ctx, c, runId) {
  const got = await getJson(ctx, c.id, `/api/documents/runs/${encodeURIComponent(runId)}`);
  if (got.problem) return { view: [problemView("problem", got.problem)], actions: [] };
  const d = got.data || {};
  const r = d.run || {};
  const view = [fieldTable(ctx, "run", [
    [tr(ctx, "issued.title"), r.title || r.layoutId],
    [tr(ctx, "issued.number"), r.documentNo],
    [tr(ctx, "issued.subject"), [r.subjectEntity, r.subjectId].filter(Boolean).join(" ")],
    [tr(ctx, "issued.asOf"), when(ctx, r.asOf)],
    [tr(ctx, "issued.at"), when(ctx, r.issuedTime)],
    [tr(ctx, "issued.by"), r.issuedBy],
    [tr(ctx, "issued.pages"), r.pages],
    [tr(ctx, "issued.recipients"), Array.isArray(r.recipients) ? r.recipients.join(", ") : ""],
    [tr(ctx, "issued.hash"), r.pdfHash],
  ])];
  (Array.isArray(d.sources) ? d.sources : []).forEach((s, i) => {
    if (!s || !Array.isArray(s.columns)) return;
    const rows = Array.isArray(s.rows) ? s.rows.slice(0, 500) : [];
    view.push(heading(`source-${i}-title`, String(s.templateId || "")));
    view.push({ type: "table", id: `source-${i}`, columns: s.columns.map((col, j) => ({ key: `c${j}`, label: text(col && (col.label || col.name)) })), rows: rows.map((row) => (Array.isArray(row) ? row.map(text) : [])) });
  });
  const sent = Array.isArray(d.deliveries) ? d.deliveries : [];
  if (sent.length > 0) {
    view.push(heading("deliveries-title", tr(ctx, "issued.deliveries")));
    view.push({
      type: "table",
      id: "deliveries",
      columns: [{ key: "to", label: tr(ctx, "issued.to") }, { key: "at", label: tr(ctx, "issued.at") }, { key: "outcome", label: tr(ctx, "issued.outcome") }],
      rows: sent.map((x) => [text(x && x.address), when(ctx, x && x.createdTime), text(x && x.outcome)]),
    });
  }
  view.push(muted("kept", tr(ctx, "issued.kept")));
  return { title: [r.title || r.layoutId, r.documentNo].filter(Boolean).join(" "), view, actions: ["download", "verify", "keep"] };
}

// -- kept in the register of letters received (stage 6 §8.5, D574): an issued report or document is filed there as an
// outside voucher — not signed, from jabiz, its facts from jabiz's own record, the PDF as the original. Keeping the same
// one again refreshes it (the old stays in its history). What jabiz marks as personal is not kept (网-17, 网-18).

/** The system name a filing gives: one name for every jabiz, so keeping again finds the same filing. */
export const SYSTEM = "jabiz";
/** jabiz's own number for an issued report (`ir`) or an issued paper (`dd`): what keeping again looks for. */
export const keptRef = (kind, runId) => `${kind === "ir" ? "report" : "document"}:${runId}`;
const dayOf = (v) => (typeof v === "string" ? v.slice(0, 10) : "");

/** What an issued report or document is, as an outside voucher's facts. */
export function keptFacts(ctx, c, kind, r) {
  const title = kind === "ir" ? String(r.title || r.templateId || "") : [r.title || r.layoutId, r.documentNo].filter(Boolean).join(" ");
  const note =
    kind === "ir"
      ? [r.period ? `${tr(ctx, "issued.period")}: ${r.period}` : "", r.rowCount !== undefined && r.rowCount !== null ? `${tr(ctx, "issued.rows")}: ${r.rowCount}` : ""]
      : [[r.subjectEntity, r.subjectId].filter(Boolean).join(" ") ? `${tr(ctx, "issued.subject")}: ${[r.subjectEntity, r.subjectId].filter(Boolean).join(" ")}` : ""];
  return {
    title,
    body: {
      issuer: String(c.name || SYSTEM),
      number: String((kind === "ir" ? r.runId : r.documentNo || r.runId) || ""),
      date: dayOf(r.issuedTime),
      note: note.filter(Boolean).join("\n"),
    },
  };
}

export async function keepAction(ctx) {
  const [kind, conn, a] = partsOf(ctx.node && ctx.node.key);
  if ((kind !== "ir" && kind !== "dd") || !a) throw new Error(tr(ctx, "error.openFile"));
  const c = (await connections(ctx)).find((x) => x.id === conn);
  if (!c) throw new Error(tr(ctx, "error.noConnection"));
  const got = await getJson(ctx, c.id, kind === "ir" ? `/api/reports/runs/${encodeURIComponent(a)}` : `/api/documents/runs/${encodeURIComponent(a)}`);
  if (got.problem) throw new Error(got.problem);
  const r = (got.data && got.data.run) || {};
  if (kind === "ir") {
    // A report from a template with personal information is shown, never kept.
    const entry = await reportEntry(ctx, c.id, r.templateId);
    if (entry.entry && personalTemplate(entry.entry)) throw new Error(tr(ctx, "keep.personal"));
  }
  const path = kind === "ir" ? `/api/reports/runs/${encodeURIComponent(a)}/export?format=pdf` : `/api/documents/runs/${encodeURIComponent(a)}/pdf`;
  const d = await call(ctx, c.id, { method: "GET", path, toFile: true, headers: { accept: "application/pdf" } });
  if (failed(d)) throw new Error(problemText(ctx, d));
  if (!d.file) throw new Error(tr(ctx, "error.noAnswer"));
  const f = keptFacts(ctx, c, kind, r);
  const title = f.title || a;
  let res;
  try {
    res = await ctx.host.letters.file({
      subject: title,
      source: { system: SYSTEM, ref: keptRef(kind, a) },
      pages: [{ name: title, body: f.body, files: [{ path: d.file, name: fileName(title, ".pdf") }] }],
    });
  } catch (e) {
    const reason = e && e.params && e.params.reason;
    if (reason === "noInbox" || reason === "noFiling") throw new Error(tr(ctx, "keep.noInbox"));
    if (reason === "notKept") throw new Error(tr(ctx, "keep.personal"));
    throw e;
  }
  const said = tr(ctx, res.refreshed ? "keep.refreshed" : "keep.filed", { name: title });
  return { output: { type: "link", label: said, target: `resource:${res.letter}` }, summary: { message: said } };
}

// -- the access review: issue the access report once the period has ended, read the changes and conflicts, sign.

// A period as jabiz's own page counts it: from the start of the first day to the start of the day after the last (UTC).
export function periodOf(params) {
  const from = String((params && params.periodFrom) || "").slice(0, 10);
  const to = String((params && params.periodTo) || "").slice(0, 10);
  const a = Date.parse(`${from}T00:00:00Z`);
  const b = Date.parse(`${to}T00:00:00Z`);
  if (!Number.isFinite(a) || !Number.isFinite(b) || b < a) return null;
  const iso = (ms) => new Date(ms).toISOString().replace(/\.000Z$/, "Z");
  return { from: iso(a), to: iso(b + 86400000) };
}

const changeText = (changes) =>
  Object.entries(changes && typeof changes === "object" ? changes : {})
    .map(([k, v]) => `${k}: ${text(v && v.before)} → ${text(v && v.after)}`)
    .join("; ");

// The issued access report for a period: read as of its end, not replaced (jabiz checks the same when signing).
async function accessReportOf(ctx, conn, period) {
  const got = await getJson(ctx, conn, `/api/reports/runs?template=${encodeURIComponent(ACCESS_TEMPLATE)}&limit=200`);
  if (got.problem) return { problem: got.problem };
  const end = Date.parse(period.to);
  const run = (Array.isArray(got.data) ? got.data : []).find((r) => r && !r.supersededBy && Date.parse(r.asOf) === end);
  return { run };
}

async function accessReviewPage(ctx, c) {
  const view = [muted("how", tr(ctx, "review.how"))];
  view.push({
    type: "form",
    id: "period",
    layout: "stack",
    fields: [
      { name: "periodFrom", label: tr(ctx, "review.from"), kind: "date", param: true },
      { name: "periodTo", label: tr(ctx, "review.to"), kind: "date", param: true, hint: tr(ctx, "review.toHint") },
      { name: "reviewComment", label: tr(ctx, "review.comment"), kind: "longtext", param: true, hint: tr(ctx, "review.commentHint") },
    ],
  });
  const period = periodOf(ctx.params);
  if (period) {
    const rep = await accessReportOf(ctx, c.id, period);
    view.push(muted("report", rep.problem || (rep.run ? tr(ctx, "review.reportReady", { at: when(ctx, rep.run.issuedTime), rows: rep.run.rowCount ?? "" }) : tr(ctx, "review.reportMissing"))));
    const ch = await getJson(ctx, c.id, `/api/security/access-reviews/changes?from=${encodeURIComponent(period.from)}&to=${encodeURIComponent(period.to)}`);
    if (ch.problem) view.push(problemView("changes-problem", ch.problem));
    else {
      const items = Array.isArray(ch.data && ch.data.items) ? ch.data.items : [];
      view.push(heading("changes-title", tr(ctx, "review.changes", { count: items.length })));
      view.push({
        type: "table",
        id: "changes",
        columns: [
          { key: "at", label: tr(ctx, "issued.at") },
          { key: "by", label: tr(ctx, "review.actor") },
          { key: "what", label: tr(ctx, "review.what") },
          { key: "action", label: tr(ctx, "col.action") },
          { key: "changes", label: tr(ctx, "review.change") },
        ],
        rows: items.slice(0, 2000).map((x) => [when(ctx, x.recordedTime), text(x.actorId), [x.entityType, x.entityId].filter(Boolean).join(" "), text(x.action), changeText(x.changes)]),
      });
    }
  }
  const co = await getJson(ctx, c.id, "/api/security/access-reviews/conflicts");
  if (co.problem) view.push(problemView("conflicts-problem", co.problem));
  else {
    const items = Array.isArray(co.data && co.data.items) ? co.data.items : [];
    view.push(heading("conflicts-title", tr(ctx, "review.conflicts", { count: items.length })));
    view.push({
      type: "table",
      id: "conflicts",
      columns: [{ key: "user", label: tr(ctx, "review.user") }, { key: "rule", label: tr(ctx, "review.rule") }, { key: "roles", label: tr(ctx, "review.roles") }],
      rows: items.map((x) => [text(x.userName || x.userId), text(x.ruleCode), Array.isArray(x.roles) ? x.roles.join(", ") : ""]),
    });
  }
  const past = await getJson(ctx, c.id, "/api/security/access-reviews");
  if (!past.problem) {
    const items = Array.isArray(past.data) ? past.data : [];
    view.push(heading("signed-title", tr(ctx, "review.signed")));
    view.push({
      type: "table",
      id: "signed",
      columns: [{ key: "period", label: tr(ctx, "issued.period") }, { key: "by", label: tr(ctx, "review.reviewer") }, { key: "at", label: tr(ctx, "issued.at") }, { key: "comment", label: tr(ctx, "review.comment") }],
      rows: items.map((x) => [`${when(ctx, x.periodFrom)} – ${when(ctx, x.periodTo)}`, text(x.reviewer), when(ctx, x.signedAt), text(x.comment)]),
    });
  }
  return { title: tr(ctx, "tree.accessReview"), view, actions: ["issueAccess", "signOff"] };
}

// ---- the tree ----------------------------------------------------------------------------------------------------

function pageNode(ctx, c, p) {
  if (p.kind === "list") return { key: keyOf("p", c.id, p.id), label: String(p.label || p.id), icon: "table", expandable: false };
  if (p.kind === "controlled") return { key: keyOf("k", c.id, p.id), label: String(p.label || p.id), icon: "shield-check", expandable: false };
  // A page this connector does not draw (a kind it does not know): the old admin page.
  const url = legacyUrl(c, p.legacy);
  return url ? { key: keyOf("x", c.id, p.id), label: String(p.label || p.id), icon: "external-link", expandable: false, external: url } : null;
}

async function connectionChildren(ctx, c) {
  const nodes = [{ key: keyOf("todo", c.id), label: tr(ctx, "tree.todo"), icon: "inbox", expandable: true }];
  const desc = await consoleOf(ctx, c.id);
  if (desc.problem) {
    nodes.push({ key: keyOf("n", c.id, "problem"), label: desc.problem, icon: "triangle-alert", expandable: false });
  } else if (desc.unknown) {
    nodes.push({ key: keyOf("n", c.id, "format"), label: tr(ctx, "error.format"), icon: "triangle-alert", expandable: false });
  } else {
    const grouped = new Set();
    for (const g of desc.data.groups) {
      if (!g || typeof g.id !== "string") continue;
      (g.pages || []).forEach((id) => grouped.add(id));
      nodes.push({ key: keyOf("g", c.id, g.id), label: String(g.label || g.id), icon: "folder", expandable: true });
    }
    for (const p of desc.data.pages) {
      if (p && !grouped.has(p.id) && !p.group) {
        const n = pageNode(ctx, c, p);
        if (n) nodes.push(n);
      }
    }
  }
  nodes.push({ key: keyOf("s", c.id), label: tr(ctx, "tree.find"), icon: "search", expandable: false });
  nodes.push({ key: keyOf("views", c.id), label: tr(ctx, "tree.views"), icon: "database", expandable: true });
  nodes.push({ key: keyOf("reports", c.id), label: tr(ctx, "tree.reports"), icon: "file-chart-column", expandable: true });
  nodes.push({ key: keyOf("ar", c.id), label: tr(ctx, "tree.accessReview"), icon: "user-check", expandable: false });
  const admin = legacyUrl(c, "/");
  if (admin) nodes.push({ key: keyOf("x", c.id, "admin"), label: tr(ctx, "tree.admin"), icon: "external-link", expandable: false, external: admin });
  return nodes;
}

async function groupChildren(ctx, c, groupId) {
  const desc = await consoleOf(ctx, c.id);
  if (!desc.data || desc.unknown) return [];
  const g = desc.data.groups.find((x) => x && x.id === groupId);
  const ids = g && Array.isArray(g.pages) ? g.pages : [];
  const pages = desc.data.pages.filter((p) => p && (ids.includes(p.id) || p.group === groupId) && p.kind !== "detail");
  pages.sort((a, b) => (ids.indexOf(a.id) < 0 ? 1e9 : ids.indexOf(a.id)) - (ids.indexOf(b.id) < 0 ? 1e9 : ids.indexOf(b.id)));
  return pages.map((p) => pageNode(ctx, c, p)).filter(Boolean);
}

async function todoChildren(ctx, c) {
  const got = await tasksOf(ctx, c.id);
  if (got.problem) return [{ key: keyOf("n", c.id, "todo"), label: got.problem, icon: "triangle-alert", expandable: false }];
  if (got.tasks.length === 0) return [{ key: keyOf("n", c.id, "none"), label: tr(ctx, "todo.none"), icon: "check", expandable: false }];
  return got.tasks.filter((t) => t && t.taskId).map((t) => ({ key: taskKey(c.id, t), label: String(t.title || t.taskId), icon: t.type === "approval" ? "stamp" : "circle-dot", expandable: false }));
}

async function viewsChildren(ctx, c) {
  const cat = await catalogOf(ctx, c.id, "/api/meta/queries");
  if (cat.problem) return [{ key: keyOf("n", c.id, "views"), label: cat.problem, icon: "triangle-alert", expandable: false }];
  return cat.list.filter((q) => q && q.id && !q.report).map((q) => ({ key: keyOf("q", c.id, q.id), label: String(q.title || q.id), icon: "table", expandable: false }));
}

export default {
  activate(host) {
    host.actions.handle("describe", async (ctx) => ({ output: { type: "none" }, data: describe(ctx) }));

    // "onedesk.task-source/1": the to-dos of every jabiz connection, opened here.
    host.actions.handle("list", async (ctx) => {
      const tasks = [];
      for (const c of await connections(ctx)) {
        const got = await tasksOf(ctx, c.id);
        if (got.problem) return { output: { type: "none" }, data: { label: "jabiz", error: `${c.name}: ${got.problem}` } };
        for (const t of got.tasks) {
          if (!t || !t.taskId) continue;
          tasks.push({ id: `${c.id}${SEP}${t.taskId}`, title: String(t.title || t.taskId), system: c.name, at: t.createdTime || "", target: taskTarget(c.id, t) });
        }
      }
      return { output: { type: "none" }, data: { label: "jabiz", tasks } };
    });

    const decide = (decision) => async (ctx) => {
      const [kind, conn, request] = partsOf(ctx.node && ctx.node.key);
      if (kind !== "a" || !request) throw new Error(tr(ctx, "error.openApproval"));
      const reason = String((ctx.params && ctx.params.reason) || "").trim();
      if (decision === "REJECT" && !reason) throw new Error(tr(ctx, "approval.reasonNeeded"));
      const d = await call(ctx, conn, { method: "POST", path: "/api/processes/APPROVAL_DECIDE/latest", body: { requestId: request, decision, ...(reason ? { reason } : {}) }, idempotent: true });
      if (failed(d)) throw new Error(problemText(ctx, d));
      const said = tr(ctx, decision === "APPROVE" ? "approval.approved" : "approval.rejected");
      return { output: { type: "text", text: said }, summary: { message: said } };
    };
    host.actions.handle("approve", decide("APPROVE"));
    host.actions.handle("reject", decide("REJECT"));

    // A process with what the form holds (and what the row fixed); what jabiz answers is shown, not kept.
    host.actions.handle("submit", async (ctx) => {
      const [kind, conn, name, version, fixedText] = partsOf(ctx.node && ctx.node.key);
      if (kind !== "f" || !name) throw new Error(tr(ctx, "error.openForm"));
      const got = await processOf(ctx, conn, name, version);
      if (got.problem) throw new Error(got.problem);
      const input = typedInput(got.entry.input, parse(fixedText) || {}, ctx.params || {});
      const path = `/api/processes/${encodeURIComponent(name)}/${encodeURIComponent(String(got.entry.version ?? version))}`;
      const d = await call(ctx, conn, { method: "POST", path, body: input, idempotent: true });
      if (failed(d)) throw new Error(problemText(ctx, d));
      const out = (parse(d.body) || {}).output;
      const said = tr(ctx, "form.done", { name: String(got.entry.label || name) });
      return { output: { type: "text", text: out === undefined ? said : `${said}\n\n${JSON.stringify(out, null, 2)}` }, summary: { message: said }, ephemeral: true };
    });

    // The table on screen, whole, with its filters and sorts, as jabiz exports it (CSV). Kept like any result and
    // saved from the result area; jabiz's personal information is shown, not kept (it can still be saved to a file).
    host.actions.handle("export", async (ctx) => {
      const [kind, conn, a] = partsOf(ctx.node && ctx.node.key);
      const c = (await connections(ctx)).find((x) => x.id === conn);
      if (!c || (kind !== "q" && kind !== "p")) throw new Error(tr(ctx, "error.openTable"));
      const src = await exportSource(ctx, c, kind, a);
      if (!src || !src.template) throw new Error(tr(ctx, "error.noPage"));
      const queries = await catalogOf(ctx, c.id, "/api/meta/queries");
      if (queries.problem) throw new Error(queries.problem);
      const entry = queries.list.find((q) => q && q.id === src.template);
      if (!entry) throw new Error(tr(ctx, "error.noTemplate", { id: src.template }));
      const path = `/api/queries/${encodeURIComponent(src.template)}/export?format=csv`;
      const d = await call(ctx, c.id, { method: "POST", path, body: exportBody(ctx, entry, src.param, src.params), toFile: true });
      if (failed(d)) throw new Error(problemText(ctx, d));
      if (!d.file) throw new Error(tr(ctx, "error.noAnswer"));
      const title = String(entry.title || src.title);
      if (personalTemplate(entry)) {
        // Shown, not kept: read here, and the file goes when this run ends (it was handed to this run).
        let csv;
        try {
          csv = (await ctx.host.files.readText(d.file)).text;
        } catch (e) {
          throw new Error(tr(ctx, "export.tooBig"));
        }
        const all = parseCsv(csv, MAX_SHOWN + 1);
        const head = all[0] || [];
        const rows = all.slice(1, MAX_SHOWN + 1);
        const said = tr(ctx, "export.shown", { name: title, rows: rows.length });
        return {
          output: { type: "table", columns: head.map((h, i) => ({ key: `c${i}`, label: h })), rows, ...(all.length > MAX_SHOWN + 1 ? { truncated: true } : {}) },
          summary: { rows: rows.length, message: said },
          ephemeral: true,
        };
      }
      return { output: { type: "table", file: d.file, header: true }, summary: { message: tr(ctx, "export.done", { name: title }) } };
    });

    // A file as jabiz makes it (D567): the table on screen (with its filters and sorts) or a report now, in the
    // format the page's form names; an issued report as kept; an issued document's PDF as kept.
    host.actions.handle("download", async (ctx) => {
      const [kind, conn, a] = partsOf(ctx.node && ctx.node.key);
      const c = (await connections(ctx)).find((x) => x.id === conn);
      if (!c) throw new Error(tr(ctx, "error.noConnection"));
      const format = formatOf(ctx);
      if (kind === "q" || kind === "p" || kind === "r") {
        const src = kind === "r" ? { template: a, param: "", params: null, title: a } : await exportSource(ctx, c, kind, a);
        if (!src || !src.template) throw new Error(tr(ctx, "error.noPage"));
        const got = await reportEntry(ctx, c.id, src.template);
        if (got.problem) throw new Error(got.problem);
        const params = kind === "r" ? typedInput(got.entry.params, {}, ctx.params || {}) : src.params;
        const body = kind === "r" ? { params } : exportBody(ctx, got.entry, src.param, params);
        const d = await call(ctx, c.id, { method: "POST", path: `/api/queries/${encodeURIComponent(src.template)}/export?format=${format}`, body, toFile: true });
        const title = String(got.entry.title || src.title);
        const personal = personalTemplate(got.entry);
        return fileOutput(ctx, d, title, format, personal, tr(ctx, personal ? "download.held" : "download.done", { name: title }));
      }
      if (kind === "ir") {
        const d = await call(ctx, c.id, { method: "GET", path: `/api/reports/runs/${encodeURIComponent(a)}/export?format=${format}`, toFile: true });
        const got = await getJson(ctx, c.id, `/api/reports/runs/${encodeURIComponent(a)}`);
        const title = String((got.data && got.data.run && (got.data.run.title || got.data.run.templateId)) || a);
        return fileOutput(ctx, d, title, format, false, tr(ctx, "download.done", { name: title }));
      }
      if (kind === "dd") {
        const d = await call(ctx, c.id, { method: "GET", path: `/api/documents/runs/${encodeURIComponent(a)}/pdf`, toFile: true, headers: { accept: "application/pdf" } });
        const got = await getJson(ctx, c.id, `/api/documents/runs/${encodeURIComponent(a)}`);
        const r = (got.data && got.data.run) || {};
        const title = [r.title || r.layoutId, r.documentNo].filter(Boolean).join(" ") || a;
        return fileOutput(ctx, d, title, "pdf", false, tr(ctx, "download.done", { name: title }));
      }
      throw new Error(tr(ctx, "error.openFile"));
    });

    // Whether an issued report or document still reads the same as when it was issued (jabiz runs it again).
    host.actions.handle("verify", async (ctx) => {
      const [kind, conn, a] = partsOf(ctx.node && ctx.node.key);
      if ((kind !== "ir" && kind !== "dd") || !a) throw new Error(tr(ctx, "error.openFile"));
      const path = kind === "ir" ? `/api/reports/runs/${encodeURIComponent(a)}/verify` : `/api/documents/runs/${encodeURIComponent(a)}/verify`;
      const d = await call(ctx, conn, { method: "POST", path });
      if (failed(d)) throw new Error(problemText(ctx, d));
      const v = parse(d.body) || {};
      const known = ["identical", "differs", "template_changed", "layout_changed"];
      const said = known.includes(v.verdict) ? tr(ctx, `verify.${v.verdict}`) : tr(ctx, "verify.other", { verdict: text(v.verdict) });
      const lines = [said];
      if (kind === "dd" && v.copyIntact === false) lines.push(tr(ctx, "verify.copyBroken"));
      return { output: { type: "text", text: lines.join("\n") }, summary: { message: said } };
    });

    // Stage 6 §8.5 (D574): an issued report or document kept in the register of letters received.
    host.actions.handle("keep", keepAction);

    // A report issued: jabiz keeps what it shows with its content hash; the issued report opens.
    host.actions.handle("issue", async (ctx) => {
      const [kind, conn, a] = partsOf(ctx.node && ctx.node.key);
      if (kind !== "r" || !a) throw new Error(tr(ctx, "error.openReport"));
      const got = await reportEntry(ctx, conn, a);
      if (got.problem) throw new Error(got.problem);
      const input = { templateId: a, params: typedInput(got.entry.params, {}, ctx.params || {}) };
      const d = await call(ctx, conn, { method: "POST", path: "/api/processes/REPORT_ISSUE/latest", body: input, idempotent: true });
      if (failed(d)) throw new Error(problemText(ctx, d));
      const out = (parse(d.body) || {}).output || {};
      if (!out.runId) throw new Error(tr(ctx, "error.noAnswer"));
      const said = tr(ctx, "report.issued", { name: String(got.entry.title || a), rows: out.rowCount ?? "" });
      return { output: { type: "link", label: said, target: target(keyOf("ir", conn, out.runId)) }, summary: { message: said } };
    });

    // The access review: the access report as of the end of the period, then the reviewer's signature.
    host.actions.handle("issueAccess", async (ctx) => {
      const [kind, conn] = partsOf(ctx.node && ctx.node.key);
      if (kind !== "ar") throw new Error(tr(ctx, "error.openReview"));
      const period = periodOf(ctx.params);
      if (!period) throw new Error(tr(ctx, "review.periodNeeded"));
      if (Date.parse(period.to) > Date.now()) throw new Error(tr(ctx, "review.notEnded"));
      const input = { templateId: ACCESS_TEMPLATE, params: { asOf: period.to } };
      const d = await call(ctx, conn, { method: "POST", path: "/api/processes/REPORT_ISSUE/latest", body: input, idempotent: true });
      if (failed(d)) throw new Error(problemText(ctx, d));
      const out = (parse(d.body) || {}).output || {};
      const said = tr(ctx, "review.issued", { rows: out.rowCount ?? "" });
      return { output: { type: "text", text: said }, summary: { message: said } };
    });
    host.actions.handle("signOff", async (ctx) => {
      const [kind, conn] = partsOf(ctx.node && ctx.node.key);
      if (kind !== "ar") throw new Error(tr(ctx, "error.openReview"));
      const period = periodOf(ctx.params);
      if (!period) throw new Error(tr(ctx, "review.periodNeeded"));
      const comment = String((ctx.params && ctx.params.reviewComment) || "").trim();
      if (!comment) throw new Error(tr(ctx, "review.commentNeeded"));
      const rep = await accessReportOf(ctx, conn, period);
      if (rep.problem) throw new Error(rep.problem);
      if (!rep.run) throw new Error(tr(ctx, "review.reportMissing"));
      const input = { periodFrom: period.from, periodTo: period.to, reportRunId: rep.run.runId, reviewComment: comment };
      const d = await call(ctx, conn, { method: "POST", path: "/api/processes/ACCESS_REVIEW_SIGN_OFF/latest", body: input, idempotent: true });
      if (failed(d)) throw new Error(problemText(ctx, d));
      const out = (parse(d.body) || {}).output || {};
      const said = tr(ctx, "review.done", { changes: out.changesCount ?? "", conflicts: out.conflictsCount ?? "" });
      return { output: { type: "text", text: said }, summary: { message: said } };
    });

    // A controlled setting: proposed here, published by another person.
    host.actions.handle("propose", async (ctx) => {
      const [kind, conn, key, id] = partsOf(ctx.node && ctx.node.key);
      if (kind !== "kp" || !key) throw new Error(tr(ctx, "error.openSetting"));
      const value = String((ctx.params && ctx.params.value) ?? "");
      const reason = String((ctx.params && ctx.params.reason) || "").trim();
      const at = String((ctx.params && ctx.params.effectiveTime) || "").trim();
      if (!reason) throw new Error(tr(ctx, "controlled.reasonNeeded"));
      const input = { targetEntity: PARAM_ENTITY, values: { paramKey: key, value }, reason, ...(id ? { targetId: id } : {}), ...(at ? { effectiveTime: at } : {}) };
      const d = await call(ctx, conn, { method: "POST", path: "/api/processes/CONTROL_CHANGE_PROPOSE/latest", body: input, idempotent: true });
      if (failed(d)) throw new Error(problemText(ctx, d));
      const said = tr(ctx, "controlled.proposed", { key });
      return { output: { type: "text", text: said }, summary: { message: said } };
    });
    const change = (process, done) => async (ctx) => {
      const [kind, conn, , changeId] = partsOf(ctx.node && ctx.node.key);
      if (kind !== "kc" || !changeId) throw new Error(tr(ctx, "error.openChange"));
      const d = await call(ctx, conn, { method: "POST", path: `/api/processes/${process}/latest`, body: { changeId }, idempotent: true });
      if (failed(d)) throw new Error(problemText(ctx, d));
      const said = tr(ctx, done);
      return { output: { type: "text", text: said }, summary: { message: said } };
    };
    host.actions.handle("publish", change("CONTROL_CHANGE_PUBLISH", "controlled.published"));
    host.actions.handle("withdraw", change("CONTROL_CHANGE_WITHDRAW", "controlled.withdrawn"));

    host.trees.handle(TREE, {
      async children(ctx, parent) {
        const all = await connections(ctx);
        if (parent === null || parent === undefined) {
          if (all.length === 0) return { nodes: [{ key: "none", label: tr(ctx, "tree.none"), icon: "info", expandable: false }] };
          return { nodes: all.map((c) => ({ key: keyOf("c", c.id), label: c.name, icon: "building-2", expandable: true })) };
        }
        const [kind, conn, part] = partsOf(parent);
        const c = all.find((x) => x.id === conn);
        if (!c) return { nodes: [] };
        if (kind === "c") return { nodes: await connectionChildren(ctx, c) };
        if (kind === "g") return { nodes: await groupChildren(ctx, c, part) };
        if (kind === "todo") return { nodes: await todoChildren(ctx, c) };
        if (kind === "views") return { nodes: await viewsChildren(ctx, c) };
        if (kind === "reports") return { nodes: await reportsChildren(ctx, c) };
        return { nodes: [] };
      },
      async path(ctx, key) {
        const [kind, conn, part] = partsOf(key);
        const root = keyOf("c", conn);
        if (kind === "c") return [key];
        if (kind === "a" || kind === "t") return [root, keyOf("todo", conn), key];
        if (kind === "q") return [root, keyOf("views", conn), key];
        if (kind === "r" || kind === "iR" || kind === "iD") return [root, keyOf("reports", conn), key];
        if (kind === "ir") return [root, keyOf("reports", conn), keyOf("iR", conn), key];
        if (kind === "dd") return [root, keyOf("reports", conn), keyOf("iD", conn), key];
        if (kind === "p" || kind === "k") {
          const desc = await consoleOf(ctx, conn);
          const g = desc.data && !desc.unknown && desc.data.groups.find((x) => x && Array.isArray(x.pages) && x.pages.includes(part));
          return g ? [root, keyOf("g", conn, g.id), key] : [root, key];
        }
        return [root, key];
      },
    });

    host.pages.handle("item", {
      async render(ctx) {
        const [kind, conn, a, b, c3] = partsOf(ctx.node && ctx.node.key);
        const c = (await connections(ctx)).find((x) => x.id === conn);
        if (!c) return { view: [muted("gone", tr(ctx, "error.noConnection"))], actions: [] };
        if (kind === "a") return approvalPage(ctx, c, a, b);
        if (kind === "t") return { ...(await taskPage(ctx, c, a)), actions: [] };
        if (kind === "f") return formPage(ctx, c, a, b, parse(c3) || {});
        if (kind === "q") {
          const queries = await catalogOf(ctx, c.id, "/api/meta/queries");
          if (queries.problem) return { view: [{ type: "text", id: "problem", text: queries.problem, tone: "danger" }], actions: [] };
          const entry = queries.list.find((q) => q && q.id === a);
          const view = await templateTable(ctx, c.id, queries.list, a, { id: "t0", param: "view.q0" });
          if (entry) view.push(formatForm(ctx));
          return { title: String((entry && entry.title) || a), view, actions: entry ? ["export", "download"] : [] };
        }
        if (kind === "s") return findPageView(ctx, c);
        if (kind === "r") return reportPage(ctx, c, a);
        if (kind === "iR") return issuedReportsPage(ctx, c);
        if (kind === "ir") return issuedReportPage(ctx, c, a);
        if (kind === "iD") return issuedDocumentsPage(ctx, c);
        if (kind === "dd") return documentPage(ctx, c, a);
        if (kind === "ar") return accessReviewPage(ctx, c);
        if (kind === "o") return objectPage(ctx, c, a, b);
        if (kind === "kp") return proposePage(ctx, a, c3 || "");
        if (kind === "k" || kind === "kc") {
          const desc = await consoleOf(ctx, c.id);
          if (desc.problem) return { view: [{ type: "text", id: "problem", text: desc.problem, tone: "danger" }], actions: [] };
          const page = desc.data && !desc.unknown ? findPage(desc.data, a) : null;
          if (!page || page.kind !== "controlled") return { view: [muted("gone", tr(ctx, "error.noPage"))], actions: [] };
          return kind === "k" ? controlledPage(ctx, c, page) : changePage(ctx, c, page, b);
        }
        if (kind === "p" || kind === "d") {
          const desc = await consoleOf(ctx, c.id);
          if (desc.problem) return { view: [{ type: "text", id: "problem", text: desc.problem, tone: "danger" }], actions: [] };
          if (desc.unknown) return { view: [muted("format", tr(ctx, "error.format"))], actions: [] };
          const page = findPage(desc.data, a);
          if (!page) return { view: [muted("gone", tr(ctx, "error.noPage"))], actions: [] };
          const view = kind === "p" ? await listPage(ctx, c, desc.data, page) : await detailPage(ctx, c, desc.data, page, b);
          if (kind === "p") view.push(formatForm(ctx));
          return { title: kind === "d" ? `${page.label || page.id} ${b}` : String(page.label || page.id), view, actions: kind === "p" ? ["export", "download"] : [] };
        }
        return { view: [], actions: [] };
      },
      async onEvent(ctx, event) {
        const [, conn] = partsOf(ctx.node && ctx.node.key);
        if (event === "legacy") {
          const c = (await connections(ctx)).find((x) => x.id === conn);
          const url = legacyUrl(c, String(ctx.row || ""));
          if (url) await ctx.host.ui.openExternal(url);
          return undefined;
        }
        if (event === "propose") {
          const [kind] = partsOf(ctx.node && ctx.node.key);
          const row = parse(String(ctx.row || "")) || {};
          if (kind !== "k" || !row.k) return undefined;
          // `kp|conn|setting|its record|its value now`: the form shows the value now and starts from it.
          await ctx.host.ui.open(target(keyOf("kp", conn, row.k, row.id || "", row.v || "")), { params: { value: row.v || "" } });
          return undefined;
        }
        const m = /^ra(\d)$/.exec(event);
        if (!m) return undefined;
        const pre = (parse(String(ctx.row || "")) || [])[Number(m[1])];
        if (!pre || !pre.p) return undefined;
        await ctx.host.ui.open(formTarget(conn, pre), { params: pre.start || {} });
        return undefined;
      },
    });
  },
};
