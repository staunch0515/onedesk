// Letters plugin (docs/redesign/book.md §35, D489): the registers of letters received and sent (收文簿, 发文簿), a
// letter written to send (发件) and a letter received (来件). The kernel signs, addresses and checks letters (K19); what
// can be asked of a page and what comes back is the business of that page's role, through `onedesk.letter/1`.
// Runs in the sandbox: no console, timers or fetch; everything goes through ctx.host.

import { renderInbox, renderOutbox } from "./registers.js";
import { readableAction, renderSent, sendAction } from "./sent.js";
import { renderLetter, replyAction } from "./letter.js";
import { composeAction, fileAction, onReceived, receiptAction } from "./keep.js";
import { registerAction, registerEvent, renderVoucher, voucherKeep, voucherTasks, voucherTodo } from "./voucher.js";
import { inboxTasks } from "./todo.js";
import { onReplied, renderRouting, ROUTING, sendNextAction, slipTasks } from "./routing.js";
import { onLetterChanged, ROLES } from "./numbers.js";
import { NONE } from "./common.js";
import { CALL, callAction, renderCall } from "./call.js";
import { SCREEN_EVENTS, screenAction, screenEvent } from "./screen.js";

export default {
  activate(host) {
    // Stage 6.5 §8.1–§8.3: the register's row buttons for strangers' letters waiting and pushes that did not match.
    host.pages.handle("inbox", { render: renderInbox, onEvent: (ctx, e) => (SCREEN_EVENTS.includes(e) ? screenEvent(ctx, e) : registerEvent(ctx, e)) });
    host.pages.handle("outbox", { render: renderOutbox });
    host.pages.handle("sent", { render: renderSent });
    host.pages.handle("letter", { render: renderLetter });
    host.actions.handle("send", sendAction);
    host.actions.handle("readable", readableAction);
    host.actions.handle("reply", replyAction);
    // Stage 6 §7: filing a slip, saying it arrived, a letter made from a page (`onedesk.compose/1`), the rules.
    host.actions.handle("file", fileAction);
    host.actions.handle("receipt", receiptAction);
    host.actions.handle("compose", composeAction);
    host.events.on("letter.received", onReceived);
    // Stage 6 §8.2–§8.4: outside vouchers (their page; kept through `onedesk.letter/1`), registering one by hand.
    host.pages.handle("voucher", { render: renderVoucher });
    host.actions.handle("register", registerAction);
    // A routing slip asks nothing of anyone (it goes with the letter to be read); a voucher is kept.
    // A call slip asks nothing either: it says whom the letter asks and how they may answer.
    host.actions.handle("tasks", (ctx, input) => (ctx.resource && (ctx.resource.kind === ROUTING || ctx.resource.kind === CALL) ? slipTasks() : voucherTasks(ctx, input)));
    host.actions.handle("todo", voucherTodo);
    host.actions.handle("keep", voucherKeep);
    // Stage 6 §10.4: letters to answer and to chase, for the to-do list and schedules (`onedesk.task-source/1`).
    host.actions.handle("list", inboxTasks);
    // Stage 6 §11 (D581): the routing slip; a reply sends the letter on to the next person; or by hand.
    host.pages.handle("routing", { render: renderRouting });
    host.events.on("letter.replied", onReplied);
    host.actions.handle("sendNext", sendNextAction);
    // 书-29 (D588, D589): the registers are a book's registers (`onedesk.book/1`); each letter is entered with its
    // 收文号 / 发文号 when it comes in or goes out, for good.
    host.events.on("resource.changed", onLetterChanged);
    host.actions.handle("roles", async () => ({ output: NONE, data: ROLES }));
    // Stage 6.5 §6.2, §7.4 (D695, D698): the call slip and the call it makes; screening a push by the register's strategy.
    host.pages.handle("call", { render: renderCall });
    host.actions.handle("call", callAction);
    host.actions.handle("screen", screenAction);
    host.actions.handle("outline", async () => ({ output: NONE, data: { headings: [], figures: [], cites: [], terms: [] } }));
  },
};
