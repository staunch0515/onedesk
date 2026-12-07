import { useEffect, useState } from "react";
import { FormField, Pane, Section, Select } from "../../design";
import { useI18n } from "../i18n";
import { useWorkbench } from "../state/context";

/**
 * Stage 6.5 §8.2 (D699): what is done with a letter someone not in the contacts put into a mailbox (`letters.strangers`):
 * it waits in the inbox for the user to look at (the default), or it is not taken at all.
 */
export function StrangersSection() {
  const { client, actions } = useWorkbench();
  const { t } = useI18n();
  const [value, setValue] = useState<string | null>(null);
  useEffect(() => {
    if (!client.contact) return;
    void client.workspace.getConfig("letters.strangers").then((v) => setValue(v || "ask"), () => setValue("ask"));
  }, [client]);
  if (!client.contact || value === null) return null;
  const set = (v: string) => client.workspace.setConfig("letters.strangers", v).then(() => setValue(v), actions.fail);
  return (
    <Section title={t("strangers.title")} description={t("strangers.help")}>
      <Pane direction="row" gap="md" wrap>
        <FormField label={t("strangers.label")}>
          <Select
            aria-label={t("strangers.label")}
            value={value}
            onValueChange={(v) => void set(v)}
            options={(["ask", "refuse"] as const).map((v) => ({ value: v, label: t(`strangers.${v}`) }))}
          />
        </FormField>
      </Pane>
    </Section>
  );
}
