/**
 * Readable letters (readable-letter design §9, D595, D597): a run that makes one asks this window to lay out what the
 * signed letter says (`letter.layoutReadable`); the window draws it on a sheet of paper, makes a PDF of that area
 * (desktop: WKWebView `createPDF`) and answers with `letter.readablePdf`. The kernel embeds the letter and checks the
 * result. Everything on the sheet comes from the signed letter. The check page's address (`letters.checkPage`, a
 * workspace setting) is printed with a QR code only when it is set; otherwise the sheet says how to check without one.
 */
import { useEffect, useRef, useState } from "react";
import { FormField, Input, KeyValueList, MarkdownText, PaperSheet, QrCode, Section, SheetLine, SheetPart, SheetStage } from "../../design";
import { useI18n } from "../i18n";
import type { MessageKey } from "../i18n";
import type { ReadableLayout } from "../protocol/generated";
import { useWorkbench } from "../state/context";

/** The workspace setting with the check page's address (empty: the one that comes with OneDesk, no address printed). */
export const CHECK_PAGE_SETTING = "letters.checkPage";

/** The facts of a page in the order a document shows them (public specification §13.2). */
const FACTS: Array<[string, MessageKey]> = [
  ["issuer", "readable.fact.issuer"],
  ["number", "readable.fact.number"],
  ["date", "readable.fact.date"],
  ["amount", "readable.fact.amount"],
  ["currency", "readable.fact.currency"],
  ["reverses", "readable.fact.reverses"],
];

/** Only an address a browser opens (`https:`, or `http:` for a test) is printed. */
export function checkAddress(setting: string | null | undefined): string | null {
  const v = (setting ?? "").trim();
  return /^https?:\/\/[^\s#]+$/i.test(v) ? v : null;
}

/** What the QR code and the link carry: the address and, after `#`, the check number only (§8.4). */
export function checkLink(address: string, code: string): string {
  return `${address}#${code}`;
}

/** The sheet people read. */
export function ReadableLetter({ layout, address }: { layout: ReadableLayout; address: string | null }) {
  const { t, locale } = useI18n();
  const at = new Date(Number(layout.signer.at)).toLocaleString(locale);
  const link = address ? checkLink(address, layout.code) : null;
  return (
    <PaperSheet
      title={layout.subject}
      lead={
        <>
          <SheetLine>{t("readable.issuer", { name: layout.signer.name })}</SheetLine>
          {layout.signer.by && <SheetLine muted>{t("readable.by", { name: layout.signer.by })}</SheetLine>}
          <SheetLine muted mono>
            {t("readable.fingerprint", { fingerprint: layout.signer.fingerprint })}
          </SheetLine>
          <SheetLine muted>{t("readable.signedAt", { at })}</SheetLine>
        </>
      }
      foot={
        <>
          <SheetLine>{link ? t("readable.footWithAddress", { address: address ?? "" }) : t("readable.footNoAddress")}</SheetLine>
          {link && (
            <SheetLine mono>
              <a href={link}>{link}</a>
            </SheetLine>
          )}
          <SheetLine mono>{t("readable.code", { code: layout.code })}</SheetLine>
        </>
      }
      qr={link ? <QrCode text={link} label={t("readable.qr")} /> : undefined}
    >
      {layout.pages.map((p, i) => {
        const facts = FACTS.filter(([k]) => (p.facts[k] ?? "").length > 0).map(([k, label]) => ({ key: k, label: t(label), value: p.facts[k] }));
        return (
          <SheetPart key={i} title={p.name}>
            {facts.length > 0 && <KeyValueList items={facts} />}
            {p.text ? <MarkdownText source={p.text} onLinkClick={() => undefined} /> : <SheetLine muted>{t("readable.noText")}</SheetLine>}
          </SheetPart>
        );
      })}
    </PaperSheet>
  );
}

const frame = () => new Promise((r) => requestAnimationFrame(() => r(null)));

/** Base64 of bytes (the protocol carries the PDF as text). */
export function toBase64(bytes: Uint8Array): string {
  let s = "";
  const step = 0x8000;
  for (let i = 0; i < bytes.length; i += step) s += String.fromCharCode(...bytes.subarray(i, i + step));
  return btoa(s);
}

/** Answers `letter.layoutReadable`: one sheet at a time, drawn, made into a PDF, sent back. */
export function ReadableLetterMaker() {
  const { client } = useWorkbench();
  const [queue, setQueue] = useState<ReadableLayout[]>([]);
  const [address, setAddress] = useState<string | null>(null);
  const stage = useRef<HTMLDivElement | null>(null);

  useEffect(
    () =>
      client.events.subscribe("letter.layoutReadable", (_topic, payload) => {
        const l = payload as ReadableLayout | undefined;
        if (!l || typeof l.id !== "string") return;
        const answer = client.letter?.readablePdf;
        // The web version cannot make a PDF of a page (§9.4): the run is told so.
        if (!client.platform?.pdfOfView) {
          void answer?.(l.id, null, "notHere");
          return;
        }
        void client.workspace
          .getConfig(CHECK_PAGE_SETTING)
          .catch(() => null)
          .then((v) => {
            setAddress(checkAddress(v));
            setQueue((q) => [...q.filter((x) => x.id !== l.id), l]);
          });
      }),
    [client],
  );

  const current = queue[0];
  useEffect(() => {
    if (!current) return;
    let gone = false;
    void (async () => {
      let pdf: string | null = null;
      try {
        // Drawn, fonts loaded, laid out: then the area of the sheet becomes a PDF.
        await frame();
        await document.fonts?.ready;
        await frame();
        const el = stage.current?.firstElementChild as HTMLElement | null;
        const make = client.platform?.pdfOfView;
        if (el && make) {
          const r = el.getBoundingClientRect();
          pdf = toBase64(await make({ x: r.left, y: r.top, width: r.width, height: r.height }));
        }
      } catch {
        pdf = null;
      }
      if (gone) return;
      await client.letter?.readablePdf?.(current.id, pdf, pdf ? undefined : "failed").catch(() => undefined);
      setQueue((q) => q.filter((x) => x.id !== current.id));
    })();
    return () => {
      gone = true;
    };
  }, [current, client]);

  if (!current) return null;
  return (
    <SheetStage stageRef={(el) => (stage.current = el)}>
      <ReadableLetter layout={current} address={address} />
    </SheetStage>
  );
}

/**
 * The workspace setting “Check page address” (D597): empty (the default) means the check page that comes with
 * OneDesk, and no address or QR code is printed on readable letters; an address is printed only once it is set.
 */
export function ReadableSection() {
  const { client, actions } = useWorkbench();
  const { t } = useI18n();
  const [stored, setStored] = useState<string | null>(null);
  const [text, setText] = useState("");
  useEffect(() => {
    if (!client.letter?.readablePdf) return;
    void client.workspace.getConfig(CHECK_PAGE_SETTING).then(
      (v) => {
        setStored(v ?? "");
        setText(v ?? "");
      },
      () => setStored(""),
    );
  }, [client]);
  if (!client.letter?.readablePdf || stored === null) return null;
  const v = text.trim();
  const valid = v === "" || checkAddress(v) !== null;
  const save = () => {
    if (!valid) return setText(stored);
    if (v !== stored) void client.workspace.setConfig(CHECK_PAGE_SETTING, v).then(() => setStored(v), actions.fail);
  };
  return (
    <Section title={t("readable.settingsTitle")} description={t("readable.settingsHelp")}>
      <FormField label={t("readable.checkPage")} error={valid ? undefined : t("readable.checkPageBad")}>
        <Input value={text} placeholder={t("readable.checkPageNone")} onChange={(e) => setText(e.target.value)} onBlur={save} />
      </FormField>
    </Section>
  );
}
