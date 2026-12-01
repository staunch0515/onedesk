import { useState } from "react";
import { Badge, Banner, Button, Pane, Section, Text, useToast } from "../../design";
import { useI18n } from "../i18n";
import type { SyncStatus } from "../protocol/generated";
import { useQuery, useWorkbench } from "../state/context";

/** Stage 5 §17: the sync status, as the workspace page and the secrets page read it (topic `sync:status`). */
export function useSyncStatus() {
  return useQuery((c) => (c.sync?.status ? c.sync.status() : Promise.resolve(null as SyncStatus | null)), [], ["sync:status", "plugins", "tree:resources"]);
}

/** A device id as people see it: its first characters. */
export function shortDevice(id: string): string {
  return id.replace(/\s+/g, "").slice(0, 8).toLowerCase();
}

/**
 * Stage 5 §17 (同-37): the sync box on the workspace page — joining (a workspace waiting to join one), choosing a box,
 * and, with one in use, how the last round went, what has not gone out yet, the self-check, the other devices, the
 * secrets another device handed over that wait for an answer, the plugins missing here.
 */
export function SyncSection() {
  const { client, actions } = useWorkbench();
  const { t, tx, dateTime } = useI18n();
  const { toast } = useToast();
  const status = useSyncStatus();
  const [busy, setBusy] = useState(false);
  const [waiting, setWaiting] = useState(false);
  const s = status.data;
  if (!s || !client.sync) return null;

  const run = async (f: () => Promise<unknown>) => {
    setBusy(true);
    try {
      await f();
    } catch (e) {
      actions.fail(e);
    } finally {
      setBusy(false);
      status.reload();
    }
  };

  // Stage 5 §11.2: a workspace waiting to join. The folder is given to the box's plugin first, then the box is asked.
  const join = (kind: string, plugin: string) =>
    run(async () => {
      const pick = client.platform?.pickFolder;
      if (pick) {
        const folder = await pick();
        if (!folder) return;
        await client.plugin.grantFolder(plugin, folder);
      }
      let r = await client.sync!.join!(kind);
      if (r.reopen && client.workspace.reopen) {
        await client.workspace.reopen();
        r = await client.sync!.join!(kind);
      }
      if (r.waiting) {
        setWaiting(true);
        return;
      }
      if (r.joined) {
        toast({ tone: "success", title: t("sync.joined") });
        window.location.reload();
      }
    });

  if (s.joining) {
    return (
      <Section title={t("sync.joinTitle")} description={t("sync.joinHelp")}>
        <Pane gap="sm">
          {waiting && <Banner tone="info">{t("sync.waitingForKey")}</Banner>}
          {s.boxKinds.length === 0 && <Text size="sm" tone="muted">{t("sync.noBoxKinds")}</Text>}
          {s.boxKinds.map((k) => (
            <Pane key={k.kind} direction="row" gap="sm" align="center">
              <Button icon="log-in" variant="primary" disabled={busy} onClick={() => join(k.kind, k.plugin)}>
                {waiting ? t("sync.joinAgain") : t("sync.joinWith", { kind: tx(k.label) })}
              </Button>
            </Pane>
          ))}
        </Pane>
      </Section>
    );
  }

  if (!s.boxId) {
    return (
      <Section title={t("sync.title")} description={t("sync.noneHelp")}>
        <Pane gap="sm">
          {s.boxes.map((b) => (
            <Pane key={b.id} direction="row" gap="sm" align="center">
              <Pane grow><Text size="sm">{b.name}</Text></Pane>
              <Button size="sm" variant="ghost" onClick={() => actions.open(`resource:${b.id}`)}>{t("sync.openBox")}</Button>
              <Button size="sm" variant="primary" disabled={busy} onClick={() => run(() => client.sync!.setup!(b.id).then(() => toast({ tone: "success", title: t("sync.started") })))}>
                {t("sync.useBox")}
              </Button>
            </Pane>
          ))}
          <Pane direction="row" gap="sm" wrap>
            {s.boxKinds.map((k) => (
              <Button key={k.kind} icon="plus" onClick={() => actions.open(`new:${k.kind}`)}>
                {t("sync.newBox", { kind: tx(k.label) })}
              </Button>
            ))}
          </Pane>
        </Pane>
      </Section>
    );
  }

  const unsent = s.units.reduce((n, u) => n + u.unsent, 0);
  const mismatched = s.units.filter((u) => u.mismatch).length;
  return (
    <Section title={t("sync.title")}>
      <Pane gap="sm">
        {mismatched > 0 && <Banner tone="warning">{t("sync.mismatch", { count: mismatched })}</Banner>}
        {s.lastOk === false && <Banner tone="warning">{t("sync.failed", { reason: s.lastError ?? "" })}</Banner>}
        {s.missingKinds.length > 0 && <Banner tone="info">{t("sync.missingPlugins", { kinds: s.missingKinds.join(", ") })}</Banner>}
        <Pane direction="row" gap="sm" align="center">
          <Pane grow>
            <Text size="sm">{s.lastAt ? t("sync.lastRound", { at: dateTime(s.lastAt) }) : t("sync.noRoundYet")}</Text>
            {unsent > 0 && <Text size="sm" tone="muted">{t("sync.unsent", { count: unsent })}</Text>}
          </Pane>
          <Button size="sm" variant="ghost" onClick={() => actions.open(`resource:${s.boxId}`)}>{t("sync.openBox")}</Button>
          <Button size="sm" icon="refresh-cw" disabled={busy} onClick={() => run(() => client.sync!.now!())}>{t("sync.now")}</Button>
        </Pane>
        {s.devices.length > 0 && (
          <Pane gap="xs">
            <Text size="sm" weight="medium">{t("sync.devices")}</Text>
            {s.devices.map((d) => (
              <Pane key={d.device} direction="row" gap="sm" align="center">
                <Pane grow><Text size="sm" mono>{shortDevice(d.device)}</Text></Pane>
                {d.revoked && <Badge tone="danger">{t("sync.revoked")}</Badge>}
                {!d.revoked && d.away && <Badge tone="warning">{t("sync.away")}</Badge>}
                <Text size="sm" tone="muted">{d.lastSeen ? t("sync.lastSeen", { at: dateTime(d.lastSeen) }) : ""}</Text>
              </Pane>
            ))}
          </Pane>
        )}
        {s.handOffs.map((h) => (
          <Pane key={h.file} direction="row" gap="sm" align="center" wrap>
            <Pane grow><Text size="sm">{t("sync.handOffDiffers", { name: h.name })}</Text></Pane>
            <Button size="sm" onClick={() => run(() => client.sync!.takeHandOff!(h.file, false))}>{t("sync.keepMine")}</Button>
            <Button size="sm" variant="ghost" onClick={() => run(() => client.sync!.takeHandOff!(h.file, true))}>{t("sync.takeTheirs")}</Button>
          </Pane>
        ))}
      </Pane>
    </Section>
  );
}
