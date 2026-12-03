// Mailbox in a git repository (stage 6 §6.3, 共-14a): a repository shared with the people one writes to. Its files
// are kept by the same store actions as a sync box (main.js, a clone per resource); the kernel's mail module decides
// what goes where. This file is only the mailbox's page.

import { tr } from "./main.js";

export async function renderMailbox(ctx) {
  const ro = ctx.run ? { readOnly: true } : {};
  return {
    view: [
      {
        type: "form",
        id: "main",
        layout: "stack",
        fields: [
          { name: "remote", label: tr(ctx, "field.remote"), kind: "text", bind: "body.remote", placeholder: "git@example.com:us/mailbox.git", ...ro },
          { name: "branch", label: tr(ctx, "field.branch"), kind: "text", bind: "body.branch", ...ro },
          { name: "auto", label: tr(ctx, "field.mailAuto"), kind: "boolean", bind: "body.auto", ...ro },
          { name: "every", label: tr(ctx, "field.every"), kind: "number", bind: "body.every", ...ro },
        ],
      },
      { type: "text", id: "hint", text: tr(ctx, "text.mailHint") },
    ],
  };
}
