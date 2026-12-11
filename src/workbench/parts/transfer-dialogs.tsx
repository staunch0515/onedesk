import { useState } from "react";
import { Badge, Banner, Button, Checkbox, Dialog, FormField, Input, Pane, Select, Text, TextBlock, useToast } from "../../design";
import { useI18n } from "../i18n";
import type { ProtocolClient } from "../protocol";
import type { LetterInfo } from "../protocol/client";
import { kernelErrorCode } from "../protocol/errors";
import { signedByText } from "../pages/identity-page";
import type { Actions } from "../state/context";
import { useQuery, useUi, useWorkbench } from "../state/context";
import type { Store } from "../state/store";

type Fail = Pick<Actions, "fail">;

/** Exporting the workspace: the system folder dialog on the desktop, a path box in the browser. */
export async function startExport(client: ProtocolClient, store: Store, actions: Fail, toastDone: (resources: number, folder: string) => void): Promise<void> {
  try {
    const pick = client.platform?.pickFolder;
    if (!pick) return void store.set({ transfer: { stage: "export-path" } });
    const folder = await pick();
    if (folder) toastDone((await client.workspace.export(folder)).resources, folder);
  } catch (error) {
    actions.fail(error);
  }
}

/** Importing: choose the export's folder, then show what would happen before anything changes. */
export async function startImport(client: ProtocolClient, store: Store, actions: Fail): Promise<void> {
  try {
    const pick = client.platform?.pickFolder;
    if (!pick) return void store.set({ transfer: { stage: "import-path" } });
    const folder = await pick();
    if (folder) await previewFolder(client, store, folder);
  } catch (error) {
    actions.fail(error);
  }
}

/** D487 §21: importing a resource package — choose the file, then show what it is before anything changes. */
export async function startPackageImport(client: ProtocolClient, store: Store, actions: Fail): Promise<void> {
  try {
    const pick = client.platform?.pickResourcePackage;
    if (!pick) return void store.set({ transfer: { stage: "package-path" } });
    const path = await pick();
    if (path) await inspectPackage(client, store, path);
  } catch (error) {
    actions.fail(error);
  }
}

export async function inspectPackage(client: ProtocolClient, store: Store, path: string): Promise<void> {
  // D487 §35: a letter or a reply.
  if (path.toLowerCase().endsWith(".odletter") && client.letter) {
    const info = await client.letter.inspect(path);
    return void store.set({ transfer: { stage: "letter-preview", path, info } });
  }
  if (!client.workspace.packageInspect) return;
  const info = await client.workspace.packageInspect(path);
  store.set({ transfer: { stage: "package-preview", path, info } });
}

export async function previewFolder(client: ProtocolClient, store: Store, folder: string): Promise<void> {
  const preview = await client.workspace.importPreview(folder);
  store.set({ transfer: { stage: "import-preview", folder, preview } });
}

/** Exporting a run's table: the system "save as" dialog on the desktop, a path box in the browser. */
export async function startRunExport(client: ProtocolClient, store: Store, actions: Fail, run: string, suggested: string, done: (rows: number, path: string) => void, format: "csv" | "file" = "csv"): Promise<void> {
  try {
    // The first export asks where; the folder is remembered (per client) and later exports go straight there under a fresh name.
    // A remembered folder that is gone (the kernel answers `noParent`) is forgotten and asked for again, once.
    let remembered = await client.ui.get<string>(EXPORT_DIR_KEY).catch(() => null);
    for (let attempt = 0; attempt < 2; attempt++) {
      let folder: string | null = null;
      let fixed: string | null = null;
      if (remembered) {
        folder = remembered;
      } else if (client.platform?.pickFolder) {
        folder = await client.platform.pickFolder();
        if (!folder) return;
      } else if (client.platform?.pickSaveFile) {
        fixed = await client.platform.pickSaveFile(suggested);
        if (!fixed) return;
      } else {
        return void store.set({ exportCsv: { run, format } });
      }
      try {
        const result = await exportNamed(client, run, folder, fixed, suggested, format);
        await client.ui.set(EXPORT_DIR_KEY, folder ?? (fixed!.slice(0, fixed!.lastIndexOf("/")) || "/")).catch(() => undefined);
        done(result.rows, result.path);
        return;
      } catch (error) {
        if (remembered && attempt === 0 && kernelErrorCode(error)?.params.reason === "noParent") {
          remembered = null;
          await client.ui.set(EXPORT_DIR_KEY, null).catch(() => undefined);
          continue;
        }
        throw error;
      }
    }
  } catch (error) {
    actions.fail(error);
  }
}

/** Exports into `folder` under a fresh name (a counter is added when the name is taken, as in two exports within one second), or to the exact path picked. */
async function exportNamed(client: ProtocolClient, run: string, folder: string | null, fixed: string | null, suggested: string, format: "csv" | "file") {
  if (fixed) return client.run.export(run, fixed, format);
  const base = uniqueName(suggested);
  for (let n = 1; ; n++) {
    const name = n === 1 ? base : base.replace(/(\.[^.]*)?$/, `-${n}$1`);
    try {
      return await client.run.export(run, `${folder!.replace(/\/+$/, "")}/${name}`, format);
    } catch (error) {
      if (n >= 50 || kernelErrorCode(error)?.params.reason !== "exists") throw error;
    }
  }
}

/** Where CSV exports go (`ui` key of the client). */
export const EXPORT_DIR_KEY = "export.dir";

/** `result-3.csv` → `result-3-153045.csv`: the kernel refuses an existing file, so every export gets its own name. */
function uniqueName(name: string): string {
  const stamp = new Date().toTimeString().slice(0, 8).replace(/:/g, "");
  const dot = name.lastIndexOf(".");
  return dot > 0 ? `${name.slice(0, dot)}-${stamp}${name.slice(dot)}` : `${name}-${stamp}`;
}

/** The dialogs of the export, import and CSV export flows (browser mode asks for paths; the preview is always shown). */
export function TransferDialogs() {
  const { client, store, actions } = useWorkbench();
  const { t, tx, error, dateTime } = useI18n();
  const { toast } = useToast();
  const transfer = useUi((s) => s.transfer);
  const exportCsv = useUi((s) => s.exportCsv);
  const [path, setPath] = useState("");
  const [busy, setBusy] = useState(false);
  const [knowRotated, setKnowRotated] = useState(false);
  // D824: the import dialog's choice for references that cannot be found (off: they wait, never a namesake).
  const [guess, setGuess] = useState(false);

  // Stage 3 (§8.1): an import a plugin asked for is answered when its dialog ends — imported, failed or cancelled.
  const answerRequest = (outcome: "installed" | "declined" | "failed", extra: { root?: string; reason?: string } = {}) => {
    const shown = store.get().transfer;
    if (shown?.stage !== "package-preview" || !shown.request) return;
    store.set({ transfer: { ...shown, request: undefined } });
    void client.plugin.answerInstallRequest?.({ id: shown.request.id, outcome, ...extra }).catch(() => undefined);
  };
  const close = () => {
    answerRequest("declined");
    store.set({ transfer: null, exportCsv: null });
    setPath("");
    setGuess(false);
  };
  const run = async (work: () => Promise<void>) => {
    setBusy(true);
    try {
      await work();
    } catch (e) {
      actions.fail(e);
    } finally {
      setBusy(false);
    }
  };
  const absolute = path.trim().startsWith("/");

  const present = useQuery((c) => (c.secrets ? c.secrets.list() : Promise.resolve([])), [transfer?.stage === "import-preview"], ["secrets"]);
  const have = new Set((present.data ?? []).map((s) => s.name));
  const preview = transfer?.stage === "import-preview" ? transfer.preview : null;
  const importable = preview?.valid && preview.create + preview.update > 0;

  const submitPath = () => {
    if (!absolute) return;
    const folder = path.trim();
    if (transfer?.stage === "export-path")
      void run(async () => {
        const result = await client.workspace.export(folder);
        toast({ tone: "success", title: t("transfer.exportDone", { resources: result.resources, folder: result.folder }) });
        close();
      });
    else if (transfer?.stage === "import-path") void run(() => previewFolder(client, store, folder));
    else if (transfer?.stage === "package-path") void run(() => inspectPackage(client, store, folder));
    else if (exportCsv)
      void run(async () => {
        const result = await client.run.export(exportCsv.run, folder, exportCsv.format);
        await client.ui.set(EXPORT_DIR_KEY, folder.slice(0, folder.lastIndexOf("/")) || "/").catch(() => undefined);
        const saved = exportCsv.format === "file" ? t("result.saved", { name: result.path.slice(result.path.lastIndexOf("/") + 1), path: result.path }) : t("result.exported", { rows: result.rows, path: result.path });
        toast({ tone: "success", title: saved });
        close();
      });
  };

  const asksForPath = transfer?.stage === "export-path" || transfer?.stage === "import-path" || transfer?.stage === "package-path" || exportCsv !== null;
  const titles =
    transfer?.stage === "export-path"
      ? [t("transfer.exportTitle"), t("transfer.exportBody"), t("transfer.exportGo")]
      : exportCsv
        ? [t("result.exportTitle"), t("result.exportBody"), t("result.exportGo")]
        : transfer?.stage === "package-path"
          ? [t("package.importTitle"), t("package.pathBody"), t("transfer.look")]
          : [t("transfer.importTitle"), t("transfer.importPathBody"), t("transfer.look")];
  const pkg = transfer?.stage === "package-preview" ? transfer.info : null;
  const letter = transfer?.stage === "letter-preview" ? transfer.info : null;

  return (
    <>
      <Dialog
        open={asksForPath}
        onOpenChange={(open) => !open && close()}
        size="sm"
        title={titles[0]}
        description={titles[1]}
        footer={
          <>
            <Button onClick={close}>{t("common.cancel")}</Button>
            <Button variant="primary" loading={busy} disabled={!absolute} onClick={submitPath}>
              {titles[2]}
            </Button>
          </>
        }
      >
        <FormField label={exportCsv ? t("result.exportPath") : transfer?.stage === "package-path" ? t("package.file") : t("transfer.folder")}>
          <Input mono value={path} placeholder={exportCsv ? "/Users/…/result.csv" : transfer?.stage === "package-path" ? "/Users/…/book.odpack" : "/Users/…"} onChange={(e) => setPath(e.target.value)} onKeyDown={(e) => e.key === "Enter" && submitPath()} autoFocus />
        </FormField>
      </Dialog>

      <Dialog
        open={preview !== null}
        onOpenChange={(open) => !open && close()}
        size="md"
        title={preview?.valid ? t("transfer.previewTitle", { source: preview.source }) : t("transfer.refusedTitle")}
        footer={
          <>
            <Button onClick={close}>{t("common.cancel")}</Button>
            <Button
              variant="primary"
              loading={busy}
              disabled={!importable}
              onClick={() =>
                void run(async () => {
                  if (transfer?.stage !== "import-preview") return;
                  const result = await client.workspace.import(transfer.folder, transfer.preview.fingerprint);
                  toast({ tone: "success", title: t("transfer.importDone", { created: result.created, updated: result.updated, group: result.group.name }) });
                  close();
                  // Show the new group in its tree.
                  const res = await client.resource.get(result.group.id);
                  if (res) void actions.reveal(res.tree, res.id);
                })
              }
            >
              {t("transfer.importGo")}
            </Button>
          </>
        }
      >
        {preview && !preview.valid && (
          <Banner tone="danger">
            {preview.problem ? error(preview.problem) : t("install.invalidUnknown")}
          </Banner>
        )}
        {preview?.valid && (
          <Pane gap="md">
            <Pane direction="row" gap="xs" align="center" wrap>
              <Badge tone="success">{t("transfer.summary", { create: preview.create, update: preview.update, skipped: preview.skipped.length })}</Badge>
              <Text size="sm" tone="muted">{t("transfer.exportedAt", { at: dateTime(preview.exportedAt) })}</Text>
            </Pane>
            <Text size="sm">{t("transfer.intoNewGroup")}</Text>
            {preview.grantHosts.length > 0 && (
              <Pane gap="xs">
                <Text weight="semibold">{t("transfer.grantHosts")}</Text>
                <Pane direction="row" gap="xs" wrap>
                  {preview.grantHosts.map((h) => (
                    <Badge key={h} tone="warning" icon="globe">{h}</Badge>
                  ))}
                </Pane>
              </Pane>
            )}
            {preview.secretNames.length > 0 && (
              <Pane gap="xs">
                <Text weight="semibold">{t("transfer.secretNames")}</Text>
                {preview.secretNames.map((n) => (
                  <Pane key={n} direction="row" gap="sm" align="center" wrap>
                    <Text size="sm" mono>{n}</Text>
                    <Badge tone={have.has(n) ? "success" : "neutral"} icon="key-round">{have.has(n) ? t("transfer.secretPresent") : t("transfer.secretAbsent")}</Badge>
                  </Pane>
                ))}
              </Pane>
            )}
            {preview.skipped.length > 0 && (
              <Pane gap="xs">
                <Text weight="semibold">{t("transfer.skipped")}</Text>
                {preview.skipped.map((s, i) => (
                  <Pane key={`${s.name}-${i}`} direction="row" gap="sm" align="center" wrap>
                    <Text size="sm" weight="medium">{s.name}</Text>
                    <Text size="xs" tone="muted" mono>{s.kind}</Text>
                    <Badge tone="warning">{skipText(t, s.reason)}</Badge>
                  </Pane>
                ))}
              </Pane>
            )}
          </Pane>
        )}
      </Dialog>

      <Dialog
        open={pkg !== null}
        onOpenChange={(open) => !open && close()}
        size="md"
        title={pkg ? t(pkg.refused ? "package.refusedTitle" : pkg.update ? "package.updateTitle" : "package.previewTitle", { title: pkg.title }) : ""}
        footer={
          <>
            <Button onClick={close}>{t("common.cancel")}</Button>
            <Button
              variant="primary"
              loading={busy}
              disabled={!pkg || !!pkg.refused || (pkg.rotated === true && !knowRotated)}
              onClick={() =>
                void run(async () => {
                  if (transfer?.stage !== "package-preview" || !client.workspace.packageImport) return;
                  let result;
                  try {
                    result = await client.workspace.packageImport(transfer.path, transfer.info.rotated ? transfer.info.publisherIdentity?.fingerprint : undefined, transfer.info.unmatched ? guess : undefined);
                  } catch (e) {
                    answerRequest("failed", { reason: kernelErrorCode(e)?.params.reason ?? kernelErrorCode(e)?.code ?? "internal" });
                    throw e;
                  }
                  answerRequest("installed", { root: result.root });
                  toast({ tone: "success", title: t("package.importDone", { title: transfer.info.title, created: result.created, updated: result.updated, removed: result.removed }) });
                  close();
                  const res = await client.resource.get(result.root);
                  if (res) void actions.reveal(res.tree, res.id);
                })
              }
            >
              {pkg?.update ? t("package.updateGo") : t("transfer.importGo")}
            </Button>
          </>
        }
      >
        {pkg && (
          <Pane gap="md">
            {pkg.refused && <Banner tone="danger">{pkg.refused === "taken" && pkg.inCopy ? t("package.refused.inCopy", { title: pkg.inCopy }) : refusedText(t, pkg.refused)}</Banner>}
            {transfer?.stage === "package-preview" && transfer.request && <Text size="sm" tone="muted">{t("package.requestedBy", { requester: tx(transfer.request.name) })}</Text>}
            {/* Stage 3 (书-23): what changed in this edition, in the publisher's words. */}
            {pkg.changed && (
              <Banner tone="info" title={t("package.note")}>
                <TextBlock>{pkg.changed}</TextBlock>
              </Banner>
            )}
            {/* Stage 3 (书-18): the plugins it needs that this computer lacks; it still comes in. */}
            {pkg.missing && pkg.missing.length > 0 && (
              <Banner tone="warning" title={t("package.missing")}>
                <Text size="sm">{pkg.missing.map((m) => `${m.id} ${m.version}`).join(", ")}</Text>
              </Banner>
            )}
            {/* D826: references to pages that are neither in it nor here wait for them; the reader may have them looked up by name. */}
            {pkg.unmatched && pkg.unmatched.length > 0 && (
              <Banner tone="info" title={t("package.unmatched", { count: pkg.unmatched.reduce((n, u) => n + u.count, 0) })}>
                {pkg.unmatched.map((u, i) => (
                  <Text key={`${u.title ?? ""}-${i}`} size="sm">{u.title ? t(u.publisherName ? "package.unmatchedIn" : "package.unmatchedInTitle", { title: u.title, publisher: u.publisherName ?? "", count: u.count }) : t("package.unmatchedUnknown", { count: u.count })}</Text>
                ))}
                <Checkbox checked={guess} onCheckedChange={setGuess} label={t("package.guess")} />
              </Banner>
            )}
            {/* Stage 2 (身-14): the publisher changed keys, with a proof from the old one. */}
            {pkg.rotated && (
              <Banner tone="warning" title={t("package.rotated", { publisher: pkg.publisherName })}>
                <Checkbox checked={knowRotated} onCheckedChange={setKnowRotated} label={t("package.rotatedKnow")} />
              </Banner>
            )}
            <Pane direction="row" gap="xs" align="center" wrap>
              <Badge tone="neutral" icon="book-open">{t("package.edition", { edition: pkg.edition, printing: pkg.printing })}</Badge>
              <Badge tone="neutral">{t(pkg.variant === "teacher" ? "package.variant.teacher" : "package.variant.student")}</Badge>
              {pkg.starter && <Badge tone="info" icon="notebook-pen">{t("package.starter")}</Badge>}
              <Text size="sm" tone="muted">{t("package.from", { publisher: pkg.publisherName, at: dateTime(pkg.publishedAt) })}</Text>
            </Pane>
            {/* D487 §33: who signed it, and whether that identity was checked. */}
            {pkg.signature === "valid" && pkg.publisherIdentity ? (
              <Pane gap="xs">
                <Pane direction="row" gap="xs" align="center" wrap>
                  <Badge tone="success" icon="shield-check">{t("package.signed")}</Badge>
                  <Text size="sm">{signedByText(t, pkg.publisherIdentity)}</Text>
                </Pane>
                <Text size="xs" tone="muted" mono>{pkg.publisherIdentity.fingerprint}</Text>
              </Pane>
            ) : pkg.signature === "unsigned" ? (
              <Badge tone="warning" icon="shield">{t("package.unsigned")}</Badge>
            ) : null}
            <Text size="sm">{t("package.count", { resources: pkg.resources })}</Text>
            {pkg.current && <Text size="sm">{t("package.current", { edition: pkg.current.edition, printing: pkg.current.printing })}</Text>}
            <Text size="sm" tone="muted">{t(pkg.starter ? "package.starterNote" : pkg.update ? "package.updateNote" : "package.readOnlyNote")}</Text>
          </Pane>
        )}
      </Dialog>

      <LetterDialog letter={letter} path={transfer?.stage === "letter-preview" ? transfer.path : ""} busy={busy} run={run} close={close} />
    </>
  );
}

/** D487 §35: a letter (who, what about, by when, where it goes) or a reply (to which letter, from whom). */
function LetterDialog({ letter, path, busy, run, close }: { letter: LetterInfo | null; path: string; busy: boolean; run: (work: () => Promise<void>) => Promise<void>; close: () => void }) {
  const { client, actions } = useWorkbench();
  const { t, dateTime } = useI18n();
  const { toast } = useToast();
  const [place, setPlace] = useState("");
  const places = letter?.places ?? [];
  const chosen = place || places[0]?.id || "";
  const reply = letter?.kind === "reply";
  return (
    <Dialog
      open={letter !== null}
      onOpenChange={(open) => !open && close()}
      size="md"
      title={letter ? t(reply ? "letter.replyTitle" : "letter.title", { subject: letter.subject, letter: letter.inReplyTo ?? letter.subject }) : ""}
      footer={
        <>
          <Button onClick={close}>{t("common.cancel")}</Button>
          <Button
            variant="primary"
            loading={busy}
            disabled={!letter || !!letter.refused}
            onClick={() =>
              void run(async () => {
                if (!letter || !client.letter) return;
                const r = await client.letter.receive(path, reply ? undefined : chosen);
                toast({ tone: "success", title: t(reply ? "letter.replyDone" : "letter.done", { subject: letter.subject }) });
                close();
                actions.open(`resource:${r.resource}`);
              })
            }
          >
            {t(reply ? "letter.takeReply" : "letter.take")}
          </Button>
        </>
      }
    >
      {letter && (
        <Pane gap="md">
          {letter.refused && <Banner tone="danger">{letterRefused(t, letter.refused)}</Banner>}
          {letter.from ? (
            <Pane gap="xs">
              <Pane direction="row" gap="xs" align="center" wrap>
                <Badge tone="success" icon="shield-check">{t("package.signed")}</Badge>
                <Text size="sm">{signedByText(t, letter.from)}</Text>
              </Pane>
              <Text size="xs" tone="muted" mono>{letter.from.fingerprint}</Text>
            </Pane>
          ) : null}
          {/* Sealed and not for this device (D571): nothing of it is known. */}
          {letter.sentAt > 0 && <Text size="sm" tone="muted">{t("letter.sentAt", { at: dateTime(letter.sentAt) })}</Text>}
          {letter.comment && <Text as="p">{letter.comment}</Text>}
          {!reply && letter.sentAt > 0 && <Text size="sm">{t("letter.what", { pages: letter.pages, tasks: letter.tasks })}</Text>}
          {!reply && letter.due && <Text size="sm">{t("letter.due", { due: letter.due })}</Text>}
          {!reply && places.length > 1 && (
            <FormField label={t("letter.place")}>
              <Select aria-label={t("letter.place")} value={chosen} onValueChange={setPlace} options={places.map((p) => ({ value: p.id, label: p.name }))} />
            </FormField>
          )}
          {!reply && places.length === 1 && <Text size="sm" tone="muted">{t("letter.goesTo", { name: places[0]!.name })}</Text>}
          {letter.weakSuite && <Banner tone="warning">{t("letter.weakSuite")}</Banner>}
          <Text size="xs" tone="muted">{t(letter.sealed ? "letter.sealed" : "letter.plain")}</Text>
        </Pane>
      )}
    </Dialog>
  );
}

function letterRefused(t: ReturnType<typeof useI18n>["t"], reason: string): string {
  const known = ["badSignature", "noIdentity", "ownPackage", "notForYou", "alreadyReceived", "noInbox", "noLetter", "notRecipient", "badPackage", "proposalsOff", "notYours"];
  return known.includes(reason) ? t(`letter.refused.${reason}` as "letter.refused.badSignature") : reason;
}

function refusedText(t: ReturnType<typeof useI18n>["t"], reason: string): string {
  if (reason === "ownPackage") return t("package.refused.ownPackage");
  if (reason === "otherPublisher") return t("package.refused.otherPublisher");
  if (reason === "notNewer") return t("package.refused.notNewer");
  if (reason === "taken") return t("package.refused.taken");
  if (reason === "badSignature") return t("package.refused.badSignature");
  return reason;
}

function skipText(t: ReturnType<typeof useI18n>["t"], reason: string): string {
  if (reason === "unknownKind") return t("transfer.skip.unknownKind");
  if (reason === "needsVersion") return t("transfer.skip.needsVersion");
  if (reason === "config") return t("transfer.skip.config");
  if (reason === "invalid") return t("transfer.skip.invalid");
  return reason;
}
