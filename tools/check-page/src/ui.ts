/**
 * The page's DOM (design §8.3). Built with `createElement` and `textContent` only: nothing from a letter is ever read
 * as HTML (the Markdown of `kept` is shown as plain text, line breaks and table pipes kept).
 */
import type { CheckResult, Checked } from "./check";
import type { Target } from "./verify";
import { fill, LANGS, type Lang, type Words } from "./i18n";
import type { Seen } from "./seen";

export type LookupView = { status: "running" | "done" | "notFound" | "failed" } | { status: "rotated"; name: string; fingerprint: string };

export type Model =
  | { kind: "idle" }
  | { kind: "checking" }
  | { kind: "readError" }
  | {
      kind: "result";
      result: CheckResult;
      /** What this browser knew about the signer before (null when not ok). */
      seen: Seen | null;
      /** The check number in the address (`#XXXX-XXXX-XXXX`, from a QR code), normalised, if any. */
      qr: string | null;
      lookup: LookupView | null;
    };

export type Handlers = {
  onFile(file: File): void;
  onLang(lang: Lang): void;
  onForget(): void;
  onLookup(): void;
  onAuto(on: boolean): void;
  onAnother(): void;
};

export type Settings = { lang: Lang; registry: boolean; auto: boolean; forgotten: boolean };

type Child = Node | string | null | undefined | false;

/** An element with a class and children (strings become text nodes). */
export function el(tag: string, cls?: string, ...children: Child[]): HTMLElement {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  for (const c of children) {
    if (c === null || c === undefined || c === false) continue;
    e.append(typeof c === "string" ? document.createTextNode(c) : c);
  }
  return e;
}

function button(text: string, cls: string, onClick: () => void): HTMLElement {
  const b = el("button", cls, text) as HTMLButtonElement;
  b.type = "button";
  b.addEventListener("click", onClick);
  return b;
}

const compactCode = (c: string) => c.replace(/-/g, "");

function dateText(at: number, lang: Lang): string {
  try {
    return new Intl.DateTimeFormat(lang, { dateStyle: "long", timeStyle: "short" }).format(new Date(at));
  } catch {
    return new Date(at).toISOString();
  }
}

function dayText(at: number, lang: Lang): string {
  try {
    return new Intl.DateTimeFormat(lang, { dateStyle: "medium" }).format(new Date(at));
  } catch {
    return new Date(at).toISOString().slice(0, 10);
  }
}

function header(w: Words, s: Settings, h: Handlers): HTMLElement {
  const select = el("select", "od-lang") as HTMLSelectElement;
  select.setAttribute("aria-label", w.language);
  for (const l of LANGS) {
    const o = el("option", undefined, l.label) as HTMLOptionElement;
    o.value = l.id;
    o.selected = l.id === s.lang;
    select.append(o);
  }
  select.addEventListener("change", () => h.onLang(select.value as Lang));
  return el("header", "od-head", el("h1", undefined, w.title), el("label", "od-lang-label", w.language + " ", select));
}

function picker(w: Words, h: Handlers): HTMLElement {
  const input = el("input", "od-file") as HTMLInputElement;
  input.type = "file";
  input.accept = "application/pdf,.pdf";
  input.id = "od-file";
  input.addEventListener("change", () => {
    const f = input.files?.[0];
    if (f) h.onFile(f);
    input.value = "";
  });
  const label = el("label", "od-pick", w.pick);
  label.setAttribute("for", "od-file");
  return el("section", "od-picker", el("p", undefined, w.intro), el("p", "od-local", w.local), input, label, el("p", "od-drop", w.drop));
}

function failed(r: Extract<CheckResult, { ok: false }>, w: Words): HTMLElement {
  if (r.reason === "tooNew") {
    return el("section", "od-banner od-unknown", el("h2", undefined, w.tooNewTitle), el("p", undefined, w.tooNewText), details(r, w));
  }
  const sentence = w[`reason_${r.reason}` as keyof Words];
  return el("section", "od-banner od-bad", el("h2", undefined, w.badTitle), el("p", "od-reason", sentence), details(r, w));
}

function details(r: Extract<CheckResult, { ok: false }>, w: Words): HTMLElement {
  const why = r.why;
  const parts = [why.code, why.what && `what: ${why.what}`, why.alg && `alg: ${why.alg}`, why.format !== undefined && `format: ${why.format}`, why.detail].filter(Boolean);
  return el("details", "od-details", el("summary", undefined, w.details), el("p", undefined, `${w.reasonCode}: ${r.reason}`), el("p", "od-mono", parts.join(" · ")));
}

/** The things to mind under a holding signature (yellow), in order. */
function cautions(r: Checked, m: Extract<Model, { kind: "result" }>, w: Words): { text: string; strong: boolean }[] {
  const out: { text: string; strong: boolean }[] = [];
  if (m.qr !== null && m.qr !== compactCode(r.code)) out.push({ text: fill(w.qrMismatch, { want: groupCode(m.qr), got: r.code }), strong: true });
  if (m.seen?.kind === "otherFingerprint") out.push({ text: fill(w.seenOther, { name: r.name, fp: m.seen.others.join(" / ") }), strong: true });
  if (r.revokedLater) out.push({ text: w.revokedLater, strong: false });
  if (m.seen?.kind === "first") out.push({ text: w.seenFirst, strong: false });
  return out;
}

const groupCode = (c: string) => (c.match(/.{1,4}/g) ?? []).join("-");

function row(label: string, ...value: Child[]): HTMLElement {
  return el("div", "od-row", el("dt", undefined, label), el("dd", undefined, ...value));
}

function passed(r: Checked, m: Extract<Model, { kind: "result" }>, w: Words, s: Settings, h: Handlers): HTMLElement[] {
  const c = cautions(r, m, w);
  const banner = el("section", c.length ? "od-banner od-warn" : "od-banner od-good", el("h2", undefined, c.length ? w.okButTitle : w.okTitle));
  if (c.length) banner.append(el("ul", undefined, ...c.map((x) => el("li", x.strong ? "od-strong" : undefined, x.text))));
  if (m.qr !== null && m.qr === compactCode(r.code)) banner.append(el("p", undefined, fill(w.qrMatch, { code: r.code })));

  const who = el(
    "dl",
    "od-who",
    row(w.issuer, el("span", "od-name", r.name), " ", el("span", "od-hint", w.writtenByIssuer)),
    row(w.fingerprint, el("span", "od-mono od-fp", r.fingerprint)),
    r.member && row("", fill(w.signedByMember, { name: r.member.name })),
    r.member && row(w.memberFingerprint, el("span", "od-mono", r.member.fingerprint)),
    row(r.block ? w.signedAt : w.writtenAt, dateText(r.at, s.lang)),
    row(w.checkNumber, el("span", "od-mono", r.code)),
    r.subject && row(w.subject, r.subject),
    r.comment && row(w.comment, r.comment),
  );
  const seenLine = m.seen?.kind === "again" ? el("p", "od-seen", fill(w.seenAgain, { count: m.seen.count, date: dayText(m.seen.first, s.lang) })) : null;

  const content = el("section", "od-content", el("p", "od-compare", w.belowIsSigned));
  for (const k of r.kept) {
    const card = el("article", "od-page");
    if (k.name) card.append(el("h3", undefined, k.name));
    if (k.facts.length) card.append(el("dl", "od-facts", ...k.facts.map((f) => row(w[`fact_${f.key}` as keyof Words], f.value))));
    if (k.text) card.append(el("pre", "od-text", k.text));
    content.append(card);
  }
  if (r.kept.length === 0) {
    content.append(r.pages.length ? el("p", undefined, w.noKept, el("ul", undefined, ...r.pages.map((p) => el("li", undefined, p)))) : el("p", undefined, w.noPages));
  }
  // D822: what it refers to and does not carry, as the package describes it (only shown, never followed).
  if (r.elsewhere.length) {
    const item = (t: Target) => {
      if (!t.title) return fill(w.elsewhereName, { name: t.name });
      const book = t.publisherName ? fill(w.elsewhereBookBy, { title: t.title, publisher: t.publisherName }) : fill(w.elsewhereBook, { title: t.title });
      return fill(t.edition !== null ? w.elsewhereEdition : w.elsewhereIn, { name: t.name, book, edition: t.edition ?? 0 });
    };
    content.append(el("p", undefined, w.elsewhere, el("ul", undefined, ...r.elsewhere.map((t) => el("li", undefined, item(t))))));
  }

  const notes = el("section", "od-notes", el("p", "od-small", !r.block ? w.oldSignature : s.registry ? w.offlineNoteLookup : w.offlineNote));
  if (s.registry && r.block) {
    const l = m.lookup;
    if (!l || l.status !== "running") notes.append(button(w.lookup, "od-button", h.onLookup));
    notes.append(el("p", "od-small", w.lookupNote));
    const auto = el("input") as HTMLInputElement;
    auto.type = "checkbox";
    auto.checked = s.auto;
    auto.addEventListener("change", () => h.onAuto(auto.checked));
    notes.append(el("label", "od-small", auto, " " + w.lookupAuto));
    if (l) notes.append(el("p", "od-lookup", lookupText(l, w)));
  }
  return [banner, who, ...(seenLine ? [seenLine] : []), content, notes];
}

function lookupText(l: LookupView, w: Words): string {
  switch (l.status) {
    case "running":
      return w.lookupRunning;
    case "done":
      return w.lookupDone;
    case "notFound":
      return w.lookupNotFound;
    case "failed":
      return w.lookupFailed;
    case "rotated":
      return fill(w.lookupRotated, { name: l.name, fp: l.fingerprint });
  }
}

/** Builds the whole page into `root`. */
export function render(root: HTMLElement, m: Model, w: Words, s: Settings, h: Handlers): void {
  const main = el("main", "od-main", header(w, s, h));
  if (m.kind === "idle") main.append(picker(w, h));
  else if (m.kind === "checking") main.append(el("p", "od-checking", w.checking));
  else if (m.kind === "readError") main.append(el("section", "od-banner od-bad", el("p", undefined, w.readError)), picker(w, h));
  else {
    const r = m.result;
    const live = el("div", "od-result");
    live.setAttribute("role", "status");
    if (r.ok) live.append(...passed(r, m, w, s, h));
    else live.append(failed(r, w));
    if (m.lookup && !r.ok) live.append(el("p", "od-lookup", lookupText(m.lookup, w)));
    main.append(live, el("div", "od-again", button(w.another, "od-button od-primary", h.onAnother)));
  }
  const forget = el("div", "od-forget", el("p", "od-small", w.seenNote), s.forgotten ? el("p", "od-small", w.forgotten) : button(w.forget, "od-link", h.onForget));
  main.append(forget, el("footer", "od-foot", el("p", "od-small", w.footer)));
  root.replaceChildren(main);
  document.documentElement.lang = s.lang;
  document.title = w.title;
}
