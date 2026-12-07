/**
 * Stage 1 (D-7, plugin design 插-21, design §6.3): the texts that tell the user what is safe — installing a plugin,
 * what its permissions let it do, who signed something and whether that was checked, importing what came from
 * elsewhere, and why such a thing was refused. Only a language plugin that comes with OneDesk may word them; any other
 * language plugin's text for these keys is not used (English is shown instead), so that nobody can make a "language"
 * that turns "this plugin runs programs on this computer" into something harmless. The one list of them is here.
 */

/** Groups of keys, by how they start. */
const PREFIXES = [
  // Installing a plugin; programs; pages lent by another plugin.
  "install.",
  "programs.",
  // What each permission is called; confirming a version's permissions; why a version needs confirming.
  "kernel.permission.",
  "plugin.permission",
  "plugin.confirmPerms",
  "plugin.needsConfirm.",
  // Signatures and publishers.
  "signing.",
  // Importing a package, receiving a letter, importing a whole workspace.
  "package.",
  "letter.",
  "transfer.",
  // Why a file or a signature was refused (stage 1 §3.8, §4.7).
  "kernel.error.invalid.tooNew.",
  // Stage 2: the identity — the recovery card, agreeing to a new computer, revoking one, who signed (插-21).
  "identity.",
  "recovery.",
  "approve.",
  "revoke.",
  "join.",
  "waiting.",
  "upgrade.",
  "rotate.",
  // 7-5 §8.5: which locks are still safe.
  "algorithms.",
  "devices.",
  "org.",
];

/** Single keys. */
const KEYS = new Set<string>([
  "pages.warning",
  "plugin.unconfirmed",
  "stamp.valid",
  "stamp.invalid",
  "stamp.unsigned",
  "stamp.tooNew",
  "stamp.unproven",
  "stamp.unprovenHint",
  "stamp.alsoUnknown",
  "contact.checked",
  "contact.unchecked",
  "contact.checkedSwitch",
  "contact.checkedHint",
  "contact.rootKeys",
  "contact.rootKeysHint",
  "contact.rootKeysForget",
  "contact.rootKeysForgetTitle",
  "contact.rootKeysForgetBody",
  "contact.rootKeysForgetOk",
  "kernel.error.invalid.rootKeyMissing",
  "kernel.error.invalid.badSignature",
  "kernel.error.invalid.badCard",
  "kernel.error.invalid.badPackage",
  "kernel.error.invalid.otherPublisher",
  "kernel.error.invalid.ownPackage",
  "kernel.error.reason.blobMismatch",
  "kernel.error.reason.duplicateEntry",
  "kernel.error.reason.corrupt",
  "kernel.error.reason.unsupported",
  "kernel.error.reason.notZip",
  "kernel.error.reason.unsafePath",
  "kernel.error.reason.symlink",
  "kernel.error.reason.notPackage",
  "contact.rotatedTitle",
  "contact.rotatedBody",
  "contact.rotatedYes",
  "contact.replaced",
  "contact.rotationUnproven",
  "kernel.error.invalid.revokedDevice",
  "kernel.error.invalid.notMember",
  "kernel.error.invalid.memberExpired",
  "kernel.error.invalid.notMine",
]);

/** Within a protected group, what is not about safety: exporting (the user's own data going to the user's own folder). */
const NOT = ["transfer.export", "package.export", "letter.export"];

/** Whether `key` is one of the protected texts. */
export function isProtected(key: string): boolean {
  if (KEYS.has(key)) return true;
  return PREFIXES.some((p) => key.startsWith(p)) && !NOT.some((n) => key.startsWith(n));
}
