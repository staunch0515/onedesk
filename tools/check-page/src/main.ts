/**
 * The check page (design §8): pick or drop a PDF, read it in memory with `FileReader`, run C1–C4 and show the result.
 * Nothing is uploaded. The only network use is the optional registry lookup (C5), and only when a registry is set
 * and the person asks for it (or switched on “always”).
 */
import { check, knownFrom, lookupCard, REGISTRY, type CheckResult, type Lookup } from "./check";
import { normalizeCode } from "./crypto";
import { pickLang, WORDS, type Lang } from "./i18n";
import { forget, load, lookup as seenLookup, remember, save, type Store } from "./seen";
import { render, type Handlers, type LookupView, type Model, type Settings } from "./ui";

const LANG_KEY = "onedesk-check-lang";
const AUTO_KEY = "onedesk-check-auto";

function storage(): Store | null {
  try {
    return window.localStorage;
  } catch {
    return null;
  }
}

function readFile(file: File): Promise<Uint8Array> {
  return new Promise((resolve, reject) => {
    const r = new FileReader();
    r.onload = () => resolve(new Uint8Array(r.result as ArrayBuffer));
    r.onerror = () => reject(r.error ?? new Error("read"));
    r.readAsArrayBuffer(file);
  });
}

/** `#XXXX-XXXX-XXXX` in the address (design §8.4), as 12 canonical characters; null when there is none. */
function codeInAddress(): string | null {
  const h = decodeURIComponent(window.location.hash.replace(/^#/, ""));
  const c = normalizeCode(h);
  return c !== null && c.length === 12 ? c : null;
}

function start(root: HTMLElement): void {
  const store = storage();
  const savedLang = store?.getItem(LANG_KEY);
  const settings: Settings = {
    lang: savedLang && savedLang in WORDS ? (savedLang as Lang) : pickLang(navigator.languages?.length ? navigator.languages : [navigator.language]),
    registry: REGISTRY !== "",
    auto: store?.getItem(AUTO_KEY) === "1",
    forgotten: false,
  };
  let model: Model = { kind: "idle" };
  let pdf: Uint8Array | null = null;
  let run = 0;

  const show = () => render(root, model, WORDS[settings.lang], settings, handlers);

  async function onFile(file: File) {
    const mine = ++run;
    model = { kind: "checking" };
    settings.forgotten = false;
    show();
    let bytes: Uint8Array;
    try {
      bytes = await readFile(file);
    } catch {
      if (mine === run) {
        model = { kind: "readError" };
        show();
      }
      return;
    }
    const result = await check(bytes).catch((): CheckResult => ({ ok: false, reason: "badPackage", why: { code: "badPackage" } }));
    if (mine !== run) return;
    pdf = bytes;
    let seen = null;
    if (result.ok) {
      const records = load(store);
      seen = seenLookup(records, result.name, result.fingerprint);
      save(store, remember(records, result.name, result.fingerprint, Date.now()));
    }
    model = { kind: "result", result, seen, qr: codeInAddress(), lookup: null };
    show();
    if (result.ok && result.block && settings.registry && settings.auto) void onLookup();
  }

  async function onLookup() {
    if (model.kind !== "result" || !model.result.ok || !pdf) return;
    const mine = run;
    const first = model.result;
    model = { ...model, lookup: { status: "running" } };
    show();
    const found: Lookup[] = [];
    for (const root of first.roots) found.push(await lookupCard(REGISTRY, root, (u, i) => fetch(u, i)));
    if (mine !== run || model.kind !== "result") return;
    const main = found[0]!;
    let view: LookupView;
    if (main.status === "rotated") view = { status: "rotated", name: main.person.name, fingerprint: main.person.root };
    else if (main.status === "found") view = { status: "done" };
    else view = { status: main.status };
    const again = found.some((l) => l.status === "found") ? await check(pdf, knownFrom(found)) : model.result;
    if (mine !== run || model.kind !== "result") return;
    model = { ...model, result: again, lookup: view };
    show();
  }

  const handlers: Handlers = {
    onFile: (f) => void onFile(f),
    onLang: (l) => {
      settings.lang = l;
      try {
        store?.setItem(LANG_KEY, l);
      } catch {
        // not allowed
      }
      show();
    },
    onForget: () => {
      forget(store);
      settings.forgotten = true;
      show();
    },
    onLookup: () => void onLookup(),
    onAuto: (on) => {
      settings.auto = on;
      try {
        if (on) store?.setItem(AUTO_KEY, "1");
        else store?.removeItem(AUTO_KEY);
      } catch {
        // not allowed
      }
      show();
    },
    onAnother: () => {
      run++;
      pdf = null;
      model = { kind: "idle" };
      show();
    },
  };

  // Drop a PDF anywhere on the page.
  document.addEventListener("dragover", (e) => {
    e.preventDefault();
    if (e.dataTransfer) e.dataTransfer.dropEffect = "copy";
  });
  document.addEventListener("drop", (e) => {
    e.preventDefault();
    const f = e.dataTransfer?.files?.[0];
    if (f) void onFile(f);
  });
  show();
}

const root = document.getElementById("app");
if (root) start(root);
