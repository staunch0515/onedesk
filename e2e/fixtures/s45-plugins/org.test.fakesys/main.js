// A connector for the fake ERP of e2e/s45-connector.spec.ts (stage 4.5b): it says how the system signs in
// (`describe`), lists its approvals as tasks ("onedesk.task-source/1"), and draws a tree per connection — a
// server-paged orders table, the approvals (with a value shown but not kept) and an old admin page. Every request
// goes through the connection ("onedesk.connection/1"): this code never sees a password or a token.

const CONN = "onedesk.connection/1";
const ME = "org.test.fakesys";
const LABEL = "Fake ERP";
const PAGE = 10;

export const DESC = {
  label: LABEL,
  logins: [
    { id: "password", kind: "password", label: "User name and password", request: { method: "POST", path: "/api/auth/login", headers: { "content-type": "application/json" }, body: { user: "{{user}}", password: "{{once:password|json}}" } }, capture: { from: "json:/accessToken", expiresIn: "json:/expiresIn" } },
  ],
  sessionStorage: "memory",
  auth: { header: "Authorization", value: "Bearer {{session}}" },
  logout: { method: "POST", path: "/api/auth/logout", headers: { Authorization: "Bearer {{session}}" } },
  stepUp: {
    when: { status: 403, json: "/code", equals: "MFA_REQUIRED" },
    ask: { title: "Fake ERP wants a verification code", fields: [{ name: "code", label: "Code from your authenticator", secret: true, kind: "code" }] },
    request: { method: "POST", path: "/api/auth/step-up", headers: { "content-type": "application/json", Authorization: "Bearer {{session}}" }, body: { code: "{{once:code|json}}" } },
    capture: { from: "json:/accessToken" },
  },
  realAddress: true,
};

const target = (key) => `node:${ME}:fake/${encodeURIComponent(key)}`;

async function connections(ctx) {
  const list = await ctx.host.interfaces.resources(CONN);
  return list.filter((r) => r.fields && r.fields.connector === ME);
}

async function call(ctx, conn, req) {
  const r = await ctx.host.interfaces.call(CONN, "request", { ...req, inline: true }, { resource: conn });
  return (r && r.data) || { status: 0, error: "noAnswer" };
}

const json = (d) => {
  try {
    return JSON.parse(d.body || "null");
  } catch (e) {
    return null;
  }
};

const notSignedIn = (name) => `Not signed in to ${LABEL} on “${name}”. Open the connection and press Sign in.`;

async function ordersPage(ctx, conn) {
  const q = JSON.parse((ctx.params && ctx.params["view.q"]) || "{}");
  const offset = Number(q.offset) || 0;
  const d = await call(ctx, conn, { method: "POST", path: "/api/orders/query", headers: { "content-type": "application/json" }, body: { offset, limit: PAGE, sorts: q.sorts || [], filters: q.filters || [] } });
  if (d.error) return [{ type: "text", id: "state", text: notSignedIn(conn), tone: "muted" }];
  const r = json(d) || { rows: [], total: 0 };
  return [
    {
      type: "table",
      id: "orders",
      columns: [{ key: "no", label: "Order" }, { key: "customer", label: "Customer" }, { key: "state", label: "State" }],
      rows: r.rows.map((x) => [x.no, x.customer, x.state]),
      queryParam: "view.q",
      paging: { offset, limit: PAGE, total: r.total },
      sortable: ["no", "customer"],
      sorts: q.sorts || [],
      filterable: [{ column: "state", operators: ["eq", "ne"], values: [{ value: "open", label: "Open" }, { value: "shipped", label: "Shipped" }] }],
      filters: q.filters || [],
    },
  ];
}

async function approvalPage(ctx, conn, task) {
  const d = await call(ctx, conn, { path: `/api/tasks/${encodeURIComponent(task)}` });
  if (d.error) return [{ type: "text", id: "state", text: notSignedIn(conn), tone: "muted" }];
  const t = json(d) || {};
  return [
    { type: "text", id: "what", text: `${t.title || task}\n\n${t.detail || ""}`, format: "markdown" },
    // The other system says the phone number is personal: shown now, never kept.
    { type: "form", id: "who", layout: "stack", fields: [{ name: "phone", label: "Customer phone", kind: "text", ephemeral: true, value: String(t.phone || "") }] },
  ];
}

export default {
  activate(host) {
    host.actions.handle("describe", async () => ({ output: { type: "none" }, data: DESC }));

    host.actions.handle("list", async (ctx) => {
      const tasks = [];
      for (const c of await connections(ctx)) {
        const d = await call(ctx, c.id, { path: "/api/tasks" });
        if (d.error) return { output: { type: "none" }, data: { label: LABEL, error: notSignedIn(c.name) } };
        for (const t of (json(d) || {}).tasks || []) tasks.push({ id: `${c.id}.${t.id}`, title: t.title, system: c.name, at: t.at, target: target(`t.${c.id}.${t.id}`) });
      }
      return { output: { type: "none" }, data: { label: LABEL, tasks } };
    });

    host.actions.handle("approve", async (ctx) => {
      const key = (ctx.node && ctx.node.key) || "";
      const [kind, conn, task] = key.split(".");
      if (kind !== "t") throw new Error("Open an approval first.");
      const d = await call(ctx, conn, { method: "POST", path: `/api/tasks/${encodeURIComponent(task)}/approve`, headers: { "content-type": "application/json" }, body: { ok: true }, idempotent: true });
      if (d.error) throw new Error(d.error === "noSession" ? notSignedIn(conn) : `The verification was not finished (${d.error}).`);
      if (d.status >= 400) throw new Error(`${LABEL} refused: ${d.status}`);
      const text = `Approved ${task}${d.steppedUp ? " after the verification" : ""}.`;
      return { output: { type: "text", text }, summary: { message: text } };
    });

    host.trees.handle("fake", {
      async children(ctx, parent) {
        if (parent === null || parent === undefined) return { nodes: (await connections(ctx)).map((c) => ({ key: `c.${c.id}`, label: c.name, icon: "server", expandable: true })) };
        const [kind, conn] = parent.split(".");
        if (kind === "c") {
          return {
            nodes: [
              { key: `orders.${conn}`, label: "Orders", icon: "table", expandable: false },
              { key: `tasks.${conn}`, label: "Approvals", icon: "inbox", expandable: true },
              { key: `legacy.${conn}`, label: "Reports (old admin page)", icon: "external-link", expandable: false },
            ],
          };
        }
        if (kind === "tasks") {
          const d = await call(ctx, conn, { path: "/api/tasks" });
          if (d.error) return { nodes: [] };
          return { nodes: ((json(d) || {}).tasks || []).map((t) => ({ key: `t.${conn}.${t.id}`, label: t.title, icon: "circle-dot", expandable: false })) };
        }
        return { nodes: [] };
      },
      async path(ctx, key) {
        const [kind, conn] = key.split(".");
        if (kind === "c") return [key];
        if (kind === "t") return [`c.${conn}`, `tasks.${conn}`, key];
        return [`c.${conn}`, key];
      },
    });

    host.pages.handle("item", {
      async render(ctx) {
        const key = (ctx.node && ctx.node.key) || "";
        const [kind, conn, task] = key.split(".");
        if (kind === "orders") return { view: await ordersPage(ctx, conn) };
        if (kind === "t") return { view: await approvalPage(ctx, conn, task) };
        if (kind === "legacy") {
          return {
            view: [
              { type: "text", id: "why", text: "Reports are still on the old admin page. It opens in a new browser tab.", tone: "muted" },
              { type: "table", id: "legacy", columns: [{ key: "what", label: "Page" }], rows: [["Reports"]], rowActions: [{ id: "openLegacy", label: "Open in a new tab", icon: "external-link" }] },
            ],
          };
        }
        return { view: [] };
      },
      async onEvent(ctx, event) {
        if (event !== "openLegacy") return undefined;
        const [, conn] = ((ctx.node && ctx.node.key) || "").split(".");
        const c = (await connections(ctx)).find((x) => x.id === conn);
        if (c) await ctx.host.ui.openExternal(`${String(c.fields.url).replace(/\/+$/, "")}/admin/reports`);
        return undefined;
      },
    });
  },
};
