import { useState } from "react";
import { Badge, Banner, Button, Pane, Section, Text, useToast } from "../../design";
import { useI18n } from "../i18n";
import type { PostCard, PostMailbox, PostStatus } from "../protocol/generated";
import { useQuery, useWorkbench } from "../state/context";
import { shortDevice } from "./sync-section";

/** Stage 6 §6.3–§6.5: the mailboxes (topic `post:status`). */
export function usePostStatus() {
  return useQuery((c) => (c.post ? c.post.status() : Promise.resolve(null as PostStatus | null)), [], ["post:status", "plugins", "tree:resources"]);
}

/**
 * Stage 6 §6.3–§6.5 (共-14a): mailboxes shared with other people — using one, which computer takes the letters, how
 * the last look went, letters not taken yet, and the cards of people met there.
 */
export function PostSection() {
  const { client, actions } = useWorkbench();
  const { t, tx } = useI18n();
  const status = usePostStatus();
  const s = status.data;
  if (!s || !client.post || s.kinds.length === 0) return null;
  return (
    <Section title={t("post.title")} description={t("post.help")}>
      <Pane gap="md">
        {s.mailboxes.length === 0 && <Text size="sm" tone="muted">{t("post.none")}</Text>}
        {s.mailboxes.map((m) => (
          <MailboxRow key={m.id} m={m} device={s.device ?? null} reload={status.reload} />
        ))}
        <Pane direction="row" gap="sm" wrap>
          {s.kinds.map((k) => (
            <Button key={k.kind} icon="plus" onClick={() => actions.open(`new:${k.kind}`)}>
              {t("post.newMailbox", { kind: tx(k.label) })}
            </Button>
          ))}
        </Pane>
      </Pane>
    </Section>
  );
}

function MailboxRow({ m, device, reload }: { m: PostMailbox; device: string | null; reload: () => void }) {
  const { client, actions } = useWorkbench();
  const { t, dateTime } = useI18n();
  const { toast } = useToast();
  const [busy, setBusy] = useState(false);
  const [cards, setCards] = useState<PostCard[] | null>(null);
  const run = async (f: () => Promise<unknown>) => {
    setBusy(true);
    try {
      await f();
    } catch (e) {
      actions.fail(e);
    } finally {
      setBusy(false);
      reload();
    }
  };
  const setUp = !!m.receiveOn;
  const lookCards = () => run(async () => setCards(await client.post!.cards(m.id)));
  const add = (c: PostCard, checked: boolean) =>
    run(async () => {
      await client.post!.addCard(m.id, c.fingerprint, checked);
      toast({ tone: "success", title: t("post.cardAdded", { name: c.name }) });
      setCards((cards ?? []).filter((x) => x.fingerprint !== c.fingerprint));
    });
  return (
    <Pane gap="sm">
      <Pane direction="row" gap="sm" align="center" wrap>
        <Pane grow>
          <Text size="sm" weight="medium">{m.name}</Text>
        </Pane>
        {setUp && <Badge tone={m.receivesHere ? "success" : "neutral"}>{m.receivesHere ? t("post.receivesHere") : t("post.receivesOn", { device: shortDevice(m.receiveOn ?? "") })}</Badge>}
        <Button size="sm" variant="ghost" onClick={() => actions.open(`resource:${m.id}`)}>{t("post.open")}</Button>
        {!setUp && (
          <Button size="sm" variant="primary" disabled={busy} onClick={() => run(() => client.post!.setup(m.id).then(() => toast({ tone: "success", title: t("post.started") })))}>
            {t("post.use")}
          </Button>
        )}
        {setUp && !m.receivesHere && device && (
          <Button size="sm" disabled={busy} onClick={() => run(() => client.post!.setup(m.id, device))}>{t("post.receiveHere")}</Button>
        )}
        {setUp && (
          <Button size="sm" icon="mail" disabled={busy} onClick={() => run(() => client.post!.now(m.id))}>{t("post.now")}</Button>
        )}
        {setUp && (
          <Button size="sm" icon="id-card" disabled={busy} onClick={lookCards}>{t("post.cards")}</Button>
        )}
      </Pane>
      {!setUp && <Text size="xs" tone="muted">{t("post.useHelp")}</Text>}
      {m.lastOk === false && <Banner tone="warning">{t("post.failed", { reason: m.lastError ?? "" })}</Banner>}
      {setUp && <Text size="xs" tone="muted">{m.lastAt ? t("post.lastRound", { at: dateTime(m.lastAt) }) : t("post.noRoundYet")}</Text>}
      {m.waiting > 0 && <Text size="xs" tone="muted">{t("post.waiting", { count: m.waiting })}</Text>}
      {m.notices.map((n, i) => (
        <Banner key={i} tone="info">{notice(t, dateTime, n)}</Banner>
      ))}
      {cards && cards.length === 0 && <Text size="sm" tone="muted">{t("post.noNewCards")}</Text>}
      {cards?.map((c) => (
        <Pane key={c.fingerprint} gap="xs" pad="sm" surface="subtle">
          <Text size="sm">{c.org ? t("post.cardOf", { name: c.name, org: c.org }) : c.name}</Text>
          <Text size="xs" tone="muted" mono>{c.fingerprint}</Text>
          <Text size="xs" tone="muted">{t("post.cardCheck")}</Text>
          <Pane direction="row" gap="sm">
            <Button size="sm" variant="primary" disabled={busy} onClick={() => add(c, true)}>{t("post.cardMatches")}</Button>
            <Button size="sm" disabled={busy} onClick={() => add(c, false)}>{t("post.cardAdd")}</Button>
          </Pane>
        </Pane>
      ))}
    </Pane>
  );
}

function notice(t: ReturnType<typeof useI18n>["t"], dateTime: (ms: number) => string, n: Record<string, unknown>): string {
  switch (n.code) {
    case "notTaken":
      return t("post.notTaken", { name: String(n.name ?? ""), at: dateTime(Number(n.at ?? 0)) });
    case "noInbox":
      return t("post.noInbox");
    case "refused":
      return t("post.refused", { file: String(n.file ?? ""), reason: String(n.reason ?? "") });
    default:
      return String(n.code ?? "");
  }
}
