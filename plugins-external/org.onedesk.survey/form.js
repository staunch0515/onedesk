// The form (问卷, stage 6.5 §10.1, §10.2): its questions, and where the answers that come back are bound. One that
// came in a letter is a read-only copy: “Fill in” makes a response of one's own below that letter.

import { bodyNow, questionsOf, rows, say, str, TYPES } from "./common.js";

/** This form's responses on this computer (the ones being filled and the ones handed in), newest first. */
export async function responsesOf(ctx, formId) {
  const all = (await ctx.host.resources.list({ kind: "response" })) || [];
  return all.filter((r) => r && r.body && r.body.source === formId && !r.body.receivedAt).sort((a, b) => Number(b.createdAt || 0) - Number(a.createdAt || 0));
}

/** The comment form's ready-made shape (§10.1: “New → comment form” is a form with one comment-table question). */
export function feedbackShape(ctx) {
  return [{ q: say(ctx, "feedback.q"), type: "comments", options: "", required: true }];
}

function questionsField(ctx) {
  return {
    name: "questions",
    label: say(ctx, "field.questions"),
    kind: "rows",
    bind: "body.questions",
    columns: [
      { name: "q", label: say(ctx, "col.q"), kind: "text" },
      { name: "type", label: say(ctx, "col.type"), kind: "enum", options: TYPES.map((t) => ({ value: t, label: say(ctx, `type.${t}`) })) },
      { name: "options", label: say(ctx, "col.options"), kind: "text" },
      { name: "required", label: say(ctx, "col.required"), kind: "boolean" },
    ],
  };
}

/** The questions as a reader sees them (Markdown). */
export function questionsMarkdown(ctx, questions) {
  return questions
    .map((q, i) => {
      const head = `**${i + 1}. ${q.q}**${q.required ? ` ${say(ctx, "form.required")}` : ""}　${say(ctx, `type.${q.type}`)}`;
      if (q.options) return `${head}\n\n${q.options.map((o) => `- ${o}`).join("\n")}`;
      if (q.type === "score") return `${head}　1–${q.scale}`;
      return head;
    })
    .join("\n\n");
}

export async function renderForm(ctx) {
  const res = ctx.resource || {};
  const body = bodyNow(ctx);
  const qs = questionsOf(body);
  // A copy that came in a letter: read it, fill it in.
  if (res.copy) {
    const view = [];
    if (str(body.intro).trim()) view.push({ type: "text", id: "intro", text: str(body.intro), format: "markdown" });
    view.push({ type: "text", id: "questions", text: questionsMarkdown(ctx, qs) || say(ctx, "form.empty"), format: "markdown" });
    const mine = await responsesOf(ctx, res.id);
    const handed = mine.find((r) => r.body.status === "submitted");
    if (handed) view.push({ type: "text", id: "state", text: say(ctx, "form.handedIn", { name: str(handed.name) }), tone: "muted" });
    return { view, readOnly: true, actions: ["fill"] };
  }
  const view = [
    {
      type: "form",
      id: "form",
      layout: "stack",
      fields: [
        { name: "intro", label: say(ctx, "field.intro"), kind: "longtext", bind: "body.intro", placeholder: say(ctx, "field.intro.placeholder") },
        questionsField(ctx),
        { name: "results", label: say(ctx, "field.results"), kind: "ref", kinds: ["results"], bind: "body.results", hint: say(ctx, "field.results.hint") },
      ],
    },
  ];
  view.push({ type: "text", id: "hint", text: say(ctx, "form.hint"), tone: "muted" });
  if (qs.length) view.push({ type: "text", id: "preview", text: `### ${say(ctx, "form.preview")}\n\n${questionsMarkdown(ctx, qs)}`, format: "markdown" });
  // Empty: the comment form's shape is one click away (原-7: a comment form is a form).
  return { view, actions: rows(body.questions).length ? ["fill", "save"] : ["feedbackShape", "fill", "save"] };
}

export async function formEvent(ctx, event) {
  const res = ctx.resource;
  if (event === "feedbackShape") {
    return { changes: { "body.questions": feedbackShape(ctx), ...(res && res.name ? {} : { name: say(ctx, "feedback.name") }) }, message: say(ctx, "feedback.made") };
  }
  if (event === "fill") return fill(ctx, res);
  throw new Error(`unknown event ${event}`);
}

/** “Fill in”: the response being filled, or a new one (below the letter it came in, for a copy). */
export async function fill(ctx, form) {
  if (!form || !form.id) return { message: say(ctx, "form.saveFirst") };
  const qs = questionsOf(form.body);
  if (qs.length === 0) return { message: say(ctx, "form.empty") };
  const mine = await responsesOf(ctx, form.id);
  const open = mine.find((r) => r.body.status === "doing");
  if (open) {
    await ctx.host.ui.open(`resource:${open.id}`);
    return {};
  }
  const r = await ctx.host.resources.create({
    kind: "response",
    parent: form.copy && form.parentId ? form.parentId : undefined,
    name: say(ctx, "response.name", { name: str(form.name), n: mine.length + 1 }),
    body: { source: form.id, sourceName: str(form.name), status: "doing", questions: qs, startedAt: Date.now() },
  });
  await ctx.host.ui.open(`resource:${r.id}`);
  return {};
}

/** The readable form of a form (原-33): its questions; with the answers' words when asked for a response. */
export function formText(ctx, form) {
  const qs = questionsOf(form && form.body);
  return [`# ${str(form && form.name)}`, str(form && form.body && form.body.intro), questionsMarkdown(ctx, qs)].filter((s) => s.trim()).join("\n\n");
}

