import { useEffect } from "react";
import { Badge, Banner, Button, LoadingState, Pane, Section, Switch, Text } from "../../design";
import { useI18n } from "../i18n";
import type { PageDescriptor } from "../protocol";
import type { AlgorithmsView } from "../protocol/generated";
import { useQuery, useWorkbench } from "../state/context";
import type { TabState } from "../state/store";
import { Frame } from "../parts/frame";

export const ALGORITHMS_TARGET = "shell:algorithms";

/** The frame wants a descriptor; this page belongs to the shell, so it makes its own. */
function descriptor(title: string): PageDescriptor {
  return { target: ALGORITHMS_TARGET, title, icon: "lock", found: true, state: "ok", breadcrumb: [{ label: title, icon: "lock" }], page: "view", view: [], actions: [], resultTabs: [], usesEnv: false, hasInfo: false, readOnly: false, recompute: false, values: {}, autosave: false } as PageDescriptor;
}

const TONE = { inUse: "success", verifyOnly: "warning", retired: "danger" } as const;
const STATUS = { inUse: "algorithms.status.inUse", verifyOnly: "algorithms.status.verifyOnly", retired: "algorithms.status.retired" } as const;
const KIND = { sign: "algorithms.kind.sign", box: "algorithms.kind.box", hash: "algorithms.kind.hash", content: "algorithms.kind.content" } as const;
const statusKey = (s: string) => STATUS[s as keyof typeof STATUS] ?? STATUS.inUse;
const kindKey = (k: string) => KIND[k as keyof typeof KIND] ?? "algorithms.kind.other";

/**
 * 7-5 §8.5 (D660): the signature methods — each lock, what it is for and whether it is in use, only verified or retired
 * from a day on; the root keys this person has. The user may only stop a lock early; a table from the release place that
 * loosens something waits here to be accepted.
 */
export function AlgorithmsPage({ tab }: { tab: TabState }) {
  const { client, actions } = useWorkbench();
  const { t, dateTime } = useI18n();
  const q = useQuery((c) => (c.identity?.algorithms ? c.identity.algorithms() : Promise.resolve(null)), [], ["app.identityChanged"]);
  const v = q.data as AlgorithmsView | null | undefined;
  const after = (p: Promise<AlgorithmsView> | undefined) => void p?.then(() => q.reload(), actions.fail);
  useEffect(() => actions.updateTab(tab.id, { title: t("algorithms.title"), icon: "lock" }), [tab.id, actions, t]);
  return (
    <Frame tab={tab} descriptor={descriptor(t("algorithms.title"))}>
      <Pane grow scroll pad="lg" gap="lg" width="form">
        {v === undefined ? (
          <LoadingState layout="inline" label={t("common.loading")} />
        ) : v === null ? (
          <Banner tone="info">{t("algorithms.none")}</Banner>
        ) : (
          <>
            {v.loosened.length > 0 && (
              <Banner tone="warning" actions={<Button onClick={() => after(client.identity?.algorithmsAccept?.())}>{t("algorithms.accept")}</Button>}>
                {t("algorithms.loosened", { names: v.loosened.join(", ") })}
              </Banner>
            )}
            <Section title={t("algorithms.title")} description={t("algorithms.lead")}>
              <Pane gap="md">
                {v.items.map((r) => (
                  <Pane key={r.name} gap="xs">
                    <Pane direction="row" gap="sm" align="center">
                      <Text weight="semibold" mono>
                        {r.name}
                      </Text>
                      <Text size="sm" tone="muted">
                        {t(kindKey(r.kind))}
                      </Text>
                      <Badge tone={TONE[r.status as keyof typeof TONE] ?? "neutral"}>{t(statusKey(r.status), { at: dateTime(r.since) })}</Badge>
                    </Pane>
                    <Switch
                      checked={r.status !== "inUse"}
                      disabled={r.status !== "inUse"}
                      label={t("algorithms.stop")}
                      description={t("algorithms.stopHint")}
                      onCheckedChange={(on) => on && after(client.identity?.algorithmsTighten?.(r.name, "verifyOnly", Date.now()))}
                    />
                  </Pane>
                ))}
              </Pane>
            </Section>
            {v.devices && v.devices.length > 0 && (
              <Section title={t("algorithms.devices")}>
                <Pane gap="xs">
                  {v.devices.every((d) => d.modern) ? (
                    <Text>{t("algorithms.devicesAll", { count: v.devices.length })}</Text>
                  ) : (
                    v.devices
                      .filter((d) => !d.modern)
                      .map((d) => (
                        <Text key={d.device}>{t(d.suite ? "algorithms.deviceOld" : "algorithms.deviceNone", { name: d.name })}</Text>
                      ))
                  )}
                </Pane>
              </Section>
            )}
            <Section title={t("algorithms.rootKeys")}>
              <Text>{v.rootKeys.join(", ")}</Text>
            </Section>
            {v.log.length > 0 && (
              <Section title={t("algorithms.log")}>
                <Pane gap="xs">
                  {[...v.log].reverse().map((l, i) => (
                    <Text key={i} size="sm" tone="muted">
                      {t("algorithms.logLine", { at: dateTime(l.at), name: l.name, status: t(statusKey(l.status), { at: dateTime(l.since) }) })}
                    </Text>
                  ))}
                </Pane>
              </Section>
            )}
          </>
        )}
      </Pane>
    </Frame>
  );
}
