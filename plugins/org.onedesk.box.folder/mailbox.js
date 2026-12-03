// Mailbox in a folder (stage 6 §6.3, 共-14a): a folder shared with the people one writes to — a cloud drive's shared
// folder, a NAS. Its files are kept by the same store actions as a sync box (main.js); the kernel's mail module
// decides what goes where. This file is only the mailbox's page: which folder, whether to look by itself, how often.

import { tr } from "./main.js";

export async function renderMailbox(ctx) {
  const ro = ctx.run ? { readOnly: true } : {};
  let roots = [];
  try {
    roots = (await ctx.host.files.roots()) || [];
  } catch (_) {
    roots = [];
  }
  const paths = roots.map((r) => (typeof r === "string" ? r : r.path)).filter(Boolean);
  const view = [];
  if (paths.length === 0) view.push({ type: "text", id: "none", text: tr(ctx, "text.noFolder") });
  view.push({
    type: "form",
    id: "main",
    layout: "stack",
    fields: [
      { name: "folder", label: ctx.t("field.folder"), kind: "enum", bind: "body.folder", options: paths.map((p) => ({ value: p, label: p })), ...ro },
      { name: "auto", label: ctx.t("field.mailAuto"), kind: "boolean", bind: "body.auto", ...ro },
      { name: "every", label: ctx.t("field.every"), kind: "number", bind: "body.every", ...ro },
    ],
  });
  view.push({ type: "text", id: "hint", text: tr(ctx, "text.mailHint") });
  return { view };
}
