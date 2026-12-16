import { useEffect, useRef, useState } from "react";
import { Badge, Banner, Button, FormField, Input, Pane, Section, Switch, Text, Textarea, useToast } from "../../design";
import { useI18n } from "../i18n";
import type { SyncEncryption, SyncStatus } from "../protocol/generated";
import { useQuery, useWorkbench } from "../state/context";

/** Stage 5 §17: the sync status, as the workspace page and the secrets page read it (topic `sync:status`). */
export function useSyncStatus() {
  return useQuery((c) => (c.sync?.status ? c.sync.status() : Promise.resolve(null as SyncStatus | null)), [], ["sync:status", "plugins", "tree:resources"]);
}

/** How often a computer asking through the box looks for the answer (stage 5 §27). */
const PAIR_POLL_MS = 3000;

/** A device id as people see it: its first characters. */
export function shortDevice(id: string): string {
  return id.replace(/\s+/g, "").slice(0, 8).toLowerCase();
}

/** 8-0 §8.4, §9.3 (D869): the box's encryption in one line, and whether old files are encrypted again when idle. */
function EncryptionLine({ e }: { e: SyncEncryption }) {
  const { client, actions } = useWorkbench();
  const { t, dateTime } = useI18n();
  const mb = Math.max(1, Math.ceil((e.oldBytes ?? 0) / (1024 * 1024)));
  const names = (v: string[]) => v.map((n) => `“${n}”`).join(", ");
  const line =
    e.leftOut.length > 0
      ? t("sync.encryption.leftOut", { names: names(e.leftOut) })
      : e.waiting.length > 0
        ? t("sync.encryption.waiting", { names: names(e.waiting) })
        : e.oldFiles > 0
          ? t(e.reencryptOff ? "sync.encryption.oldOff" : "sync.encryption.old", { count: e.oldFiles, mb })
          : e.rekeyedAt
            ? t("sync.encryption.newSince", { at: dateTime(e.rekeyedAt) })
            : t("sync.encryption.new");
  return (
    <Pane gap="xs">
      {e.leftOut.length > 0 ? <Banner tone="warning">{line}</Banner> : <Text size="sm">{line}</Text>}
      {e.rekeyedAt && <Text size="xs" tone="muted">{t("sync.encryption.trash")}</Text>}
      <Switch
        checked={!e.reencryptOff}
        label={t("sync.encryption.reencrypt")}
        description={t("sync.encryption.reencryptHint")}
        onCheckedChange={(on) => void client.workspace.setConfig("sync.reencrypt", on ? "on" : "off").catch(actions.fail)}
      />
    </Pane>
  );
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
  const [waiting, setWaiting] = useState<string | null>(null);
  // Stage 5 §27 (D560): a computer not logged in yet asks through the box, or uses the recovery card.
  const me = useQuery((c) => (c.identity ? c.identity.get() : Promise.resolve(null)), [], ["app.identityChanged"]);
  const [deviceName, setDeviceName] = useState("");
  const [asking, setAsking] = useState<{ kind: string; plugin: string; check: string } | null>(null);
  const [recovering, setRecovering] = useState(false);
  const [code, setCode] = useState("");
  const s = status.data;
  // Stage 5 §25.14 item 5: a join under way goes on in the kernel by itself (after the workspace opened again the page
  // that asked is gone); once it is done, the page is loaded again with everything that came.
  const wasJoining = useRef(false);
  useEffect(() => {
    if (!s) return;
    if (wasJoining.current && !s.joining) window.location.reload();
    wasJoining.current = s.joining;
  }, [s]);
  // While asking: look for the other computer's answer every few seconds, then go on joining.
  useEffect(() => {
    if (!asking || !client.sync?.pairPoll) return;
    let stop = false;
    const timer = setInterval(() => {
      void client.sync!.pairPoll!(asking.kind).then((r) => {
        if (!r.joined || stop) return;
        stop = true;
        clearInterval(timer);
        setAsking(null);
        me.reload();
        void join(asking.kind, asking.plugin, false);
      }).catch(() => undefined);
    }, PAIR_POLL_MS);
    return () => {
      stop = true;
      clearInterval(timer);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [asking]);
  if (!s || !client.sync) return null;
  const signedIn = !!me.data?.person && !me.data.waiting;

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
  const pickFolder = async (plugin: string): Promise<boolean> => {
    const pick = client.platform?.pickFolder;
    if (!pick) return true;
    const folder = await pick();
    if (!folder) return false;
    await client.plugin.grantFolder(plugin, folder);
    return true;
  };
  const join = (kind: string, plugin: string, choose = true) =>
    run(async () => {
      if (choose && !(await pickFolder(plugin))) return;
      let r = await client.sync!.join!(kind);
      if (r.reopen && client.workspace.reopen) {
        await client.workspace.reopen();
        r = await client.sync!.join!(kind);
      }
      if (r.waiting) {
        setWaiting(r.waiting);
        return;
      }
      if (r.joined) {
        toast({ tone: "success", title: t("sync.joined") });
        window.location.reload();
      }
    });

  // Stage 5 §27: not logged in — ask the other computer through the box (or use the recovery card), then join.
  const ask = (kind: string, plugin: string) =>
    run(async () => {
      if (!(await pickFolder(plugin))) return;
      const r = await client.sync!.pairStart!(kind, deviceName.trim() || t("sync.pairDefaultName"));
      setAsking({ kind, plugin, check: r.check });
    });
  const recover = (kind: string, plugin: string) =>
    run(async () => {
      if (!(await pickFolder(plugin))) return;
      await client.sync!.pairRecover!(kind, code, deviceName.trim() || t("sync.pairDefaultName"));
      me.reload();
      await join(kind, plugin, false);
    });

  if (s.joining) {
    const canAsk = !signedIn && !!client.sync.pairStart;
    // Logged in already: only the folder is left to choose (§25.14 item 5).
    const help = canAsk ? t("sync.pairHelp") : signedIn ? t("sync.joinHelpSignedIn") : t("sync.joinHelp");
    const ckptWait = waiting === "checkpoint" || s.joinWaiting === "checkpoint";
    const keyWait = !ckptWait && (waiting !== null || s.joinWaiting === "key");
    return (
      <Section title={t("sync.joinTitle")} description={help}>
        <Pane gap="sm">
          {keyWait && <Banner tone="info">{t("sync.waitingForKey")}</Banner>}
          {ckptWait && <Banner tone="info">{t("sync.waitingForCheckpoint")}</Banner>}
          {!keyWait && !ckptWait && s.joinKind && <Banner tone="info">{t("sync.joinGoingOn")}</Banner>}
          {s.lastOk === false && <Banner tone="warning">{t("sync.failed", { reason: s.lastError ?? "" })}</Banner>}
          {asking && <Banner tone="info">{t("sync.pairWaiting", { check: asking.check })}</Banner>}
          {s.boxKinds.length === 0 && <Text size="sm" tone="muted">{t("sync.noBoxKinds")}</Text>}
          {canAsk && !asking && (
            <FormField label={t("sync.pairDeviceName")} description={t("sync.pairDeviceNameHint")}>
              <Input value={deviceName} onChange={(e) => setDeviceName(e.target.value)} placeholder={t("sync.pairDefaultName")} />
            </FormField>
          )}
          {canAsk && recovering && (
            <FormField label={t("sync.pairCode")}>
              <Textarea mono rows={3} value={code} onChange={(e) => setCode(e.target.value)} />
            </FormField>
          )}
          {s.boxKinds.map((k) => (
            <Pane key={k.kind} direction="row" gap="sm" align="center">
              {!canAsk && (
                <Button icon="log-in" variant="primary" disabled={busy} onClick={() => join(k.kind, k.plugin)}>
                  {keyWait ? t("sync.joinAgain") : t("sync.joinWith", { kind: tx(k.label) })}
                </Button>
              )}
              {canAsk && !recovering && !asking && (
                <Button icon="log-in" variant="primary" disabled={busy} onClick={() => ask(k.kind, k.plugin)}>
                  {t("sync.pairAsk", { kind: tx(k.label) })}
                </Button>
              )}
              {canAsk && recovering && (
                <Button icon="key-round" variant="primary" disabled={busy || code.trim() === ""} onClick={() => recover(k.kind, k.plugin)}>
                  {t("sync.pairRecover", { kind: tx(k.label) })}
                </Button>
              )}
            </Pane>
          ))}
          {canAsk && !asking && (
            <Pane direction="row">
              <Button size="sm" variant="ghost" onClick={() => setRecovering(!recovering)}>
                {recovering ? t("sync.pairNoCode") : t("sync.pairUseCode")}
              </Button>
            </Pane>
          )}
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
        {s.encryption?.newest && <EncryptionLine e={s.encryption} />}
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
