// A form by letter (interface `onedesk.letter/1`, stage 6.5 §10.1): what can be asked of it is “fill in”; it is done
// when a response to it was handed in; what goes back is the newest one handed in (its questions as they were and
// the answers, §30). What comes back is filed by `results.js`.

import { NONE, questionsOf, readAnswers, say, short, str } from "./common.js";
import { formText, responsesOf } from "./form.js";

const handedIn = async (ctx, page) => (await responsesOf(ctx, page)).find((r) => r.body.status === "submitted") || null;

export async function letterTasks(ctx) {
  const ok = short(ctx.resource && ctx.resource.kind) === "form";
  return { output: NONE, data: { tasks: ok ? [{ task: "fill", label: say(ctx, "letter.task.fill") }] : [] } };
}

export async function letterTodo(ctx) {
  const r = ctx.resource ? await handedIn(ctx, ctx.resource.id) : null;
  return { output: NONE, data: r ? { state: "done", summary: say(ctx, "letter.done", { at: str(r.name) }) } : { state: "todo", summary: "" } };
}

export async function letterReply(ctx) {
  const r = ctx.resource ? await handedIn(ctx, ctx.resource.id) : null;
  if (!r) return { output: NONE, data: {} };
  const answers = readAnswers(r.body.answers);
  return { output: NONE, data: { data: { answers }, summary: say(ctx, "letter.summary", { n: answers.length }) } };
}

/** Stage 6 §7.3: what a form is, readable without this plugin (the questions; the facts: how many and of which types). */
export async function letterKeep(ctx) {
  const form = ctx.resource;
  if (!form || short(form.kind) !== "form") return { output: NONE, data: null };
  const qs = questionsOf(form.body);
  return { output: NONE, data: { facts: { questions: String(qs.length) }, text: formText(ctx, form) } };
}
