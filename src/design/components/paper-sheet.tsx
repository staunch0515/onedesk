import { useEffect, type ReactNode } from "react";
import qrcode from "qrcode-generator";
import "./paper-sheet.css";

export interface PaperSheetProps {
  title: ReactNode;
  /** Lines under the title (who, when). */
  lead?: ReactNode;
  children: ReactNode;
  /** The foot of the sheet (how to check it). */
  foot?: ReactNode;
  /** A QR code beside the foot. */
  qr?: ReactNode;
}

/** A sheet of paper for a PDF (D595): A4 wide, black on white whatever the theme; it grows with what it holds. */
export function PaperSheet({ title, lead, children, foot, qr }: PaperSheetProps) {
  return (
    <article className="od-sheet">
      <header className="od-sheet__head">
        <h1 className="od-sheet__title">{title}</h1>
        {lead}
      </header>
      <div className="od-sheet__body">{children}</div>
      {(foot || qr) && (
        <footer className="od-sheet__foot">
          <div className="od-sheet__foot-text">{foot}</div>
          {qr}
        </footer>
      )}
    </article>
  );
}

/** One part of a sheet, with its title. */
export function SheetPart({ title, children }: { title: ReactNode; children: ReactNode }) {
  return (
    <section className="od-sheet__part">
      <h2 className="od-sheet__part-title">{title}</h2>
      {children}
    </section>
  );
}

/** A line of the sheet: `muted` greyer, `mono` for fingerprints and numbers. */
export function SheetLine({ children, muted, mono }: { children: ReactNode; muted?: boolean; mono?: boolean }) {
  const cls = ["od-sheet__line", muted ? "od-sheet__muted" : "", mono ? "od-mono" : ""].filter(Boolean).join(" ");
  return <div className={cls}>{children}</div>;
}

/** The stage a sheet is drawn on to be made into a PDF: at the window's top left, above everything. */
export function SheetStage({ children, stageRef }: { children: ReactNode; stageRef?: (el: HTMLDivElement | null) => void }) {
  // The rest of the window is hidden meanwhile (its text would otherwise be in the PDF under the sheet).
  useEffect(() => {
    document.documentElement.setAttribute("data-od-sheet", "");
    return () => document.documentElement.removeAttribute("data-od-sheet");
  }, []);
  return (
    <div className="od-sheet-stage" ref={stageRef} aria-hidden="true">
      {children}
    </div>
  );
}

/** A page of our own shown inside the window (the check page that comes with OneDesk, D597). */
export function EmbeddedPage({ src, title }: { src: string; title: string }) {
  return <iframe className="od-page-frame" src={src} title={title} />;
}

/** The modules of a QR code (error correction M) for `text`, as one SVG path. */
export function qrPath(text: string): { size: number; d: string } {
  const qr = qrcode(0, "M");
  qr.addData(text, "Byte");
  qr.make();
  const n = qr.getModuleCount();
  let d = "";
  for (let r = 0; r < n; r++) for (let c = 0; c < n; c++) if (qr.isDark(r, c)) d += `M${c} ${r}h1v1h-1z`;
  return { size: n, d };
}

/** A QR code drawn as SVG (a quiet zone of 2 modules round it). */
export function QrCode({ text, label }: { text: string; label: string }) {
  const { size, d } = qrPath(text);
  return (
    <svg className="od-qr" viewBox={`-2 -2 ${size + 4} ${size + 4}`} role="img" aria-label={label} shapeRendering="crispEdges">
      <path d={d} />
    </svg>
  );
}
