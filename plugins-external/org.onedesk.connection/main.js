// API connection plugin: one kind ("connection") = an address (the only host the connection may reach), an
// authentication method and a secret that lives in the keychain. Other plugins call the exported action `request`
// on one connection. Sandbox rules: no console, timers or fetch; the network is ctx.host.network.
// The secret is only ever written as {{secret:name}}; the host fills it in, so it never reaches this code.
//
// 0.2.0 (stage 4.5b, docs/blueprint/stages/4-5-web.md §9, §10): a connection may name a *connector* — a plugin that
// implements "onedesk.connector/1" and says how its system signs in (`describe`). Signing in, the token, a second
// verification and signing out are the host's: this code never sees a password or a token; it writes
// {{once:password}} and {{session:c-<connection id>}} and the host fills them in. Connectors draw their pages from
// the data `request` hands back (through "onedesk.connection/1", also while a page is drawn, D564).

export const AUTH = ["none", "bearer", "basic", "header", "query"];
const METHODS = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];
const NO_BODY = ["GET", "HEAD"];
const HEADER_NAME = /^[A-Za-z0-9!#$%&'*+.^_`|~-]+$/;
const PARAM = /(^|[\s=,(&?/])(:[A-Za-z_][A-Za-z0-9_]*)/g;

export function tr(ctx, key, vars) {
  const label = ctx.t(key);
  let text = typeof label === "string" ? label : label[ctx.locale] || label["en-US"] || key;
  for (const k of Object.keys(vars || {})) text = text.split(`{${k}}`).join(String(vars[k]));
  return text;
}

function fail(ctx, key, vars) {
  return new Error(tr(ctx, key, vars));
}

// `:name` in the address is an environment parameter (e.g. https://:env_host/v1); same rule as the request plugin.
export function paramNames(text) {
  const out = [];
  for (const m of String(text || "").matchAll(PARAM)) {
    const name = m[2].slice(1);
    if (!out.includes(name)) out.push(name);
  }
  return out;
}

export function fillParams(text, values) {
  return String(text || "").replace(PARAM, (all, lead, token) => {
    const v = values[token.slice(1)];
    return v === undefined || v === "" ? all : lead + v;
  });
}

export function parseHeaders(text) {
  const out = {};
  for (const raw of String(text || "").split("\n")) {
    const line = raw.trim();
    if (!line || line.startsWith("#")) continue;
    const i = line.indexOf(":");
    if (i <= 0) continue;
    out[line.slice(0, i).trim()] = line.slice(i + 1).trim();
  }
  return out;
}

// Percent-encodes everything except {{secret:…}} which the host fills in.
export function encodePart(text) {
  return String(text)
    .split(/(\{\{[^{}]*\}\})/)
    .map((p, i) => (i % 2 === 1 ? p : encodeURIComponent(p)))
    .join("");
}

export function withQuery(url, pairs) {
  if (pairs.length === 0) return url;
  const qs = pairs.map(([k, v]) => `${encodePart(k)}=${encodePart(v)}`).join("&");
  const sep = url.includes("?") ? (url.endsWith("?") || url.endsWith("&") ? "" : "&") : "?";
  return url + sep + qs;
}

// The base address and a path always give an address on the base's own host: the path is glued after a "/", so
// "//other.example", "https://other.example" or "@other" cannot change who is called.
export function joinUrl(base, path) {
  const b = String(base || "").trim().replace(/\/+$/, "");
  let p = String(path || "").trim();
  if (/^[A-Za-z][A-Za-z0-9+.-]*:/.test(p) && !p.startsWith("/")) return null;
  if (p.includes("\\") || /[\r\n]/.test(p)) return null;
  p = p.replace(/^\/+/, "");
  return p ? `${b}/${p}` : b;
}

export function secretRef(body) {
  const ref = body && body.secret;
  return ref && typeof ref.secret === "string" && ref.secret ? ref.secret : "";
}

// What the connection adds to a call: a header or a query pair, using {{secret:name}}. Nothing for `none`.
export function authParts(body) {
  const mode = AUTH.includes(body.auth) ? body.auth : "none";
  const ref = secretRef(body);
  if (mode === "none" || !ref) return { header: null, query: null, mode, missingSecret: mode !== "none" };
  const value = `{{secret:${ref}}}`;
  const name = String(body.authName || "").trim();
  if (mode === "bearer") return { header: ["Authorization", `Bearer ${value}`], query: null, mode };
  // Basic: the host puts base64("user:secret") in place of the reference (the user name never holds a colon).
  if (mode === "basic") {
    const user = String(body.username || "").trim();
    return { header: user && !user.includes(":") ? ["Authorization", `Basic {{secret:${ref}|basic:${user}}}`] : null, query: null, mode, badUser: user === "" ? "noUsername" : user.includes(":") ? "badUsername" : "" };
  }
  if (mode === "header") return { header: name ? [name, value] : null, query: null, mode, badName: !HEADER_NAME.test(name) };
  // in a query the host percent-encodes the value (`|url`)
  return { header: null, query: name ? [name, `{{secret:${ref}|url}}`] : null, mode, badName: !name };
}

// The caller (another plugin) must not name secrets: only the connection's own authentication may.
export function hasSecretRef(text) {
  const t = String(text === undefined || text === null ? "" : text);
  return t.includes("{{secret:") || t.includes("{{session:") || t.includes("{{once:");
}

export function assertNoSecretRefs(ctx, i) {
  const texts = [i.path, i.method];
  for (const part of [i.query, i.headers]) {
    if (part && typeof part === "object") for (const k of Object.keys(part)) texts.push(k, part[k]);
  }
  if (i.body !== undefined && i.body !== null) texts.push(typeof i.body === "string" ? i.body : JSON.stringify(i.body));
  if (texts.some(hasSecretRef)) throw fail(ctx, "error.secretRef");
}

// Builds the request for the network host interface. Throws (with the user's language) on a bad input.
export function buildRequest(ctx, body, input, values) {
  const i = input || {};
  assertNoSecretRefs(ctx, i);
  const method = String(i.method || "GET").toUpperCase();
  if (!METHODS.includes(method)) throw fail(ctx, "error.method");
  const base = fillParams(body.url, values || {}).trim();
  if (!base) throw fail(ctx, "error.noUrl");
  if (!/^https?:\/\//i.test(base)) throw fail(ctx, "error.badUrl");
  const joined = joinUrl(base, i.path);
  if (joined === null) throw fail(ctx, "error.badPath");
  const auth = authParts(body);
  if (auth.missingSecret) throw fail(ctx, "error.noSecret");
  if (auth.badUser) throw fail(ctx, `error.${auth.badUser}`);
  if (auth.badName || (auth.mode === "header" && !auth.header) || (auth.mode === "query" && !auth.query)) throw fail(ctx, "error.noAuthName");

  const pairs = [];
  const q = i.query;
  if (q && typeof q === "object") for (const k of Object.keys(q)) pairs.push([k, String(q[k])]);
  if (auth.query) pairs.push(auth.query);

  const headers = { ...parseHeaders(body.headers) };
  const extra = i.headers && typeof i.headers === "object" ? i.headers : {};
  for (const k of Object.keys(extra)) {
    if (!HEADER_NAME.test(k)) throw fail(ctx, "error.headerName", { name: k });
    headers[k] = String(extra[k]);
  }
  if (auth.header) {
    for (const k of Object.keys(headers)) if (k.toLowerCase() === auth.header[0].toLowerCase()) delete headers[k];
    headers[auth.header[0]] = auth.header[1];
  }

  const request = { method, url: withQuery(joined, pairs) };
  if (Object.keys(headers).length > 0) request.headers = headers;
  if (!NO_BODY.includes(method) && i.body !== undefined && i.body !== null && i.body !== "") {
    request.body = typeof i.body === "string" ? i.body : JSON.stringify(i.body);
  }
  return request;
}

function bodyOf(ctx, input) {
  const b = { ...((ctx.resource && ctx.resource.body) || {}) };
  const src = input || {};
  for (const k of Object.keys(src)) if (k.startsWith("body.")) b[k.slice(5)] = src[k];
  const draft = ctx.draft || {};
  for (const k of Object.keys(draft)) if (k.startsWith("body.") && typeof draft[k] === "string") b[k.slice(5)] = draft[k];
  return b;
}

async function paramValues(ctx, text) {
  const values = {};
  for (const name of paramNames(text)) {
    const typed = ctx.params && ctx.params[name];
    if (typed !== undefined && typed !== "") {
      values[name] = typed;
      continue;
    }
    const found = await ctx.host.params.get(name);
    values[name] = found && found.found ? found.value : "";
  }
  return values;
}

// ---- connectors (0.2.0) ----------------------------------------------------------------------------------------

export const CONNECTOR = "onedesk.connector/1";
export const KEEP = ["memory", "keychain"];
const LOGIN_KINDS = ["password", "oauth", "apiKey"];
// The reasons a call through a signed-in connection is refused that a connector shows as words (not as a failure).
const SESSION_REASONS = ["noSession", "stepUpFailed", "cancelled", "timeout", "noOnceValue"];

// The session the host keeps for one connection.
export const sessionName = (resource) => `c-${resource.id}`;

// The sign-in way of the connector the connection picked (or its first).
export function loginOf(desc, body) {
  const ways = (desc && Array.isArray(desc.logins) ? desc.logins : []).filter((l) => l && typeof l.id === "string" && LOGIN_KINDS.includes(l.kind));
  return ways.find((l) => l.id === body.login) || ways[0] || null;
}

// Where the token is kept: what the connector allows, the connection's choice only stricter.
export function keepOf(desc, body) {
  const allowed = desc && desc.sessionStorage === "keychain" ? "keychain" : "memory";
  return allowed === "keychain" && body.keep !== "memory" ? "keychain" : "memory";
}

// `{{name}}` in a connector's template: what the person typed that is not secret (the user name). `{{once:…}}` and
// `{{session}}` stay for later.
export function fillTemplate(value, vars) {
  if (typeof value === "string") return value.replace(/\{\{([A-Za-z_][A-Za-z0-9_]*)\}\}/g, (all, k) => (k in vars ? vars[k] : all));
  if (Array.isArray(value)) return value.map((v) => fillTemplate(v, vars));
  if (value && typeof value === "object") {
    const out = {};
    for (const k of Object.keys(value)) out[k] = fillTemplate(value[k], vars);
    return out;
  }
  return value;
}

// Every text of a (JSON) value with `f` applied.
function sessionsIn(v, f) {
  if (typeof v === "string") return f(v);
  if (Array.isArray(v)) return v.map((x) => sessionsIn(x, f));
  if (v && typeof v === "object") {
    const out = {};
    for (const k of Object.keys(v)) out[k] = sessionsIn(v[k], f);
    return out;
  }
  return v;
}

// A request the connector describes (`{ method, path, headers?, body? }`) on this connection's address.
export function connectorRequest(ctx, base, part, name, vars) {
  const url = joinUrl(base, part.path);
  if (url === null) throw fail(ctx, "error.badPath");
  const session = `{{session:${name}}}`;
  // `{{session.<sub>}}`: another value the sign-in answer gave (`capture.also`, e.g. a refresh token).
  const sessions = (t) => t.split("{{session}}").join(session).replace(/\{\{session\.([A-Za-z0-9_-]{1,32})(\|[a-z0-9]+)?\}\}/g, (_, sub, enc) => `{{session:${name}.${sub}${enc || ""}}}`);
  const fill = (v) => fillTemplate(sessionsIn(v, sessions), vars || {});
  const out = { method: String(part.method || "GET").toUpperCase(), url };
  if (part.headers && typeof part.headers === "object") {
    out.headers = {};
    for (const k of Object.keys(part.headers)) out.headers[k] = fill(String(part.headers[k]));
  }
  if (part.body !== undefined && part.body !== null) {
    const b = fill(part.body);
    out.body = typeof b === "string" ? b : JSON.stringify(b);
  }
  return out;
}

// The value at a JSON pointer ("/a/0/b") of a JSON text, as text ("" when absent).
export function pointerText(text, ptr) {
  let v;
  try {
    v = JSON.parse(text);
  } catch (e) {
    return "";
  }
  for (const part of String(ptr || "").split("/").slice(1)) {
    const k = part.replace(/~1/g, "/").replace(/~0/g, "~");
    if (v === null || typeof v !== "object" || !(k in v)) return "";
    v = v[k];
  }
  return v === null || v === undefined ? "" : typeof v === "string" ? v : JSON.stringify(v);
}

// Whether a sign-in answer asks for a code: `when: { json: <pointer>, equals: <text> }`.
export function challengeAsked(when, text) {
  if (!when || typeof when.json !== "string") return false;
  return pointerText(text, when.json) === String(when.equals);
}

async function describe(ctx, connector) {
  if (!connector) return null;
  const r = await ctx.host.interfaces.call(CONNECTOR, "describe", {}, { plugin: connector });
  return (r && r.data) || null;
}

function baseOf(ctx, body, values) {
  const base = fillParams(body.url, values || {}).trim();
  if (!base) throw fail(ctx, "error.noUrl");
  if (!/^https?:\/\//i.test(base)) throw fail(ctx, "error.badUrl");
  return base;
}

// The request with what the connector says: the session in its header, the second verification, the real address.
export function withConnector(ctx, request, desc, body, resource, base, input) {
  const login = loginOf(desc, body);
  const name = sessionName(resource);
  if (login && login.kind !== "apiKey") {
    const auth = (desc && desc.auth) || {};
    const header = typeof auth.header === "string" && auth.header ? auth.header : "Authorization";
    const value = typeof auth.value === "string" && auth.value ? auth.value : "Bearer {{session}}";
    request.headers = { ...(request.headers || {}) };
    for (const k of Object.keys(request.headers)) if (k.toLowerCase() === header.toLowerCase()) delete request.headers[k];
    request.headers[header] = value.split("{{session}}").join(`{{session:${name}}}`);
  }
  const su = desc && desc.stepUp;
  if (su && su.when && su.request && su.capture) {
    request.stepUp = {
      when: su.when,
      ask: su.ask,
      request: connectorRequest(ctx, base, su.request, name, {}),
      captureSession: { name, from: su.capture.from, ...(su.capture.expiresIn ? { expiresIn: su.capture.expiresIn } : {}), storage: keepOf(desc, body) },
    };
  }
  if (desc && desc.realAddress === true) request.realAddress = true;
  if (input && input.idempotent === true) request.idempotent = true;
  return request;
}

async function send(ctx, body, input) {
  const values = await paramValues(ctx, body.url);
  const desc = body.connector && ctx.resource ? await describe(ctx, body.connector) : null;
  const login = desc ? loginOf(desc, body) : null;
  // A connection whose connector signs in: its own authentication is the session (an API key still uses the secret).
  const own = desc && login && login.kind !== "apiKey" ? { ...body, auth: "none" } : body;
  let request = buildRequest(ctx, own, input, values);
  if (desc) request = withConnector(ctx, request, desc, body, ctx.resource, baseOf(ctx, body, values), input);
  try {
    // `toFile` (in a run): the answer goes into a file of this plugin's data folder, handed to the caller (D566).
    if (input && input.toFile === true) {
      const { stepUp, idempotent, realAddress, ...plain } = request;
      const file = `tmp/answer-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`;
      const r = await ctx.host.transfer.download({ ...plain, to: file, timeoutMs: 600000 });
      return { status: r.status, statusText: "", headers: r.headers || {}, body: "", file: r.status >= 200 && r.status < 300 ? file : undefined, bytes: r.bytes || 0 };
    }
    return await ctx.host.network.request(request);
  } catch (err) {
    const reason = err && err.params && err.params.reason ? `/${err.params.reason}` : "";
    throw Object.assign(new Error(`${tr(ctx, "error.network")} (${(err && err.code) || "error"}${reason})`), { code: err && err.code, params: err && err.params });
  }
}

// What a connection with a connector shows: the sign-in way, where the token is kept, signed in or not.
async function connectorFields(ctx, b, ro) {
  let list = [];
  try {
    list = await ctx.host.interfaces.list(CONNECTOR);
  } catch (e) {
    list = [];
  }
  if (list.length === 0 && !b.connector) return { view: [], desc: null };
  const f = (name, kind, extra) => ({ name, label: ctx.t(`field.${name}`), kind, bind: `body.${name}`, ...ro, ...(extra || {}) });
  // Each connector names its system in its own words (`describe().label`).
  const named = [];
  for (const c of list) {
    let label = c.plugin;
    try {
      const d = await describe(ctx, c.plugin);
      if (d && typeof d.label === "string" && d.label) label = d.label;
    } catch (e) {
      label = c.plugin;
    }
    named.push({ value: c.plugin, label });
  }
  const options = [{ value: "", label: ctx.t("connector.none") }, ...named];
  const fields = [f("connector", "enum", { options })];
  let desc = null;
  let note = null;
  if (b.connector) {
    try {
      desc = await describe(ctx, b.connector);
    } catch (e) {
      note = { type: "text", id: "connector-note", text: tr(ctx, "connector.missing"), tone: "danger" };
    }
  }
  if (desc) {
    const ways = (Array.isArray(desc.logins) ? desc.logins : []).filter((l) => l && LOGIN_KINDS.includes(l.kind));
    if (ways.length > 1) fields.push(f("login", "enum", { options: ways.map((l) => ({ value: l.id, label: typeof l.label === "string" ? l.label : l.id })) }));
    const login = loginOf(desc, b);
    if (login && login.kind !== "apiKey" && desc.sessionStorage === "keychain") fields.push(f("keep", "enum", { options: KEEP.map((k) => ({ value: k, label: ctx.t(`keep.${k}`) })) }));
    if (login && login.kind !== "apiKey" && ctx.resource && ctx.resource.id) {
      let signedIn = false;
      try {
        signedIn = await ctx.host.network.hasSession(sessionName(ctx.resource));
      } catch (e) {
        signedIn = false;
      }
      const state = signedIn ? (keepOf(desc, b) === "keychain" ? "signIn.state.keychain" : "signIn.state.memory") : "signIn.state.out";
      note = { type: "text", id: "connector-note", text: tr(ctx, state), tone: signedIn ? "default" : "muted" };
    }
  }
  return { view: [{ type: "form", id: "connector", layout: "strip", fields }, ...(note ? [note] : [])], desc };
}

export default {
  activate(host) {
    host.pages.handle("editor", {
      async render(ctx) {
        const b = bodyOf(ctx, null);
        const auth = AUTH.includes(b.auth) ? b.auth : "none";
        const ro = ctx.run ? { readOnly: true } : {};
        const f = (name, kind, extra) => ({ name, label: ctx.t(`field.${name}`), kind, bind: `body.${name}`, ...ro, ...(extra || {}) });
        const view = [
          {
            type: "form",
            id: "address",
            layout: "strip",
            fields: [f("url", "text", { placeholder: ctx.t("field.url.placeholder"), fill: true, ...(ctx.run ? {} : { required: true }) }), f("testPath", "text", { placeholder: ctx.t("field.testPath.placeholder") })],
          },
        ];
        const names = paramNames(b.url);
        if (names.length > 0) {
          const fields = [];
          for (const name of names) {
            const field = { name, label: name, kind: "text", param: true };
            if (ctx.run) {
              field.envValue = (ctx.run.params && ctx.run.params[name]) || "";
              field.readOnly = true;
            } else {
              const found = await ctx.host.params.get(name);
              if (found.found) {
                field.envValue = found.value;
                field.envSource = found.sourceName;
              }
            }
            fields.push(field);
          }
          view.push({ type: "form", id: "params", layout: "strip", fields });
        }
        const conn = await connectorFields(ctx, b, ro);
        view.push(...conn.view);
        const login = conn.desc ? loginOf(conn.desc, b) : null;
        // With a connector that signs in, the connection's own authentication is the session: no method, no secret.
        if (!login || login.kind === "apiKey") {
          const authFields = [f("auth", "enum", { options: AUTH.map((a) => ({ value: a, label: ctx.t(`auth.${a}`) })) })];
          if (auth === "basic") authFields.push(f("username", "text", { placeholder: ctx.t("field.username.placeholder") }));
          if (auth === "header" || auth === "query") authFields.push(f("authName", "text", { placeholder: ctx.t(auth === "header" ? "field.authName.header" : "field.authName.query") }));
          if (auth !== "none") authFields.push(f("secret", "secret", { hint: ctx.t(auth === "basic" ? "field.secret.hintBasic" : "field.secret.hint") }));
          view.push({ type: "form", id: "auth", layout: "strip", fields: authFields });
        }
        view.push({ type: "form", id: "headers", layout: "stack", fields: [f("headers", "longtext", { placeholder: ctx.t("field.headers.placeholder") })] });
        view.push({ type: "text", id: "note", text: tr(ctx, "note.host"), tone: "muted" });
        return { view };
      },
    });

    host.actions.handle("test", async (ctx, input) => {
      const body = bodyOf(ctx, input);
      const started = Date.now();
      const res = await send(ctx, body, { method: "GET", path: body.testPath || "" });
      const ms = Date.now() - started;
      if (res.status >= 400) throw fail(ctx, "test.failed", { status: res.status });
      return { output: { type: "text", text: tr(ctx, "test.ok", { status: res.status, ms }) }, summary: { message: tr(ctx, "summary.test", { status: res.status, ms }) } };
    });

    // Called by other plugins on one connection (`ctx.resource`, chosen by the caller), with `actions.call` or
    // through "onedesk.connection/1" (also while a page is drawn):
    // { method?, path?, query?: {name: value}, headers?: {name: value}, body?: string|object, inline?: boolean, idempotent?: boolean, toFile?: boolean }
    // `toFile` (only in a run): the answer is written to a file the caller gets as `output.file` (its own data folder).
    // → the response body as text; with `inline: true` a JSON text { status, statusText, headers, body }. `data` always
    // carries { status, statusText, headers, body, truncated, steppedUp? } — or, when the connection is not signed in
    // (or the person cancelled a verification), { status: 0, error: "noSession" | "stepUpFailed" | "cancelled" | … }.
    host.actions.handle("request", async (ctx, input) => {
      if (!ctx.resource) throw fail(ctx, "error.noConnection");
      const body = bodyOf(ctx, null);
      let res;
      try {
        res = await send(ctx, body, input);
      } catch (err) {
        const reason = err && err.params && err.params.reason;
        if (body.connector && SESSION_REASONS.includes(reason)) {
          const data = { status: 0, error: reason };
          return { output: { type: "text", text: JSON.stringify(data) }, data, summary: { message: tr(ctx, `signIn.error.${reason === "noSession" ? "noSession" : "other"}`) } };
        }
        throw err;
      }
      if (res.file) {
        const data = { status: res.status, statusText: "", headers: res.headers || {}, body: "", bytes: res.bytes, truncated: false };
        return { output: { type: "text", file: res.file }, data, summary: { message: tr(ctx, "summary.request", { status: res.status }) } };
      }
      const text = String(res.body || "");
      const data = { status: res.status, statusText: res.statusText || "", headers: res.headers || {}, body: text, truncated: res.truncated === true, ...(res.steppedUp ? { steppedUp: true } : {}) };
      const summary = { message: tr(ctx, "summary.request", { status: res.status }) };
      if (input && input.inline === true) return { output: { type: "text", text: JSON.stringify(data) }, data, summary };
      return { output: { type: "text", text }, data, summary };
    });

    // "onedesk.connection/1": is this connection signed in? → data { signedIn, connector }.
    host.actions.handle("status", async (ctx) => {
      if (!ctx.resource) throw fail(ctx, "error.noConnection");
      const body = bodyOf(ctx, null);
      const signedIn = body.connector ? await ctx.host.network.hasSession(sessionName(ctx.resource)) : false;
      return { output: { type: "none" }, data: { signedIn, connector: body.connector || "" } };
    });

    // Signing in the way the connector says: the password is asked here and goes only to the sign-in request; the
    // token the system answers with is kept by the host.
    host.actions.handle("signIn", async (ctx, input) => {
      const body = bodyOf(ctx, input);
      if (!body.connector) throw fail(ctx, "error.noConnector");
      const desc = await describe(ctx, body.connector);
      const login = loginOf(desc, body);
      if (!desc || !login) throw fail(ctx, "error.noLogin");
      const name = sessionName(ctx.resource);
      const values = await paramValues(ctx, body.url);
      const base = baseOf(ctx, body, values);
      const keep = keepOf(desc, body);
      const label = typeof desc.label === "string" ? desc.label : body.connector;
      if (login.kind === "apiKey") return { output: { type: "text", text: tr(ctx, "signIn.apiKey") } };
      const capture = login.capture || {};
      const session = { name, from: capture.from || (login.kind === "oauth" ? "json:/access_token" : "json:/accessToken"), storage: keep };
      if (capture.expiresIn) session.expiresIn = capture.expiresIn;
      if (capture.also && typeof capture.also === "object") session.also = capture.also;
      if (desc.logout && desc.logout.path !== undefined) session.logout = connectorRequest(ctx, base, desc.logout, name, {});
      if (login.kind === "oauth") {
        const abs = (p) => (/^https:\/\//i.test(String(p || "")) ? String(p) : joinUrl(base, p));
        const r = await ctx.host.network.oauth({
          authorizeUrl: abs(login.authorize),
          tokenUrl: abs(login.token),
          clientId: String(login.clientId || ""),
          ...(login.scope ? { scope: String(login.scope) } : {}),
          title: tr(ctx, "signIn.title", { name: label }),
          captureSession: session,
        });
        if (!r || !r.ok) throw fail(ctx, "signIn.failed", { status: (r && r.status) || 0 });
        return { output: { type: "text", text: tr(ctx, "signIn.ok", { name: label }) }, summary: { message: tr(ctx, "signIn.ok", { name: label }) } };
      }
      const asked = await ctx.host.ui.ask({
        title: tr(ctx, "signIn.title", { name: label }),
        fields: [
          { name: "user", label: tr(ctx, "signIn.user") },
          { name: "password", label: tr(ctx, "signIn.password"), secret: true, kind: "password" },
        ],
      });
      const user = String((asked && asked.values && asked.values.user) || "");
      const req = connectorRequest(ctx, base, login.request || {}, name, { user });
      if (desc.realAddress === true) req.realAddress = true;
      let r = await ctx.host.network.request({ ...req, captureSession: session });
      // The system asks for a code at sign-in (`challenge`): it answers without a token and with a challenge to
      // answer; the code goes only to the verification request, which brings the token.
      const ch = login.challenge;
      if (r.status < 400 && !(r.session && r.session.captured) && ch && ch.request && challengeAsked(ch.when, r.body)) {
        const challenge = pointerText(r.body, ch.take || "/challenge");
        const code = await ctx.host.ui.ask({
          title: tr(ctx, "signIn.title", { name: label }),
          message: tr(ctx, "signIn.codeMessage"),
          fields: [{ name: "code", label: tr(ctx, "signIn.code"), secret: true, kind: "code" }],
        });
        if (!code) throw fail(ctx, "signIn.failed", { status: r.status });
        const verify = connectorRequest(ctx, base, ch.request, name, { user, challenge });
        if (desc.realAddress === true) verify.realAddress = true;
        r = await ctx.host.network.request({ ...verify, captureSession: session });
      }
      if (r.status >= 400 || !r.session || !r.session.captured) throw fail(ctx, "signIn.failed", { status: r.status });
      return { output: { type: "text", text: tr(ctx, "signIn.ok", { name: label }) }, summary: { message: tr(ctx, "signIn.ok", { name: label }) } };
    });

    // Signing out: the host sends the system's sign-out request and forgets the token.
    host.actions.handle("signOut", async (ctx) => {
      if (!ctx.resource) throw fail(ctx, "error.noConnection");
      await ctx.host.network.endSession(sessionName(ctx.resource));
      return { output: { type: "text", text: tr(ctx, "signOut.ok") }, summary: { message: tr(ctx, "signOut.ok") } };
    });
  },
};
