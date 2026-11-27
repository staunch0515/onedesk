// The way a program book's tests are written (docs/redesign/book.md §37.3): `test`, `expect`, `load` and `fakeHost`. It is
// one of the files given to the kernel's empty sandbox (K21) with the book's files and the test pages; the kernel knows
// no test framework. Kept as text: it runs there, not here. (No backquotes inside.)

export const HARNESS = String.raw`"use strict";
const tests = [];
let page = 0;
let modules = {};
let jsons = {};

export function __page(n) {
  page = n;
}

function show(v) {
  if (v === undefined) return "undefined";
  if (typeof v === "function") return "function";
  if (typeof v === "number" && !Number.isFinite(v)) return String(v);
  try {
    const s = JSON.stringify(v);
    return s === undefined ? String(v) : s;
  } catch (e) {
    return String(v);
  }
}

function equal(a, b) {
  if (Object.is(a, b)) return true;
  if (typeof a !== "object" || typeof b !== "object" || a === null || b === null) return false;
  if (Array.isArray(a) !== Array.isArray(b)) return false;
  const ka = Object.keys(a).filter((k) => a[k] !== undefined);
  const kb = Object.keys(b).filter((k) => b[k] !== undefined);
  if (ka.length !== kb.length) return false;
  return ka.every((k) => Object.prototype.hasOwnProperty.call(b, k) && equal(a[k], b[k]));
}

class Failure extends Error {
  constructor(message, expected, actual) {
    super(message);
    this.expected = expected;
    this.actual = actual;
  }
}

function expect(actual) {
  const make = (not) => {
    const check = (pass, name, expected, shown) => {
      if (pass === not) {
        const want = shown === undefined ? show(expected) : shown;
        throw new Failure("expect(" + show(actual) + ")" + (not ? ".not" : "") + "." + name + "(" + (expected === undefined ? "" : show(expected)) + ")", (not ? "not " : "") + want, show(actual));
      }
    };
    return {
      toBe: (e) => check(Object.is(actual, e), "toBe", e),
      toEqual: (e) => check(equal(actual, e), "toEqual", e),
      toContain: (e) => check((typeof actual === "string" || Array.isArray(actual)) && actual.indexOf(e) >= 0, "toContain", e),
      toBeTruthy: () => check(!!actual, "toBeTruthy", undefined, "truthy"),
      toThrow: (e) => {
        let threw = false;
        let message = "";
        try {
          actual();
        } catch (x) {
          threw = true;
          message = String((x && x.message) || x);
        }
        const pass = threw && (e === undefined || message.indexOf(String(e)) >= 0);
        if (pass === not) throw new Failure("expect(…)" + (not ? ".not" : "") + ".toThrow(" + (e === undefined ? "" : show(e)) + ")", (not ? "no error" : e === undefined ? "an error" : "an error with " + show(e)), threw ? "error " + show(message) : "no error");
      },
    };
  };
  const o = make(false);
  o.not = make(true);
  return o;
}

function test(name, fn) {
  tests.push({ page, name: String(name), fn });
}

function load(path) {
  if (Object.prototype.hasOwnProperty.call(modules, path)) return modules[path];
  if (Object.prototype.hasOwnProperty.call(jsons, path)) return JSON.parse(JSON.stringify(jsons[path]));
  throw new Error("load: no file " + path + " in this book");
}

const clone = (v) => (v === undefined ? undefined : JSON.parse(JSON.stringify(v)));

// The same names and shapes as the real ctx.host (docs/plugins/spec.md §7.2) for what works in memory; what reaches
// outside (network, files, programs, other plugins, running other resources) is refused.
function fakeHost(seed) {
  const s = seed || {};
  const res = new Map();
  let n = 0;
  let rev = 0;
  const put = (r) => {
    const parentId = r.parentId === undefined ? (r.parent === undefined ? null : r.parent) : r.parentId;
    const row = { id: r.id, kind: r.kind || "", name: r.name || "", description: r.description || "", tags: clone(r.tags || []), parentId, body: clone(r.body || {}), rev: ++rev };
    res.set(row.id, row);
    return row;
  };
  for (const r of s.resources || []) put(r);
  const storage = Object.assign({}, clone(s.storage || {}));
  const params = Object.assign({}, s.params || {});
  const config = Object.assign({}, s.config || {});
  const settings = Object.assign({}, s.settings || {});
  const no = (what) => async () => {
    throw new Error("fakeHost: " + what + " is not available in tests");
  };
  const notFound = () => {
    const e = new Error("notFound");
    e.code = "notFound";
    return e;
  };
  const kindIs = (r, k) => !k || r.kind === k || r.kind.endsWith(":" + k);
  const info = (r) => ({ id: r.id, name: r.name, kind: r.kind, parent: r.parentId, tags: clone(r.tags), deleted: false });
  const below = (id, depth, out) => {
    for (const r of res.values()) {
      if (r.parentId === id) {
        out.push({ id: r.id, name: r.name, kind: r.kind, icon: "", depth, parent: id, rev: r.rev });
        below(r.id, depth + 1, out);
      }
    }
    return out;
  };
  const found = (bag, name) => (Object.prototype.hasOwnProperty.call(bag, name) ? { found: true, value: String(bag[name]), sourceName: "test" } : { found: false, value: "", sourceName: "" });
  return {
    resources: {
      get: async (id) => (res.has(id) ? clone(res.get(id)) : null),
      list: async (o) => [...res.values()].filter((r) => kindIs(r, o && o.kind) && (!o || o.parent === undefined || r.parentId === o.parent)).map(clone),
      tree: async (id) => ({ nodes: below(id, 1, []), next: null }),
      create: async (o) => {
        const id = (o && o.id) || "r" + ++n;
        return clone(put({ id, kind: o && o.kind, name: o && o.name, description: o && o.description, tags: o && o.tags, parent: (o && o.parent) || null, body: o && o.body }));
      },
      update: async (id, changes) => {
        const r = res.get(id);
        if (!r) throw notFound();
        for (const k of Object.keys(changes || {})) {
          if (k.indexOf("body.") === 0) r.body[k.slice(5)] = clone(changes[k]);
          else if (k === "name" || k === "description") r[k] = String(changes[k]);
          else if (k === "tags") r.tags = clone(changes[k]);
        }
        r.rev = ++rev;
        return { rev: r.rev };
      },
      move: async (id, to) => {
        const r = res.get(id);
        if (!r) throw notFound();
        if (to && to.before !== undefined) {
          const b = res.get(to.before);
          if (!b) throw notFound();
          r.parentId = b.parentId;
        } else r.parentId = to && to.parent !== undefined ? to.parent : null;
        return null;
      },
      remove: async (id) => {
        if (!res.delete(id)) throw notFound();
        return null;
      },
      search: async (o) => {
        const q = (o && (o.query || o.text)) || "";
        const kinds = o && o.kinds;
        const ids = o && o.ids;
        const hits = [...res.values()].filter((r) => (!ids || ids.indexOf(r.id) >= 0) && (!kinds || kinds.some((k) => kindIs(r, k))) && (!q || r.name.indexOf(q) >= 0));
        if (o && o.query) return hits.map((r) => ({ id: r.id, kind: r.kind, name: r.name, snippet: "", score: 1 }));
        return { items: hits.map(info), total: hits.length };
      },
      refs: async () => [],
      kinds: async () => [],
      embed: no("resources.embed"),
    },
    storage: {
      get: async (k) => (Object.prototype.hasOwnProperty.call(storage, k) ? clone(storage[k]) : null),
      set: async (k, v) => {
        if (v === null || v === undefined) delete storage[k];
        else storage[k] = clone(v);
        return null;
      },
      remove: async (k) => {
        delete storage[k];
        return null;
      },
      keys: async () => Object.keys(storage),
      readFrom: no("storage.readFrom"),
    },
    params: { get: async (name) => found(params, name), config: async (name) => found(config, name) },
    settings: { get: async (name) => (Object.prototype.hasOwnProperty.call(settings, name) ? String(settings[name]) : "") },
    ui: { open: async () => null, notify: async () => null, copy: async () => null },
    network: { request: no("network") },
    files: { roots: async () => [], list: no("files"), stat: no("files"), readText: no("files"), writeText: no("files") },
    process: { ready: async () => ({ ready: false, reason: "test" }), run: no("process") },
    transfer: { download: no("transfer"), upload: no("transfer"), capture: no("transfer") },
    secrets: { get: no("secrets") },
    interfaces: { list: async () => [], call: no("interfaces") },
    actions: { call: no("actions") },
    runs: { call: no("runs"), partial: async () => null },
    // What the tests can look at afterwards.
    all: () => [...res.values()].map(clone),
  };
}

globalThis.test = test;
globalThis.expect = expect;
globalThis.load = load;
globalThis.fakeHost = fakeHost;

/** Where an error came from: the first frame in a file of the book (not this one, not the entry). */
function where(e) {
  const stack = String((e && e.stack) || "");
  const re = /([A-Za-z0-9_.\/-]+\.js):(\d+)/g;
  for (let m = re.exec(stack); m; m = re.exec(stack)) {
    if (!/(^|\/)__(harness|entry)\.js$/.test(m[1])) return { file: m[1], line: Number(m[2]) };
  }
  return {};
}

export async function __run(mods, json) {
  modules = mods;
  jsons = json;
  const out = [];
  for (const t of tests) {
    const started = Date.now();
    try {
      await t.fn();
      out.push({ page: t.page, name: t.name, ok: true, ms: Date.now() - started });
    } catch (e) {
      const r = { page: t.page, name: t.name, ok: false, ms: Date.now() - started, message: String((e && e.message) || e) };
      if (e instanceof Failure) {
        r.expected = e.expected;
        r.actual = e.actual;
      }
      Object.assign(r, where(e));
      out.push(r);
    }
  }
  return { tests: out };
}
`;
