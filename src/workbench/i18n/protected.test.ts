import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { enUS } from "./en-US";
import { isProtected } from "./protected";

const parts = join(__dirname, "..", "parts");
const pages = join(__dirname, "..", "pages");
/** Every `t("…")` / `t(cond ? "…" : "…")` text key a file names. */
function keysIn(file: string): string[] {
  const code = readFileSync(file, "utf8");
  const keys = new Set<string>();
  for (const m of code.matchAll(/\bt\(\s*([^)]*)/g)) {
    for (const k of m[1]!.matchAll(/"([a-zA-Z][\w.:-]*)"/g)) if (k[1]! in enUS) keys.add(k[1]!);
  }
  for (const m of code.matchAll(/:\s*"((?:install|signing|programs|plugin\.needsConfirm)[\w.:-]*)"/g)) if (m[1]! in enUS) keys.add(m[1]!);
  return [...keys].sort();
}

describe("protected texts (stage 1 §6.3)", () => {
  it("covers every text of the install dialogs and their notices", () => {
    for (const f of ["install-dialogs.tsx", "programs-notice.tsx", "pages-notice.tsx"]) {
      const open = keysIn(join(parts, f)).filter((k) => !k.startsWith("common.") && !isProtected(k));
      expect(open, f).toEqual([]);
    }
  });

  it("covers the import dialogs of packages, letters and whole workspaces (not exporting)", () => {
    const open = keysIn(join(parts, "transfer-dialogs.tsx")).filter((k) => !k.startsWith("common.") && !k.startsWith("result.") && !k.includes(".export") && !isProtected(k));
    expect(open).toEqual([]);
  });

  it("covers the plugin page's permissions, signatures, programs and confirmations", () => {
    const safety = keysIn(join(pages, "plugin-page.tsx")).filter((k) => /^(signing\.|programs\.|plugin\.(permission|confirmPerms|needsConfirm|unconfirmed))/.test(k));
    expect(safety.length).toBeGreaterThan(5);
    expect(safety.filter((k) => !isProtected(k))).toEqual([]);
  });

  it("covers the refusals of stage 1 and every permission's name", () => {
    const reasons = ["kernel.error.invalid.tooNew.package", "kernel.error.invalid.tooNew.card", "kernel.error.invalid.tooNew.signature", "kernel.error.reason.blobMismatch", "kernel.error.reason.duplicateEntry", "kernel.error.reason.corrupt", "kernel.error.reason.unsupported", "kernel.error.reason.notZip", "kernel.error.invalid.badSignature"];
    expect(reasons.filter((k) => !(k in enUS))).toEqual([]);
    expect(reasons.filter((k) => !isProtected(k))).toEqual([]);
    const permissions = Object.keys(enUS).filter((k) => k.startsWith("kernel.permission."));
    expect(permissions.length).toBeGreaterThan(5);
    expect(permissions.every(isProtected)).toBe(true);
    // Not everything: ordinary words stay with any language.
    expect(isProtected("common.cancel") || isProtected("transfer.exportTitle") || isProtected("plugin.about")).toBe(false);
  });
});
