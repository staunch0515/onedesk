/**
 * Stage 4.5b (D562): a running action asks the person (`run.ask`) — a user name and password typed once, a one-time
 * verification code, or an external system's sign-in page to open in a new tab. Secret values go back to the kernel
 * only; the plugin never sees them. `run.askClosed` takes the question away (the sign-in page came back, the run
 * ended or gave up waiting).
 */
import { useEffect, useState } from "react";
import { Button, Dialog, FormField, Input, Pane, Text } from "../../design";
import { useI18n } from "../i18n";
import type { RunAsk } from "../protocol/generated";
import { useWorkbench } from "../state/context";

export function RunAskDialog() {
  const { client, actions } = useWorkbench();
  const { t, tx } = useI18n();
  const [asks, setAsks] = useState<RunAsk[]>([]);
  const [values, setValues] = useState<Record<string, string>>({});
  const [opened, setOpened] = useState(false);

  useEffect(() => {
    const offAsk = client.events.subscribe("run.ask", (_topic, payload) => {
      const a = payload as RunAsk | undefined;
      if (a && typeof a.id === "string") setAsks((list) => [...list.filter((x) => x.id !== a.id), a]);
    });
    const offClosed = client.events.subscribe("run.askClosed", (_topic, payload) => {
      const id = (payload as { id?: string } | undefined)?.id;
      setAsks((list) => list.filter((x) => x.id !== id));
    });
    return () => {
      offAsk();
      offClosed();
    };
  }, [client]);

  const ask = asks[0];
  useEffect(() => {
    setValues({});
    setOpened(false);
  }, [ask?.id]);
  if (!ask) return null;

  const done = (answer: Record<string, string> | null) => {
    setAsks((list) => list.filter((x) => x.id !== ask.id));
    void client.run.answer?.(ask.id, answer ?? undefined).catch(actions.fail);
  };
  const complete = ask.fields.every((f) => (values[f.name] ?? "").length > 0);

  // An external system's own sign-in page: opened by the person's click (a browser lets a click open a tab).
  if (ask.url) {
    return (
      <Dialog
        open
        title={tx(ask.title)}
        description={t("runAsk.signInLead")}
        dismissible={false}
        footer={
          <>
            <Button onClick={() => done(null)}>{t("common.cancel")}</Button>
            <Button
              variant="primary"
              icon="external-link"
              onClick={() => {
                window.open(ask.url, "_blank", "noopener");
                setOpened(true);
              }}
            >
              {t("runAsk.openSignIn")}
            </Button>
          </>
        }
      >
        {opened && <Text tone="muted">{t("runAsk.waitingSignIn")}</Text>}
      </Dialog>
    );
  }

  return (
    <Dialog
      open
      title={tx(ask.title)}
      description={ask.message ? tx(ask.message) : undefined}
      dismissible={false}
      footer={
        <>
          <Button onClick={() => done(null)}>{t("common.cancel")}</Button>
          <Button variant="primary" disabled={!complete} onClick={() => done(values)}>
            {t("runAsk.continue")}
          </Button>
        </>
      }
    >
      <Pane gap="md">
          {ask.fields.map((f, i) => (
            <FormField key={f.name} label={tx(f.label)}>
              <Input
                autoFocus={i === 0}
                type={f.kind === "password" || (f.secret && f.kind !== "code") ? "password" : "text"}
                inputMode={f.kind === "code" ? "numeric" : undefined}
                autoComplete={f.kind === "code" ? "one-time-code" : f.kind === "password" ? "current-password" : "off"}
                value={values[f.name] ?? ""}
                onChange={(e) => setValues((v) => ({ ...v, [f.name]: e.target.value }))}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && complete) done(values);
                }}
              />
            </FormField>
          ))}
          {ask.fields.some((f) => f.secret) && <Text tone="muted" size="sm">{t("runAsk.secretNote")}</Text>}
      </Pane>
    </Dialog>
  );
}
