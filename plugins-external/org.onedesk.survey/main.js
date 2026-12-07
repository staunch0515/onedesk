// Survey plugin (问卷, docs/blueprint/stages/6-5-matching.md §10, D715): a form of questions sent with a call; the one
// who answers fills a response and hands it in through the letter's reply; the sender's results book files each
// answer that comes back and works out the tally and the comment digest. Its kinds play roles in books
// (`onedesk.book/1`) and in letters (`onedesk.letter/1`).
// Runs in the sandbox: no console, timers or fetch; everything goes through ctx.host.

import { NONE } from "./common.js";
import { formEvent, renderForm } from "./form.js";
import { renderResponse, responseEvent } from "./response.js";
import { digestEvent, onLetterReply, renderDigest, renderResults, renderTally } from "./results.js";
import { letterKeep, letterReply, letterTasks, letterTodo } from "./letters.js";
import { ROLES } from "./roles.js";

export default {
  activate(host) {
    host.pages.handle("form", { render: renderForm, onEvent: formEvent });
    host.pages.handle("response", { render: renderResponse, onEvent: responseEvent });
    host.pages.handle("results", { render: renderResults });
    host.pages.handle("tally", { render: renderTally });
    host.pages.handle("digest", { render: renderDigest, onEvent: digestEvent });
    // `onedesk.book/1`.
    host.actions.handle("roles", async () => ({ output: NONE, data: ROLES }));
    host.actions.handle("outline", async () => ({ output: NONE, data: { headings: [], figures: [], cites: [], terms: [] } }));
    // `onedesk.letter/1`.
    host.actions.handle("tasks", letterTasks);
    host.actions.handle("todo", letterTodo);
    host.actions.handle("reply", letterReply);
    host.actions.handle("keep", letterKeep);
    host.events.on("letter.reply", onLetterReply);
  },
};
