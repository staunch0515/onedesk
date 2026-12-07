// Keeping (留存, stage 6 §7): a slip someone issued to you — an issue note, a receipt, a certificate — comes as a letter
// whose page is to be kept: it carries the issuer's stamp and what it is (`facts`, `text`; each page's role gives them
// through `onedesk.letter/1`'s `keep`). Here: making such a letter from a page (`onedesk.compose/1`), filing the page
// into a book of one's own (by hand or by the register's rules), saying it arrived (a receipt), and the links between
// a slip and the one that reverses it.

import { failed, IFACE, mailboxesOf, mailboxFor, say, str } from "./common.js";
import { withFiled } from "./voucher.js";
import { screenReceived, screenSettings, tidyUnmatched } from "./screen.js";

export const COMPOSE = "onedesk.compose/1";
export const KEEP = "keep";

/** Where a slip may be filed: a book, or a group of the user's. */
export const PLACES = ["org.onedesk.book:book", "core:group"];

const rows = (v) => (Array.isArray(v) ? v.filter((r) => r && typeof r === "object") : []);
const lower = (s) => str(s).toLowerCase();

/** What a page to keep is (`{ facts, text }`), from its role; null when it cannot say. */
export async function keepOf(ctx, page) {
  try {
    const r = await ctx.host.interfaces.call(IFACE, "keep", {}, { resource: page });
    const d = r && r.data;
    if (!d || typeof d !== "object") return null;
    const facts = {};
    for (const [k, v] of Object.entries(d.facts || {})) if (typeof v === "string" && v) facts[k] = v;
    return { facts, text: str(d.text) };
  } catch {
    return null;
  }
}

/** The facts of what a letter keeps, by page; `{}` when nothing. */
export function keptByPage(info) {
  const out = {};
  for (const k of rows(info && info.kept)) if (k.page) out[k.page] = k;
  return out;
}

/** A letter only to keep (nothing to answer): every task is `keep`, and there is one. */
export function onlyKeep(info) {
  const tasks = rows(info && info.tasks);
  return tasks.length > 0 && tasks.every((t) => t.task === KEEP);
}

/** “Issuer: valid” for a page whose stamps the letter carried; "" when none. */
export function issuerStamp(ctx, info, page) {
  const s = rows(info && info.stamps).find((x) => x.page === page);
  if (!s) return "";
  const st = rows(s.stamps);
  if (st.length === 0) return "";
  const bad = st.some((x) => x.verified !== "valid");
  const who = st[0].signedBy && st[0].signedBy.name ? st[0].signedBy.name : str(st[0].signer);
  return say(ctx, bad ? "keep.stampInvalid" : "keep.stampValid", { who, label: st.map((x) => str(x.label)).join(say(ctx, "list.sep")) });
}

/**
 * Reversals among slips kept (§7.7): a slip whose `facts.reverses` is another's `number` from the same issuer.
 * `slips`: `[{ id, facts }]` → `{ [id]: { reverses?: number, reversedBy?: number } }`.
 */
export function reversals(slips) {
  const out = {};
  for (const a of slips) {
    const r = a.facts && a.facts.reverses;
    if (!r) continue;
    for (const b of slips) {
      if (b === a || !b.facts || b.facts.number !== r || str(b.facts.issuer) !== str(a.facts.issuer)) continue;
      (out[a.id] = out[a.id] || {}).reverses = r;
      (out[b.id] = out[b.id] || {}).reversedBy = str(a.facts.number);
    }
  }
  return out;
}

/** `onedesk.compose/1` → `compose`: a letter to send with the page attached, in the first register of letters sent. */
export async function composeAction(ctx, input) {
  const i = input || {};
  const page = str(i.page);
  if (!page) return { output: { type: "none" }, failed: { message: say(ctx, "compose.noPage") } };
  // The caller names its page: another plugin's page is not ours to read.
  const target = str(i.name) ? null : await ctx.host.resources.get(page).catch(() => null);
  const name = str(i.name) || (target ? str(target.name) : "");
  const outboxes = await ctx.host.resources.list({ kind: "outbox" });
  const outbox = outboxes[0] || (await ctx.host.resources.create({ kind: "outbox", name: say(ctx, "kind.outbox.new") }));
  const to = str(i.to) ? [{ who: str(i.to) }] : [];
  const sent = await ctx.host.resources.create({
    kind: "sent",
    parent: outbox.id,
    name: name || say(ctx, "kind.sent.new"),
    body: { subject: name, comment: "", due: "", to, pages: [{ page, task: str(i.task) || KEEP }], receipt: true },
  });
  return { output: { type: "none" }, data: { sent: sent.id } };
}

/** “File into…” on a letter received: its pages go to the resource chosen (they stay read-only copies of it). */
export async function fileAction(ctx) {
  const res = ctx.resource;
  const info = await ctx.host.letters.info(res.id);
  if (!info || info.dir !== "in") return failed(ctx, "letter.notReceived");
  const b = res.body || {};
  const to = str(b.fileTo);
  if (!to) return failed(ctx, "keep.pickPlace");
  const { n, name } = await placeAll(ctx, info, to);
  const where = name || to;
  await ctx.host.resources.update(res.id, { "body.filedTo": where });
  return { output: { type: "text", text: say(ctx, "keep.filed", { n, where }) }, summary: { message: say(ctx, "keep.filed", { n, where }) } };
}

/** Every page of the letter into `to`; how many, and the place's name (it may be another plugin's, not ours to read). */
async function placeAll(ctx, info, to) {
  let n = 0;
  let name = "";
  for (const p of rows(info.pages)) {
    const r = await ctx.host.letters.place(p.id, to);
    if (r && r.name) name = str(r.name);
    n += 1;
  }
  return { n, name };
}

/** “Say it arrived” (§7.8, when the register asks first): a reply saying only that, back the way letters go. */
export async function receiptAction(ctx) {
  const res = ctx.resource;
  const info = await ctx.host.letters.info(res.id);
  if (!info || info.dir !== "in") return failed(ctx, "letter.notReceived");
  if ((res.body || {}).receiptAt) return failed(ctx, "receipt.already");
  const box = mailboxFor("", await mailboxesOf(ctx));
  if (!box) return failed(ctx, "receipt.noMailbox");
  await ctx.host.letters.write(res.id, { reply: { pages: [], response: { received: true } }, route: { post: box.id } });
  await ctx.host.resources.update(res.id, { "body.receiptAt": Date.now() });
  return { output: { type: "text", text: say(ctx, "receipt.sent", { name: str(box.name) }) }, summary: { message: say(ctx, "receipt.sent", { name: str(box.name) }) } };
}

/** Whether a rule of the register (`{ from, issuer, subject, to }`, empty = any) takes this letter. */
export function ruleMatches(rule, info, fromContact) {
  if (!rule || !rule.to) return false;
  if (rule.from && rule.from !== fromContact) return false;
  if (str(rule.subject) && !lower(info.subject).includes(lower(rule.subject))) return false;
  if (str(rule.issuer)) {
    const issuers = rows(info.kept).map((k) => lower(k.facts && k.facts.issuer));
    if (!issuers.some((x) => x.includes(lower(rule.issuer)))) return false;
  }
  return true;
}

/**
 * `letter.received` (§7.4, §7.8): the register's rules file the pages (first rule that matches); a receipt goes back
 * by itself when the sender asked and the register says so (through a mailbox only: no files, no dialogs here).
 */
export async function onReceived(ctx, e) {
  const letter = e && e.letter;
  if (!letter) return;
  const info = await withFiled(ctx, await ctx.host.letters.info(letter));
  if (!info || info.dir !== "in") return;
  const inbox = e.parent ? await ctx.host.resources.get(e.parent).catch(() => null) : null;
  const ib = (inbox && inbox.body) || {};
  // Stage 6.5 §8.1: a push through a mailbox is screened first; one that does not match waits below, unnumbered.
  const changes = await screenReceived(ctx, info, inbox);
  if (inbox) await tidyUnmatched(ctx, inbox).catch(() => {});
  if (changes["body.unmatched"]) {
    await ctx.host.resources.update(letter, changes);
    return;
  }
  if (onlyKeep(info) || rows(info.kept).length > 0) {
    let fromContact = "";
    const fp = info.from && info.from.fingerprint;
    if (fp) {
      const c = (await ctx.host.letters.contacts()).find((x) => x.fingerprint === fp);
      if (c) fromContact = c.id;
    }
    const rule = rows(ib.rules).find((r) => ruleMatches(r, info, fromContact));
    if (rule) {
      try {
        const { name } = await placeAll(ctx, info, rule.to);
        changes["body.filedTo"] = name || str(rule.to);
        changes["body.filedBy"] = "rule";
      } catch {
        // The place is gone: the letter page offers filing by hand.
      }
    }
  }
  if (info.receipt && (ib.receipt || "auto") === "auto") {
    const box = mailboxFor("", await mailboxesOf(ctx));
    if (box) {
      try {
        await ctx.host.letters.write(letter, { reply: { pages: [], response: { received: true } }, route: { post: box.id } });
        changes["body.receiptAt"] = Date.now();
      } catch {
        // Not now (no card of the sender's, say): the letter page offers it.
      }
    }
  }
  if (Object.keys(changes).length) await ctx.host.resources.update(letter, changes);
}

/** The register's settings (§7.4, §7.8): whether to say a slip arrived, and the rules filing what comes. */
export function inboxSettings(ctx) {
  return {
    type: "form",
    id: "settings",
    layout: "stack",
    fields: [
      {
        name: "receipt",
        label: say(ctx, "field.receiptMode"),
        kind: "enum",
        bind: "body.receipt",
        options: ["auto", "ask", "off"].map((v) => ({ value: v, label: say(ctx, `receipt.${v}`) })),
      },
      {
        name: "rules",
        label: say(ctx, "field.rules"),
        kind: "rows",
        bind: "body.rules",
        columns: [
          { name: "from", label: say(ctx, "col.ruleFrom"), kind: "ref", kinds: ["core:contact"] },
          { name: "issuer", label: say(ctx, "col.ruleIssuer"), kind: "text" },
          { name: "subject", label: say(ctx, "col.ruleSubject"), kind: "text" },
          { name: "to", label: say(ctx, "col.ruleTo"), kind: "ref", kinds: PLACES },
        ],
      },
      ...screenSettings(ctx),
    ],
  };
}

/** For a letter to keep: each slip's facts and its readable text (the issuer's plugin need not be here, 原-33). */
export function keptView(ctx, info, linked) {
  const kept = rows(info.kept);
  if (kept.length === 0) return [];
  const view = [{ type: "text", id: "keptTitle", text: `**${say(ctx, "keep.title")}**`, format: "markdown" }];
  kept.forEach((k, i) => {
    const f = k.facts || {};
    const lines = [];
    const stamp = issuerStamp(ctx, info, k.page);
    if (stamp) lines.push(stamp);
    const facts = ["issuer", "number", "date", "amount"].filter((x) => f[x]).map((x) => `${say(ctx, `col.${x}`)}: ${x === "amount" && f.currency ? `${f.amount} ${f.currency}` : f[x]}`);
    if (facts.length) lines.push(facts.join(say(ctx, "sent.sep")));
    const l = linked[k.page] || {};
    if (l.reverses) lines.push(say(ctx, "keep.reverses", { number: l.reverses }));
    if (l.reversedBy) lines.push(say(ctx, "keep.reversedBy", { number: l.reversedBy }));
    view.push({ type: "text", id: `kept${i}`, text: lines.join("\n\n"), format: "markdown" });
    if (str(k.text)) view.push({ type: "text", id: `keptText${i}`, text: str(k.text), format: "markdown" });
  });
  return view;
}
