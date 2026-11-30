import { useState, type ReactNode } from "react";
import { Button, Dialog, useToast } from "../../design";
import { useI18n } from "../i18n";
import { useWorkbench } from "../state/context";

/** Bytes in words (KB, MB, GB; 1024 each). */
export function sizeText(bytes: number): string {
  const units = ["B", "KB", "MB", "GB"];
  let n = bytes;
  let i = 0;
  while (n >= 1024 && i < units.length - 1) {
    n /= 1024;
    i += 1;
  }
  return `${i === 0 ? Math.round(n) : n.toFixed(n < 10 ? 1 : 0)} ${units[i]}`;
}

type Plan = { resource?: string; revisions: number; bytes: number };

/**
 * Stage 4 §18.1: tidying the history, counted first and done only after the user agrees. `start()` for the whole
 * workspace, `start(id)` for one page; `dialog` goes somewhere in the page.
 */
export function useTidyHistory(): { start: (resource?: string) => void; dialog: ReactNode; available: boolean } {
  const { client, actions } = useWorkbench();
  const { t } = useI18n();
  const { toast } = useToast();
  const [plan, setPlan] = useState<Plan | null>(null);
  const offsetMinutes = new Date().getTimezoneOffset();
  const retention = client.retention;
  const start = (resource?: string) => {
    if (!retention) return;
    retention.tidy({ resource, offsetMinutes }).then((r) => setPlan({ resource, revisions: r.revisions, bytes: r.bytes }), actions.fail);
  };
  const apply = () => {
    if (!retention || !plan) return;
    const p = plan;
    setPlan(null);
    retention.tidy({ resource: p.resource, offsetMinutes, apply: true }).then((r) => toast({ tone: "success", title: t("tidy.done", { count: r.revisions }) }), actions.fail);
  };
  const dialog = (
    <Dialog
      open={plan !== null}
      onOpenChange={(open) => !open && setPlan(null)}
      size="sm"
      title={t("tidy.title")}
      description={plan && plan.revisions > 0 ? t("tidy.body", { count: plan.revisions, size: sizeText(plan.bytes) }) : t("tidy.nothing")}
      footer={
        plan && plan.revisions > 0 ? (
          <>
            <Button onClick={() => setPlan(null)}>{t("common.cancel")}</Button>
            <Button variant="danger" onClick={apply}>
              {t("tidy.confirm")}
            </Button>
          </>
        ) : (
          <Button onClick={() => setPlan(null)}>{t("common.close")}</Button>
        )
      }
    />
  );
  return { start, dialog, available: !!retention };
}
