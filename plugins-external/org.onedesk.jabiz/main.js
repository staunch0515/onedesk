// The jabiz connector (stage 4.5c, docs/blueprint/stages/4-5-web.md §13): jabiz's back office inside OneDesk.
//
// - How jabiz signs in (`onedesk.connector/1` → `describe`): user name and password on the `admin` entry, a code at
//   sign-in when jabiz asks for one (`status: MFA_REQUIRED` + `challenge`), a fresh TOTP code before the actions that
//   need one (403 with the rule `MFA_REQUIRED`), the person's real address. The token stays in the host's memory.
// - Every request goes through the connection ("onedesk.connection/1"): this code never sees a password or a token.
// - The tree grows from jabiz's own description (`GET /api/meta/console`, docs/handoff/jabiz-console-api.md):
//   groups are folders, list pages are tables jabiz pages, sorts and filters, a row opens its detail page; pages this
//   connector cannot draw (a `kind` or `format` it does not know, the controlled settings) open on the old admin page.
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
        capture: { from: "json:/accessToken" },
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
    logout: { method: "POST", path: "/api/auth/logout", headers: { ...JSON_HEADERS, Authorization: "Bearer {{session}}" }, body: { entry: "admin" } },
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
  return (r && r.data) || { status: 0, error: "noAnswer" };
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

// ---- the tree ----------------------------------------------------------------------------------------------------

function pageNode(ctx, c, p) {
  if (p.kind === "list") return { key: keyOf("p", c.id, p.id), label: String(p.label || p.id), icon: "table", expandable: false };
  // A page this connector does not draw (controlled settings, a kind it does not know): the old admin page.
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
  nodes.push({ key: keyOf("views", c.id), label: tr(ctx, "tree.views"), icon: "database", expandable: true });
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
        return { nodes: [] };
      },
      async path(ctx, key) {
        const [kind, conn, part] = partsOf(key);
        const root = keyOf("c", conn);
        if (kind === "c") return [key];
        if (kind === "a" || kind === "t") return [root, keyOf("todo", conn), key];
        if (kind === "q") return [root, keyOf("views", conn), key];
        if (kind === "p") {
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
          return { title: String((entry && entry.title) || a), view: await templateTable(ctx, c.id, queries.list, a, { id: "t0", param: "view.q0" }), actions: [] };
        }
        if (kind === "p" || kind === "d") {
          const desc = await consoleOf(ctx, c.id);
          if (desc.problem) return { view: [{ type: "text", id: "problem", text: desc.problem, tone: "danger" }], actions: [] };
          if (desc.unknown) return { view: [muted("format", tr(ctx, "error.format"))], actions: [] };
          const page = findPage(desc.data, a);
          if (!page) return { view: [muted("gone", tr(ctx, "error.noPage"))], actions: [] };
          const view = kind === "p" ? await listPage(ctx, c, desc.data, page) : await detailPage(ctx, c, desc.data, page, b);
          return { title: kind === "d" ? `${page.label || page.id} ${b}` : String(page.label || page.id), view, actions: [] };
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
