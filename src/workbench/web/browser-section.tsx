/**
 * "This browser" in My identity on the web version (stage 4.5 §8.3): which identity and device this is, sign out,
 * whether the browser promised to keep the site's data, the browsers that open the key file, and its passphrase.
 */
import { useEffect, useState } from "react";
import { Banner, Button, FormField, Input, KeyValueList, Pane, Section, Table, Text, type TableColumn } from "../../design";
import { useI18n } from "../i18n";
import { logOut, session, setPassphrase, type SessionInfo } from "./web-host";

type BrowserRow = SessionInfo["browsers"][number];

export function WebBrowserSection() {
  const { t, dateTime } = useI18n();
  const [info, setInfo] = useState<SessionInfo | null>(null);
  const [kept, setKept] = useState(true);
  const [pass, setPass] = useState("");
  const [busy, setBusy] = useState(false);
  const reload = () => void session().then(setInfo);
  useEffect(() => {
    reload();
    void navigator.storage?.persisted?.().then(setKept).catch(() => undefined);
  }, []);

  const columns: TableColumn<BrowserRow>[] = [
    { key: "device", header: t("web.browser.device"), render: (b) => <Text mono size="sm">{b.device}{b.this ? ` · ${t("web.browser.this")}` : ""}</Text> },
    { key: "since", header: t("web.browser.since"), width: "md", render: (b) => dateTime(b.since) },
  ];

  const save = async (value: string | null) => {
    setBusy(true);
    await setPassphrase(value);
    setPass("");
    setBusy(false);
    reload();
  };

  return (
    <>
      <Section
        title={t("web.browser.title")}
        description={t("web.browser.hint")}
        actions={
          <Button icon="log-out" onClick={() => void logOut().then(() => window.location.reload())}>
            {t("web.browser.signOut")}
          </Button>
        }
      >
        <Pane gap="md">
          {!kept && <Banner tone="warning">{t("web.browser.notKept")}</Banner>}
          {info && (
            <KeyValueList
              items={[
                { key: "number", label: t("web.browser.number"), value: <Text mono>{info.number}</Text> },
                { key: "device", label: t("web.browser.device"), value: <Text mono size="sm">{info.device}</Text> },
              ]}
            />
          )}
        </Pane>
      </Section>
      <Section title={t("web.browser.others")}>
        <Table columns={columns} rows={info?.browsers ?? []} getRowKey={(b) => b.device} />
      </Section>
      <Section title={t("web.browser.passphrase")} description={t("web.browser.passphraseHint")}>
        <Pane gap="md">
          {info?.passphrase && <Text tone="success">{t("web.browser.passphraseSet")}</Text>}
          <FormField label={t("web.browser.passphraseNew")} error={pass && pass.length < 12 ? t("web.browser.passphraseShort") : undefined}>
            <Input type="password" value={pass} onChange={(e) => setPass(e.target.value)} autoComplete="new-password" />
          </FormField>
          <Pane direction="row" gap="sm">
            <Button variant="primary" disabled={busy || pass.length < 12} onClick={() => void save(pass)}>
              {t("web.browser.passphraseSave")}
            </Button>
            {info?.passphrase && (
              <Button variant="danger" disabled={busy} onClick={() => void save(null)}>
                {t("web.browser.passphraseRemove")}
              </Button>
            )}
          </Pane>
        </Pane>
      </Section>
    </>
  );
}
