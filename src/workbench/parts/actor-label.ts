/**
 * Stage 2 (核-12, design §10.8): who made a change, in words. The kernel writes the user's operator as
 * `user:<root>/<device>` (compact fingerprints); this says “Me · Office MacBook” for this person's computers and the
 * start of the fingerprints for anyone else. `user` (before an identity) is “Me”. Plugins and AI clients as they are.
 */
import { useI18n } from "../i18n";
import type { AppIdentity } from "../protocol/generated";
import { useQuery } from "../state/context";

const compact = (s: string) => s.replace(/\s+/g, "").toLowerCase();
const groups = (s: string) => s.slice(0, 4).toUpperCase() + " " + s.slice(4, 8).toUpperCase();

/** The words for `actor`, given this device's identity. */
export function actorText(actor: string, me: AppIdentity | null | undefined, t: ReturnType<typeof useI18n>["t"]): string {
  if (actor === "user") return t("actor.me");
  // Stage 4 §9: written here while taking in another device's changes.
  if (actor === "sync") return t("actor.sync");
  const m = /^user:([0-9a-f]+)\/([0-9a-f]+)$/.exec(actor);
  if (!m) return actor;
  const [, root, device] = m as unknown as [string, string, string];
  const p = me?.person;
  const mine = p && (compact(p.fingerprint) === root || p.previous.some((x) => compact(x.fingerprint) === root));
  const d = p?.devices.find((x) => compact(x.id) === device);
  if (mine) return t("actor.meOn", { device: d?.name ?? groups(device) });
  return t("actor.someone", { fingerprint: groups(root), device: groups(device) });
}

/** `actorText` with this device's identity read once (refreshed when it changes). */
export function useActorLabel(): (actor: string) => string {
  const { t } = useI18n();
  const q = useQuery((c) => (c.identity ? c.identity.get() : Promise.resolve(null)), [], ["app.identityChanged"]);
  return (actor: string) => actorText(actor, q.data, t);
}
