// The inbox as a source of things to do (`onedesk.task-source/1`, stage 6 §10.4, 共-16): letters received and not
// answered yet (by their due day, when they have one), and letters sent with a due day that someone has not answered
// by then (to chase). A schedule that takes this source reminds of them; the to-do list shows them.

import { day, NONE, say, str, whoText } from "./common.js";
import { onlyKeep } from "./keep.js";
import { isUnmatched } from "./screen.js";
import { nextStep, routeStatus, slipOf } from "./routing.js";

/** `list`: `{ label, tasks: [{ id, title, system, at, due?, target }] }`. */
export async function inboxTasks(ctx) {
  const tasks = [];
  for (const l of await ctx.host.resources.list({ kind: "letter" })) {
    if (l.body && l.body.repliedAt) continue;
    // Stage 6.5 §8.1: a push that did not match is not to do.
    if (isUnmatched(l)) continue;
    const info = await ctx.host.letters.info(l.id);
    // Filed slips and letters only to keep ask nothing of the reader.
    if (!info || info.filed || onlyKeep(info)) continue;
    // Stage 6.5 §6.5: a call past its closing day is no longer to do.
    if (info.call && str(info.call.due) && str(info.call.due) < day(Date.now())) continue;
    tasks.push({
      id: `in:${l.id}`,
      title: say(ctx, "task.answer", { subject: str(info.subject) || l.name }),
      system: whoText(ctx, info.from),
      at: info.at ? new Date(Number(info.at)).toISOString() : "",
      ...(info.due ? { due: str(info.due) } : {}),
      target: `resource:${l.id}`,
    });
  }
  for (const s of await ctx.host.resources.list({ kind: "sent" })) {
    const b = s.body || {};
    if (!b.sentAt) continue;
    // Stage 6 §11.3: a routing that stopped (someone disagreed), or waits for you to send it on.
    const { slip } = await slipOf(ctx, b);
    if (slip) {
      const info = await ctx.host.letters.info(s.id);
      if (!info || !info.chain) continue;
      const { stop, next } = nextStep(slip.body || {}, await routeStatus(ctx, slip.body || {}, info));
      if (!stop && !next) continue;
      tasks.push({
        id: `route:${s.id}`,
        title: say(ctx, stop ? "routing.todo.stopped" : "routing.todo.next", { subject: str(b.subject) || s.name, name: (stop || next).name }),
        at: new Date(Number(b.sentAt)).toISOString(),
        ...(str(b.due) ? { due: str(b.due) } : {}),
        target: `resource:${s.id}`,
      });
      continue;
    }
    if (!str(b.due)) continue;
    const info = await ctx.host.letters.info(s.id);
    const asked = info && Array.isArray(info.to) ? info.to.length : 0;
    const got = info && Array.isArray(info.replies) ? info.replies.length : 0;
    if (!asked || got >= asked) continue;
    tasks.push({
      id: `out:${s.id}`,
      title: say(ctx, "task.chase", { subject: str(b.subject) || s.name, got, asked }),
      at: new Date(Number(b.sentAt)).toISOString(),
      due: str(b.due),
      target: `resource:${s.id}`,
    });
  }
  return { output: NONE, data: { label: say(ctx, "task.label"), tasks } };
}
