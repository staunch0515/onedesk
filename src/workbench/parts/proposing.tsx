import { useEffect, useState } from "react";
import { Banner, Button, Dialog, FormField, Input, Pane, Section, Select, Textarea, useToast } from "../../design";
import { useI18n } from "../i18n";
import type { ProposalRoute, ProposalSendResult, ProposingInfo, SealedDevice } from "../protocol/generated";
import { useWorkbench } from "../state/context";
import { usePostStatus } from "./post-section";

const FILE = "file";

/**
 * 8-0 §8.3 (D867): after sending, which computers got the old lock (`weak`) and which were left out (`skipped`); empty
 * when every copy went in the new one.
 */
export function sealedNotes(t: ReturnType<typeof useI18n>["t"], weak: SealedDevice[], skipped: SealedDevice[]): string {
  const list = (ds: SealedDevice[]) => ds.map((d) => t("send.device", { device: d.deviceName, person: d.personName })).join(", ");
  return [weak.length ? t("send.weak", { devices: list(weak) }) : "", skipped.length ? t("send.skipped", { devices: list(skipped) }) : ""].filter(Boolean).join(" ");
}

/**
 * Stage 6 §9.4 (D577): how a proposal (or its answer) goes — through one of the mailboxes, or into a file the user hands
 * over. With `comment`, a note to go with it.
 */
export function RouteDialog({ open, title, suggested, comment, onSend, onClose }: {
  open: boolean;
  title: string;
  /** The file name offered when it goes into a file. */
  suggested: string;
  comment?: boolean;
  onSend: (route: ProposalRoute, comment: string) => Promise<ProposalSendResult>;
  onClose: () => void;
}) {
  const { client, actions } = useWorkbench();
  const { t } = useI18n();
  const { toast } = useToast();
  const boxes = usePostStatus().data?.mailboxes ?? [];
  const [way, setWay] = useState<string | null>(null);
  const [path, setPath] = useState("");
  const [note, setNote] = useState("");
  const [busy, setBusy] = useState(false);
  const chosen = way ?? (boxes[0] ? `post:${boxes[0].id}` : FILE);
  const pick = client.platform?.pickSaveFile;
  useEffect(() => {
    if (!open) {
      setWay(null);
      setNote("");
      setPath("");
    }
  }, [open]);

  const send = async () => {
    let route: ProposalRoute;
    if (chosen.startsWith("post:")) route = { post: chosen.slice(5) };
    else if (pick) {
      const file = await pick(suggested);
      if (!file) return;
      route = { file };
    } else route = { file: path.trim() };
    setBusy(true);
    try {
      const r = await onSend(route, note.trim());
      const where = r.path.startsWith("post:") ? boxes.find((b) => `post:${b.id}` === r.path)?.name ?? r.path : r.path;
      const notes = sealedNotes(t, r.weak ?? [], r.skipped ?? []);
      toast({ tone: notes ? "warning" : "success", title: t("proposing.sent", { path: where }), ...(notes ? { description: notes, duration: 30_000 } : {}) });
      onClose();
    } catch (error) {
      actions.fail(error);
    } finally {
      setBusy(false);
    }
  };

  const options = [...boxes.map((b) => ({ value: `post:${b.id}`, label: t("proposing.viaMailbox", { name: b.name }) })), { value: FILE, label: t("proposing.toFile") }];
  return (
    <Dialog
      open={open}
      onOpenChange={(o) => !o && !busy && onClose()}
      title={title}
      dismissible={!busy}
      footer={
        <>
          <Button onClick={onClose} disabled={busy}>{t("common.cancel")}</Button>
          <Button variant="primary" icon="send" loading={busy} disabled={chosen === FILE && !pick && !path.trim().startsWith("/")} onClick={() => void send()}>
            {t("proposing.sendNow")}
          </Button>
        </>
      }
    >
      <Pane gap="md">
        {comment && (
          <FormField label={t("proposing.comment")}>
            <Textarea rows={3} value={note} onChange={(e) => setNote(e.target.value)} />
          </FormField>
        )}
        <FormField label={t("proposing.route")}>
          <Select aria-label={t("proposing.route")} value={chosen} onValueChange={setWay} options={options} />
        </FormField>
        {chosen === FILE && !pick && (
          <FormField label={t("proposing.filePath")}>
            <Input value={path} placeholder={`/…/${suggested}`} onChange={(e) => setPath(e.target.value)} />
          </FormField>
        )}
      </Pane>
    </Dialog>
  );
}

/**
 * Stage 6 §9.2 (D577): a copy's page while changes to it are proposed — what is saved goes into the proposal; it can be
 * looked at, sent to the publisher, or thrown away.
 */
export function ProposingBar({ info, onGone }: { info: ProposingInfo; onGone: () => void }) {
  const { client, actions } = useWorkbench();
  const { t } = useI18n();
  const { toast } = useToast();
  const [sending, setSending] = useState(false);
  const discard = () =>
    client.proposal?.discard(info.proposal).then(() => {
      toast({ tone: "neutral", title: t("proposing.discarded") });
      onGone();
    }, actions.fail);
  return (
    <>
      <Banner
        tone="info"
        title={t("proposing.title", { title: info.title })}
        actions={
          <>
            <Button size="sm" variant="ghost" onClick={() => void discard()}>{t("proposing.discard")}</Button>
            <Button size="sm" variant="ghost" onClick={() => actions.open(`resource:${info.proposal}`)}>{t("proposing.open")}</Button>
            <Button size="sm" variant="primary" icon="send" disabled={info.count === 0} onClick={() => setSending(true)}>{t("proposing.send")}</Button>
          </>
        }
      >
        {t("proposing.body", { count: info.count })}
      </Banner>
      <RouteDialog
        open={sending}
        title={t("proposing.sendTitle")}
        suggested={`${info.title}.odletter`}
        comment
        onClose={() => setSending(false)}
        onSend={async (route, comment) => {
          const r = await client.proposal!.send(info.proposal, route, comment || undefined);
          onGone();
          return r;
        }}
      />
    </>
  );
}

/** Stage 6 §9.5 (D577): whose proposed changes this workspace takes (`proposals.from`) and how it answers (`proposals.reply`). */
export function ProposalsSection() {
  const { client, actions } = useWorkbench();
  const { t } = useI18n();
  const [from, setFrom] = useState<string | null>(null);
  const [reply, setReply] = useState<string | null>(null);
  useEffect(() => {
    if (!client.proposal) return;
    void client.workspace.getConfig("proposals.from").then((v) => setFrom(v || "anyone"), () => setFrom("anyone"));
    void client.workspace.getConfig("proposals.reply").then((v) => setReply(v || "auto"), () => setReply("auto"));
  }, [client]);
  if (!client.proposal || from === null || reply === null) return null;
  const set = (name: string, value: string, done: (v: string) => void) => client.workspace.setConfig(name, value).then(() => done(value), actions.fail);
  return (
    <Section title={t("proposals.title")} description={t("proposals.help")}>
      <Pane direction="row" gap="md" wrap>
        <FormField label={t("proposals.from")}>
          <Select
            aria-label={t("proposals.from")}
            value={from}
            onValueChange={(v) => void set("proposals.from", v, setFrom)}
            options={(["anyone", "contacts", "nobody"] as const).map((v) => ({ value: v, label: t(`proposals.from.${v}`) }))}
          />
        </FormField>
        <FormField label={t("proposals.reply")}>
          <Select
            aria-label={t("proposals.reply")}
            value={reply}
            onValueChange={(v) => void set("proposals.reply", v, setReply)}
            options={(["auto", "ask", "off"] as const).map((v) => ({ value: v, label: t(`proposals.reply.${v}`) }))}
          />
        </FormField>
      </Pane>
    </Section>
  );
}
