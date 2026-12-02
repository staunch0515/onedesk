// To-do plugin (stage 4.5b, docs/blueprint/stages/4-5-web.md §12.2): one tree, "To do", with what other systems want
// done, grouped by source. A source is any plugin that implements "onedesk.task-source/1" with an action `list` that
// answers `data: { label, tasks: [{ id, title, system?, at?, target? }] }` (`label`: the source in its own words) (at most `MAX_TASKS` are shown) or
// `data: { error }` (words to show). Clicking a task opens it where its source keeps it (`target`, a node of the
// source's own tree): the work is done there, not here. Sources are asked while the tree is drawn (D564), so a
// source may reach its system through a connection.

export const SOURCE = "onedesk.task-source/1";
export const MAX_TASKS = 200;
const MAX_TITLE = 300;

function tr(ctx, key, vars) {
  const label = ctx.t(key);
  let text = typeof label === "string" ? label : label[ctx.locale] || label["en-US"] || key;
  for (const k of Object.keys(vars || {})) text = text.split(`{${k}}`).join(String(vars[k]));
  return text;
}

// A source node's key is the source plugin's id; a task's key is "<plugin>\n<task id>".
const taskKey = (plugin, id) => `${plugin}\n${id}`;

// The tasks one source answers, cleaned: text titles, at most MAX_TASKS, newest first when they say when.
export function tasksOf(data) {
  const list = data && Array.isArray(data.tasks) ? data.tasks : [];
  return list
    .filter((x) => x && (typeof x.id === "string" || typeof x.id === "number") && typeof x.title === "string" && x.title.trim())
    .slice(0, MAX_TASKS)
    .map((x) => ({
      id: String(x.id),
      title: x.title.trim().slice(0, MAX_TITLE),
      system: typeof x.system === "string" ? x.system : "",
      at: typeof x.at === "string" ? x.at : "",
      target: typeof x.target === "string" && x.target ? x.target : null,
    }))
    .sort((a, b) => (a.at && b.at ? (a.at < b.at ? 1 : a.at > b.at ? -1 : 0) : 0));
}

async function sources(ctx) {
  try {
    return await ctx.host.interfaces.list(SOURCE);
  } catch (e) {
    return [];
  }
}

async function ask(ctx, plugin) {
  try {
    const r = await ctx.host.interfaces.call(SOURCE, "list", {}, { plugin });
    const data = (r && r.data) || {};
    return { tasks: tasksOf(data), error: typeof data.error === "string" ? data.error : "", label: typeof data.label === "string" ? data.label : "" };
  } catch (e) {
    return { tasks: [], error: tr(ctx, "source.failed"), label: "" };
  }
}

// OneDesk's own source: the proposals of changes waiting for the person's review ("Changes to review"), opened on the
// proposal's own page. Its key cannot be a plugin id (no dot-free plugin ids).
export const OWN = "onedesk:proposals";

async function proposals(ctx) {
  try {
    const list = await ctx.host.proposals.pending();
    return Array.isArray(list) ? list : [];
  } catch (e) {
    return [];
  }
}

function proposalNodes(ctx, list) {
  if (list.length === 0) return [{ key: taskKey(OWN, "!empty"), label: tr(ctx, "source.empty"), icon: "check", expandable: false }];
  return list.map((p) => ({
    key: taskKey(OWN, p.id),
    label: p.items > 1 ? tr(ctx, "proposal.label", { title: p.title, n: p.items }) : p.title,
    icon: "git-pull-request",
    expandable: false,
    target: `resource:${p.id}`,
  }));
}

export default {
  activate(host) {
    host.trees.handle("tasks", {
      async children(ctx, parent) {
        if (parent === null || parent === undefined) {
          const list = await sources(ctx);
          const mine = await proposals(ctx);
          const nodes = [{ key: OWN, label: tr(ctx, "source.proposals"), icon: "git-pull-request", expandable: true, ...(mine.length > 0 ? { badge: String(mine.length) } : {}) }];
          if (list.length === 0) nodes.push({ key: "none", label: tr(ctx, "source.none"), icon: "info", expandable: false });
          for (const s of list) {
            const got = await ask(ctx, s.plugin);
            const label = got.label || s.plugin;
            nodes.push({ key: s.plugin, label, icon: "inbox", expandable: true, ...(got.tasks.length > 0 ? { badge: String(got.tasks.length) } : {}) });
          }
          return { nodes };
        }
        if (parent.includes("\n") || parent === "none") return { nodes: [] };
        if (parent === OWN) return { nodes: proposalNodes(ctx, await proposals(ctx)) };
        const got = await ask(ctx, parent);
        if (got.error) return { nodes: [{ key: taskKey(parent, "!error"), label: got.error, icon: "triangle-alert", expandable: false }] };
        if (got.tasks.length === 0) return { nodes: [{ key: taskKey(parent, "!empty"), label: tr(ctx, "source.empty"), icon: "check", expandable: false }] };
        return {
          nodes: got.tasks.map((x) => ({
            key: taskKey(parent, x.id),
            label: x.system ? `${x.title} · ${x.system}` : x.title,
            icon: "circle-dot",
            expandable: false,
            ...(x.target ? { target: x.target } : {}),
          })),
        };
      },
      async path(ctx, key) {
        const i = key.indexOf("\n");
        return i < 0 ? [key] : [key.slice(0, i), key];
      },
    });
  },
};
