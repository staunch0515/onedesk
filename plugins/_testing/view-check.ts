/** Test helper (not a plugin): mirrors the kernel's strict ViewNode validation. */
import type { ViewNode } from "../../src/workbench/protocol/generated";

const FIELD_KEYS = new Set(["name", "label", "kind", "bind", "param", "options", "presets", "fill", "language", "hint", "placeholder", "envValue", "envSource", "readOnly", "required", "maxLength", "kinds", "assist", "columns", "ephemeral", "value"]);
// D487 §27 (K15): a column of a `rows` field.
const COLUMN_KEYS = new Set(["name", "label", "kind", "options", "kinds", "readOnly"]);
const COLUMN_KINDS = new Set(["text", "number", "date", "enum", "ref", "boolean"]);
// D462: `assist` holds only these (FieldAssist in crates/protocol).
const ASSIST_KEYS = new Set(["off", "hint", "format"]);
const KINDS = new Set(["text", "longtext", "code", "number", "boolean", "date", "datetime", "enum", "secret", "time", "ref", "multi", "attachment", "rows"]);
const NODE_KEYS: Record<string, string[]> = {
  form: ["type", "id", "layout", "label", "fields"],
  text: ["type", "id", "text", "mono", "language", "tone", "format", "lineTones", "appearance", "refLabels"],
  table: ["type", "id", "columns", "rows", "rowTargets", "rowKeys", "rowActions", "selectParam", "queryParam", "paging", "sortable", "sorts", "filterable", "filters"],
  link: ["type", "id", "label", "target"],
  // D484 §16
  image: ["type", "id", "blob", "alt", "width"],
  // D479
  conversation: ["type", "id", "turns", "input", "targetTab"],
  // D487 §13
  sequence: ["type", "id", "items", "toc", "mode", "start", "positionEvent", "selectParam"],
  // D487 §23 (K4)
  flow: ["type", "id", "text", "fields"],
};
const SEQUENCE_ITEM_KEYS = new Set(["key", "title", "level", "resource", "args", "book", "marks", "pageBreak"]);
/** D553: a mark on an item's words. */
const MARK_KEYS = new Set(["id", "exact", "prefix", "suffix", "start", "end", "type", "color"]);
const TURN_KEYS = new Set(["role", "text", "caption", "actions", "steps"]);
const INPUT_KEYS = new Set(["name", "send", "placeholder"]);

const isLabel = (l: unknown) =>
  typeof l === "string" || (typeof l === "object" && l !== null && Object.values(l).every((v) => typeof v === "string"));

/** Returns a list of problems; empty = valid. */
export function checkView(view: unknown): string[] {
  const errs: string[] = [];
  if (!Array.isArray(view)) return ["view is not an array"];
  for (const n of view as Record<string, unknown>[]) {
    const keys = NODE_KEYS[String(n.type)];
    if (!keys) {
      errs.push(`unknown node type ${String(n.type)}`);
      continue;
    }
    for (const k of Object.keys(n)) if (!keys.includes(k)) errs.push(`unknown node field ${k}`);
    if (typeof n.id !== "string") errs.push("node without id");
    // D487 §23 (K4): each field once in the text, at `{{field:<name>}}`.
    if (n.type === "flow") {
      if (typeof n.text !== "string" || !Array.isArray(n.fields)) errs.push("flow needs text and fields");
      for (const f of (n.fields as Record<string, unknown>[]) ?? []) if (String(n.text).split(`{{field:${String(f.name)}}}`).length !== 2) errs.push(`flow field ${String(f.name)} not once in the text`);
    }
    if (n.type === "form" || n.type === "flow") {
      if (n.type === "form" && n.layout !== "strip" && n.layout !== "stack") errs.push("bad layout");
      for (const f of (n.fields as Record<string, unknown>[]) ?? []) {
        for (const k of Object.keys(f)) if (!FIELD_KEYS.has(k)) errs.push(`unknown field key ${k}`);
        if (f.assist !== undefined) {
          if (typeof f.assist !== "object" || f.assist === null || Array.isArray(f.assist)) errs.push("assist must be an object");
          else for (const k of Object.keys(f.assist)) if (!ASSIST_KEYS.has(k)) errs.push(`unknown assist key ${k}`);
        }
        if (!KINDS.has(String(f.kind))) errs.push(`bad field kind ${String(f.kind)}`);
        const cols = f.columns as Record<string, unknown>[] | undefined;
        if (f.kind === "rows" && (!Array.isArray(cols) || cols.length === 0 || cols.length > 20)) errs.push("a rows field needs 1 to 20 columns");
        if (f.kind !== "rows" && cols !== undefined) errs.push("columns only on a rows field");
        for (const c of cols ?? []) {
          for (const k of Object.keys(c)) if (!COLUMN_KEYS.has(k)) errs.push(`unknown column key ${k}`);
          if (!COLUMN_KINDS.has(String(c.kind))) errs.push(`bad column kind ${String(c.kind)}`);
        }
        if (typeof f.name !== "string" || !isLabel(f.label)) errs.push("field needs name and label");
      }
    }
    if (n.type === "conversation") {
      if (!Array.isArray(n.turns)) errs.push("conversation needs turns");
      for (const turn of (n.turns as Record<string, unknown>[]) ?? []) {
        for (const k of Object.keys(turn)) if (!TURN_KEYS.has(k)) errs.push(`unknown turn key ${k}`);
        if (turn.role !== "user" && turn.role !== "assistant") errs.push("bad turn role");
        if (typeof turn.text !== "string") errs.push("turn needs text");
        if (turn.actions !== undefined && (!Array.isArray(turn.actions) || turn.actions.length > 4)) errs.push("bad turn actions");
      }
      const input = n.input as Record<string, unknown> | undefined;
      if (input !== undefined) {
        for (const k of Object.keys(input)) if (!INPUT_KEYS.has(k)) errs.push(`unknown input key ${k}`);
        if (typeof input.name !== "string" || !input.name || String(input.name).startsWith("view.") || typeof input.send !== "string" || !input.send) errs.push("bad conversation input");
      }
    }
    if (n.type === "sequence") {
      if (!Array.isArray(n.items)) errs.push("sequence needs items");
      const keys = new Set<string>();
      for (const it of (n.items as Record<string, unknown>[]) ?? []) {
        for (const k of Object.keys(it)) if (!SEQUENCE_ITEM_KEYS.has(k)) errs.push(`unknown sequence item key ${k}`);
        if (typeof it.key !== "string" || !it.key || keys.has(it.key)) errs.push("sequence item needs a key of its own");
        keys.add(String(it.key));
        if (typeof it.title !== "string") errs.push("sequence item needs a title");
        if (!Number.isInteger(it.level) || (it.level as number) < 1 || (it.level as number) > 9) errs.push("sequence item level must be 1 to 9");
        if (it.marks !== undefined) {
          const marks = it.marks as Record<string, unknown>[];
          if (!Array.isArray(marks) || marks.length > 2000) errs.push("sequence item marks: an array of at most 2000");
          for (const m of Array.isArray(marks) ? marks : []) {
            for (const k of Object.keys(m)) if (!MARK_KEYS.has(k)) errs.push(`unknown mark key ${k}`);
            if (typeof m.id !== "string" || !m.id || typeof m.exact !== "string" || !m.exact) errs.push("a mark needs an id and words");
            if (m.type !== "highlight" && m.type !== "comment") errs.push("mark type must be highlight or comment");
            if (m.color !== undefined && !["yellow", "green", "blue", "pink"].includes(m.color as string)) errs.push("bad mark color");
            if (typeof m.start === "number" && typeof m.end === "number" && m.start >= m.end) errs.push("mark start must be before end");
          }
        }
      }
      if (n.selectParam !== undefined && (typeof n.selectParam !== "string" || !n.selectParam.startsWith("view.") || n.selectParam.length <= 5)) errs.push("selectParam must be view.<name>");
      if (n.mode !== undefined && n.mode !== "scroll" && n.mode !== "pages") errs.push("bad sequence mode");
    }
    // The kernel takes a column's label as plain text (translate it first).
    if (n.type === "table") for (const c of (n.columns as Record<string, unknown>[]) ?? []) if (typeof c.label !== "string") errs.push("table column label must be a string");
    if (n.type === "text" && typeof n.text !== "string") errs.push("text node needs a string");
    if (n.type === "text" && n.format !== undefined && !["plain", "markdown"].includes(String(n.format))) errs.push("bad format");
    if (n.type === "text" && n.tone !== undefined && !["default", "muted", "danger"].includes(String(n.tone))) errs.push("bad tone");
    if (n.type === "text" && n.appearance !== undefined && !["plain", "terminal"].includes(String(n.appearance))) errs.push("bad appearance");
    if (n.type === "text" && n.lineTones !== undefined && (!Array.isArray(n.lineTones) || n.lineTones.some((t) => t !== null && !["default", "muted", "success", "warning", "danger", "stderr"].includes(String(t))))) errs.push("bad lineTones");
  }
  return errs;
}

export function asViewNodes(view: unknown): ViewNode[] {
  const errs = checkView(view);
  if (errs.length) throw new Error(errs.join("; "));
  return view as ViewNode[];
}

/** A host error as the sandbox throws it: an Error with `code` and `params`. */
export function hostError(code: string, params: Record<string, string> = {}): Error {
  return Object.assign(new Error(code), { code, params });
}

/** Records what the plugin registers with `activate(host)`. */
export function registry(plugin: { activate(host: unknown): void }) {
  const pages: Record<string, any> = {};
  const trees: Record<string, any> = {};
  const commands: Record<string, any> = {};
  const actions: Record<string, any> = {};
  const kinds: Record<string, any> = {};
  const events: Record<string, any> = {};
  plugin.activate({
    events: { on: (name: string, h: unknown) => (events[name] = h) },
    kinds: { handle: (id: string, h: unknown) => (kinds[id] = h) },
    actions: { handle: (id: string, h: unknown) => (actions[id] = h) },
    pages: { handle: (id: string, h: unknown) => (pages[id] = h) },
    trees: { handle: (id: string, h: unknown) => (trees[id] = h) },
    commands: { handle: (id: string, h: unknown) => (commands[id] = h) },
  });
  return { pages, trees, commands, actions, kinds, events };
}

/** `ctx.t`: returns a localized Label like the kernel does. */
export const t = (key: string) => ({ "en-US": key, "zh-CN": `zh:${key}` });

/** Fails when `obj` has a key outside `allowed` (the kernel validates plugin returns with deny_unknown_fields). */
export function onlyKeys(obj: Record<string, unknown>, allowed: string[]): string[] {
  return Object.keys(obj).filter((k) => !allowed.includes(k)).map((k) => `unexpected key ${k}`);
}

/** Mirrors `RenderOut` / `PluginCrumb` / `SaveOut` / tree page validation in crates/kernel. */
export const RENDER_KEYS = ["view", "values", "basis", "title", "icon", "breadcrumb", "readOnly", "actions"];
export const CRUMB_KEYS = ["label", "key"];
export const SAVE_KEYS = ["basis"];
export const TREE_PAGE_KEYS = ["nodes", "next"];
export const TREE_NODE_KEYS = ["key", "label", "icon", "expandable", "target", "badge", "menu", "draggable", "accepts", "external"];

/** Mirrors the action result validation in crates/kernel (round 3): output is a RunOutput without `truncated`. */
export const ACTION_RESULT_KEYS = ["output", "summary", "data", "ephemeral"]; // round 18 (D441): `data` goes to a caller of interfaces.call, a run ignores it
export const SUMMARY_KEYS = ["rows", "message"];
export const OUTPUT_KEYS: Record<string, string[]> = { table: ["type", "columns", "rows", "total", "file", "header", "appearance", "toneColumn", "lineColumn"], text: ["type", "text", "format", "file", "lineTones", "appearance"], link: ["type", "label", "target", "params"], file: ["type", "file", "name", "mediaType"], none: ["type"] };
export const EVENT_RESULT_KEYS = ["changes", "params", "message"];

export function checkActionResult(res: Record<string, any>): string[] {
  const errs = onlyKeys(res, ACTION_RESULT_KEYS);
  const out = res.output ?? {};
  const keys = OUTPUT_KEYS[String(out.type)];
  if (!keys) return [...errs, `unknown output type ${String(out.type)}`];
  errs.push(...onlyKeys(out, keys));
  if (res.summary) errs.push(...onlyKeys(res.summary, SUMMARY_KEYS));
  if (out.type === "table") for (const c of out.columns ?? []) errs.push(...onlyKeys(c, ["key", "label", "numeric"]));
  return errs;
}
