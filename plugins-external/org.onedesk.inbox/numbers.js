// The registers as books' registers (书-29, stage 6 §7.5, D588): 收文簿 and 发文簿 play the role "register" in a book
// (interface `onedesk.book/1`), letters received and sent are its pages. A register numbers its letters as a clerk
// does in the real register: by year, in the order they came in or went out — 收文号 / 发文号 `2026-0012`. As with the
// book's chapter numbers (书-6) the number is not written into the letter: the register works it out from what it
// holds now, so a letter moved in from another register, or taken back from the recycle bin, gets its place.

/** What this plugin's kinds are in a book. Vouchers and routing slips are left out: filed into a book they read as body. */
export const ROLES = {
  kinds: [
    { kind: "inbox", role: "register", part: "back", single: false, container: false, numbering: "none" },
    { kind: "outbox", role: "register", part: "back", single: false, container: false, numbering: "none" },
    { kind: "letter", role: "letter", part: "none", single: false, container: false, numbering: "none" },
    { kind: "sent", role: "letter", part: "none", single: false, container: false, numbering: "none" },
  ],
};

/** The register's own kind of letter: received ones in 收文簿, sent ones in 发文簿. */
const HOLDS = { inbox: "letter", outbox: "sent" };

const short = (kind) => String(kind || "").split(":").pop();

/**
 * Numbers by year in time order: `[{ id, at }]` → Map id → "YYYY-NNNN". Ties go by id, so the same letters always get
 * the same numbers. Items without a time (a letter not yet sent) get none.
 */
export function yearNumbers(items) {
  const dated = items.filter((x) => Number.isFinite(Number(x.at)) && Number(x.at) > 0);
  dated.sort((a, b) => Number(a.at) - Number(b.at) || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0));
  const count = new Map();
  const out = new Map();
  for (const x of dated) {
    const year = new Date(Number(x.at)).getFullYear();
    const n = (count.get(year) || 0) + 1;
    count.set(year, n);
    out.set(x.id, `${year}-${String(n).padStart(4, "0")}`);
  }
  return out;
}

/** When a letter counts: received when it came into the register; sent when it went out (a draft has no number). */
function when(r) {
  return short(r.kind) === "sent" ? (r.body && r.body.sentAt) || 0 : r.createdAt || 0;
}

/** The register's letters and their numbers: `{ letters, numbers }` (letters in number order, the unnumbered last). */
export async function registerNumbers(ctx, register) {
  const kind = HOLDS[short(register && register.kind)];
  if (!kind) return { letters: [], numbers: new Map() };
  const letters = (await ctx.host.resources.list({ kind, parent: register.id })) || [];
  const numbers = yearNumbers(letters.map((r) => ({ id: r.id, at: when(r) })));
  const order = (r) => numbers.get(r.id) || "~";
  letters.sort((a, b) => (order(a) < order(b) ? -1 : order(a) > order(b) ? 1 : 0));
  return { letters, numbers };
}

/** A letter's own number, worked out by the register that holds it ("" when it is in none, or not sent yet). */
export async function numberOf(ctx, letter) {
  if (!letter || !letter.parentId) return "";
  try {
    const register = await ctx.host.resources.get(letter.parentId);
    return (await registerNumbers(ctx, register)).numbers.get(letter.id) || "";
  } catch {
    return "";
  }
}
