// Mailbox at a WebDAV address (stage 6 §6.3, 共-14a): a folder on a NAS or a cloud drive's WebDAV, shared with the
// people one writes to. Its files are kept by the same store actions as a sync box (main.js); the kernel's mail module
// decides what goes where. This file is only the mailbox's page.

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
          { name: "url", label: tr(ctx, "field.url"), kind: "text", bind: "body.url", placeholder: "https://dav.example.com/dav/Mailbox/", ...ro },
          { name: "secret", label: tr(ctx, "field.secret"), kind: "secret", bind: "body.secret", ...ro },
          { name: "auto", label: tr(ctx, "field.mailAuto"), kind: "boolean", bind: "body.auto", ...ro },
          { name: "every", label: tr(ctx, "field.every"), kind: "number", bind: "body.every", ...ro },
        ],
      },
      { type: "text", id: "hint", text: tr(ctx, "text.mailHint") },
    ],
  };
}
