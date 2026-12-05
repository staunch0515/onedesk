/**
 * “Check a document…” (readable-letter design §3.3, §8.1, D597): the check page that comes with OneDesk — the same file
 * as the one in the public specification, byte for byte — opened in the window, offline. It reads the PDF in place;
 * nothing is kept and nothing is sent.
 */
import { Dialog, EmbeddedPage } from "../../design";
import { useI18n } from "../i18n";
import checkPageUrl from "../../../docs/book-spec/check/onedesk-check.html?url";

export function CheckPageDialog({ open, onClose }: { open: boolean; onClose: () => void }) {
  const { t } = useI18n();
  if (!open) return null;
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()} title={t("checkPage.title")} description={t("checkPage.lead")} size="lg" closeLabel={t("common.close")}>
      <EmbeddedPage src={checkPageUrl} title={t("checkPage.title")} />
    </Dialog>
  );
}
