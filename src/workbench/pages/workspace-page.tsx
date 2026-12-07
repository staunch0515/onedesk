import { useEffect } from "react";
import { Banner, Button, LoadingState, Pane, Section, Text, useToast } from "../../design";
import { useI18n } from "../i18n";
import type { PageDescriptor } from "../protocol";
import { useQuery, useWorkbench } from "../state/context";
import type { TabState } from "../state/store";
import { Frame } from "../parts/frame";
import { sizeText, useTidyHistory } from "../parts/tidy-history";
import { SyncSection } from "../parts/sync-section";
import { PostSection } from "../parts/post-section";
import { ReadableSection } from "../parts/readable-letter";
import { ProposalsSection } from "../parts/proposing";
import { StrangersSection } from "../parts/strangers-section";

export const WORKSPACE_TARGET = "shell:workspace";
/** Stage 4 §0.1: past these the page suggests tidying the history. */
export const BIG_DATABASE = 1024 ** 3;
export const BIG_HISTORY = 500 * 1024 ** 2;

export function workspaceDescriptor(title: string): PageDescriptor {
  return { target: WORKSPACE_TARGET, title, icon: "hard-drive", found: true, state: "ok", breadcrumb: [{ label: title, icon: "hard-drive" }], page: "view", view: [], actions: [], resultTabs: [], usesEnv: false, hasInfo: false, readOnly: false, recompute: false, values: {}, autosave: false } as PageDescriptor;
}

/**
 * Stage 4 §18.1: this workspace — how big it is and what in it, tidying the history (only when the user asks), the
 * yearly audit files, and the rules another device lifted that wait for this user (§12.10).
 */
export function WorkspacePage({ tab }: { tab: TabState }) {
  const { client, actions } = useWorkbench();
  const { t, tx, pageTitle } = useI18n();
  const { toast } = useToast();
  const info = useQuery((c) => c.workspace.info(), [], []);
  const usage = useQuery((c) => (c.retention ? c.retention.usage() : Promise.resolve(null)), [], ["audit"]);
  const loosen = useQuery((c) => (c.sync ? c.sync.loosenPending() : Promise.resolve([])), [], ["sync:loosen"]);
  const tidy = useTidyHistory();
  const title = t("workspace.page");
  useEffect(() => actions.updateTab(tab.id, { title, icon: "hard-drive" }), [tab.id, actions, title]);

  const u = usage.data;
  const big = !!u && (u.database > BIG_DATABASE || u.history > BIG_HISTORY);
  const answer = (resourceId: string, field: string, accept: boolean) =>
    client.sync?.confirmLoosen({ resourceId, field, accept }).then(() => toast({ tone: "success", title: t(accept ? "workspace.loosenAccepted" : "workspace.loosenKept") }), actions.fail);

  return (
    <Frame tab={tab} descriptor={workspaceDescriptor(title)}>
      <Pane grow scroll pad="md" gap="md">
        <SyncSection />
        <PostSection />
        <StrangersSection />
        <ProposalsSection />
        <ReadableSection />
        {(loosen.data ?? []).length > 0 && (
          <Section title={t("workspace.loosen")} description={t("workspace.loosenHelp")}>
            <Pane gap="sm">
              {(loosen.data ?? []).map((l) => (
                <Pane key={`${l.resourceId}/${l.field}`} direction="row" gap="sm" align="center" wrap>
                  <Pane grow><Text size="sm">{t("workspace.loosenRow", { rule: tx(l.field.replace(/^params\./, "")), node: pageTitle(l.name) })}</Text></Pane>
                  <Button size="sm" onClick={() => answer(l.resourceId, l.field, false)}>{t("workspace.loosenKeep")}</Button>
                  <Button size="sm" variant="ghost" onClick={() => answer(l.resourceId, l.field, true)}>{t("workspace.loosenAccept")}</Button>
                </Pane>
              ))}
            </Pane>
          </Section>
        )}
        <Section title={info.data ? pageTitle(info.data.name) : title}>
          {!u ? (
            usage.data === null ? null : <LoadingState layout="inline" label={t("common.loading")} />
          ) : (
            <Pane gap="sm">
              {big && <Banner tone="info">{t("workspace.bigHint")}</Banner>}
              {(
                [
                  ["workspace.size.database", u.database],
                  ["workspace.size.history", u.history],
                  ["workspace.size.journal", u.journal],
                  ["workspace.size.audit", u.audit],
                ] as const
              ).map(([key, bytes]) => (
                <Pane key={key} direction="row" gap="sm" align="center">
                  <Pane grow><Text size="sm">{t(key)}</Text></Pane>
                  <Text size="sm" tabular>{sizeText(bytes)}</Text>
                </Pane>
              ))}
              <Text size="sm" tone="muted">{t("workspace.tidyHelp")}</Text>
              <Pane direction="row" gap="sm">
                <Button icon="scissors" variant={big ? "primary" : "secondary"} onClick={() => tidy.start()}>
                  {t("workspace.tidy")}
                </Button>
              </Pane>
            </Pane>
          )}
        </Section>
        {u && u.heavy.length > 0 && (
          <Section title={t("workspace.heavy")}>
            <Pane gap="xs">
              {u.heavy.map((h) => (
                <Pane key={h.id} direction="row" gap="sm" align="center">
                  <Pane grow><Text size="sm" truncate>{t("workspace.heavyRow", { name: h.name, count: h.entries, size: sizeText(h.bytes) })}</Text></Pane>
                  <Button size="sm" variant="ghost" onClick={() => actions.open(`resource:${h.id}`)}>{tx("node.open")}</Button>
                  <Button size="sm" variant="ghost" onClick={() => tidy.start(h.id)}>{t("history.tidyThis")}</Button>
                </Pane>
              ))}
            </Pane>
          </Section>
        )}
        {u && u.archives > 0 && (
          <Pane direction="row" gap="sm" align="center">
            <Pane grow><Text size="sm" tone="muted">{t("workspace.archives", { count: u.archives })}</Text></Pane>
            <Button size="sm" variant="ghost" icon="folder-open" onClick={() => client.retention?.revealArchive().catch(actions.fail)}>{t("audit.openArchive")}</Button>
          </Pane>
        )}
      </Pane>
      {tidy.dialog}
    </Frame>
  );
}
