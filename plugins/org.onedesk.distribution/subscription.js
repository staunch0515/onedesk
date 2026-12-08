// The subscription page (订阅, stage 3 §1.2, §7.3): an address and the publisher the reader confirmed. "Check" fetches the
// list and brings its files here; "Confirm the publisher" is asked once (and again if they change keys, with a proof);
// "Get" installs or imports the picked item through the framework's own confirmations. An ordinary page: put it in a
// book and that book is the reader's subscription book (书-27).

import { callsOf, callsView, takeAnyway, takeCalls } from "./calls.js";
import { check, trust } from "./place.js";
import { get, presentRoots, rowsOf, withdrawnLines } from "./items.js";
import { MAX_NAME, MAX_TEXT, answer, clean, stamp, tr } from "./shared.js";

export const PICK = "view.pick";

/** The page's state from the resource's body. */
export function stateOf(res) {
  const b = (res && res.body) || {};
  return {
    address: typeof b.address === "string" ? b.address : "",
    root: typeof b.root === "string" ? b.root : "",
    name: typeof b.name === "string" ? b.name : "",
    serial: typeof b.serial === "number" ? b.serial : 0,
    listSha: typeof b.listSha === "string" ? b.listSha : "",
    checkedAt: typeof b.checkedAt === "number" ? b.checkedAt : 0,
    list: b.list && typeof b.list === "object" ? b.list : null,
    pending: b.pending && typeof b.pending === "object" ? b.pending : null,
    error: typeof b.error === "string" ? b.error : "",
    files: b.files && typeof b.files === "object" ? b.files : {},
    calls: callsOf(b),
  };
}

export const STORED = ["root", "name", "serial", "listSha", "checkedAt", "list", "pending", "error", "files", "calls"];
export function changesOf(state) {
  const out = {};
  for (const k of STORED) out[`body.${k}`] = state[k] === undefined ? null : state[k];
  return out;
}

export function publisherLines(ctx, s) {
  const out = [];
  if (s.root) out.push(tr(ctx, "publisher.confirmed", { name: clean(s.name, MAX_NAME), fingerprint: s.root }));
  if (s.pending) {
    const key = s.pending.relation === "rotated" ? "publisher.rotated" : "publisher.first";
    out.push(tr(ctx, key, { name: clean(s.pending.name, MAX_NAME), fingerprint: clean(s.pending.fingerprint || s.pending.root, MAX_NAME) }));
  }
  if (s.checkedAt) out.push(tr(ctx, "checkedAt", { at: stamp(s.checkedAt) }));
  if (s.error) out.push(tr(ctx, `error.${s.error}`) === `error.${s.error}` ? tr(ctx, "error.other", { reason: s.error }) : tr(ctx, `error.${s.error}`));
  return out;
}

export async function renderSubscription(ctx) {
  const s = stateOf(ctx.resource);
  const view = [
    {
      type: "form",
      id: "where",
      layout: "stack",
      fields: [{ name: "address", label: ctx.t("field.address"), kind: "text", bind: "body.address", hint: ctx.t("field.address.hint"), placeholder: "https://…/" }],
    },
  ];
  const lines = publisherLines(ctx, s);
  if (lines.length) view.push({ type: "text", id: "state", text: lines.join("\n\n"), tone: s.error ? "danger" : undefined });
  if (s.list && s.list.title) view.push({ type: "text", id: "title", text: `### ${clean(s.list.title, MAX_NAME)}\n\n${clean(s.list.description || "", MAX_TEXT)}`, format: "markdown" });
  if (s.root && s.list) {
    const installed = await ctx.host.plugins.list();
    const rows = rowsOf(ctx, s, installed, "s", undefined, await presentRoots(ctx, [s.list]));
    if (rows.length === 0) view.push({ type: "text", id: "empty", text: tr(ctx, "list.empty"), tone: "muted" });
    else
      view.push({
        type: "table",
        id: "items",
        columns: [
          { key: "name", label: tr(ctx, "col.name") },
          { key: "type", label: tr(ctx, "col.type") },
          { key: "version", label: tr(ctx, "col.version") },
          { key: "status", label: tr(ctx, "col.status") },
        ],
        rows: rows.map((r) => r.cells),
        rowKeys: rows.map((r) => r.key),
        selectParam: PICK,
      });
    view.push(...callsView(ctx, s));
    const w = withdrawnLines(ctx, s);
    if (w.length) view.push({ type: "text", id: "withdrawn", text: [`### ${tr(ctx, "withdrawn.title")}`, ...w].join("\n\n"), format: "markdown" });
  }
  return { view };
}

export async function subscriptionEvent(ctx, event) {
  const res = ctx.resource;
  const s = stateOf(res);
  if (event === "trust") {
    if (!s.pending) return { message: tr(ctx, "message.nothingToConfirm") };
    await ctx.host.resources.update(res.id, changesOf(trust(s)));
    return { message: tr(ctx, "message.confirmed") };
  }
  if (event === "get") {
    const key = ctx.params && typeof ctx.params[PICK] === "string" ? ctx.params[PICK] : "";
    if (!key) return { message: tr(ctx, "message.nothing") };
    return answer(await get(ctx, s, key.slice(key.indexOf("|") + 1)), PICK);
  }
  // Stage 6.5 §7.5: a call the register's strategy did not match (or past its date), taken anyway.
  if (event === "takeCall") {
    const r = await takeAnyway(ctx, s, String(ctx.row || ""));
    await ctx.host.resources.update(res.id, { "body.calls": r.calls });
    return { message: r.message };
  }
  throw new Error(`unknown event ${event}`);
}

/** Checks a subscription: the place (stage 3), then the calls its list brings (stage 6.5 §7.5). */
export async function checkSubscription(ctx, state, key) {
  const next = await check(ctx, state, key);
  if (!next.error && !next.pending && next.root && next.list) next.calls = await takeCalls(ctx, next);
  return next;
}

/** The "check" run: fetch, verify, bring the files, write what was found. */
export async function checkAction(ctx) {
  const res = ctx.resource;
  if (!res) return { output: { type: "text", text: tr(ctx, "error.noAddress") } };
  const next = await checkSubscription(ctx, stateOf(res), res.id);
  await ctx.host.resources.update(res.id, changesOf(next));
  const text = publisherLines(ctx, next).join("\n");
  return next.error ? { output: { type: "text", text }, failed: { message: text } } : { output: { type: "text", text } };
}
