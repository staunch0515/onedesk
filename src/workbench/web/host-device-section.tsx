/**
 * "This host signs for you" in My identity on the web version (stage 4.5 §8.4): the host is one more device of the
 * person, approved once by their computer like any other and revocable on its own. Its device key lives in the key
 * file, so it signs only while the key file is open (the person is signed in); what needs signing waits until then.
 */
import { useCallback, useEffect, useState } from "react";
import type { AppIdentity } from "../protocol/generated";
import { Banner, Button, KeyValueList, Pane, Section, Text } from "../../design";
import { useI18n } from "../i18n";
import { useWorkbench } from "../state/context";
import { session, webHost } from "./web-host";

export function HostDeviceSection() {
  const { client, actions } = useWorkbench();
  const { t, dateTime } = useI18n();
  const [me, setMe] = useState<AppIdentity | null>(null);
  const [check, setCheck] = useState<string | null>(null);
  const [expired, setExpired] = useState(false);
  const reload = useCallback(() => void client.identity?.get().then(setMe, actions.fail), [client, actions]);
  useEffect(reload, [reload]);

  const waiting = !!me?.waiting && !me.person;
  useEffect(() => {
    if (!waiting) return;
    let stop = false;
    const timer = setInterval(() => {
      void client.identity?.loginPoll().then(
        (a) => {
          if (!stop && a.person) {
            setCheck(null);
            reload();
          }
        },
        (e) => {
          if ((e as { params?: Record<string, string> })?.params?.reason === "loginExpired") setExpired(true);
        },
      );
    }, 3000);
    return () => {
      stop = true;
      clearInterval(timer);
    };
  }, [client, waiting, reload]);

  const start = async () => {
    const s = await session();
    if (!s || !client.identity) return;
    setExpired(false);
    const r = await client.identity.loginStart(s.number, t("web.hostDevice.deviceName", { host: webHost()?.name ?? "" })).catch((e) => {
      actions.fail(e);
      return null;
    });
    if (r) {
      setCheck(r.check);
      reload();
    }
  };
  const cancel = () => void client.identity?.loginCancel().then(() => (setCheck(null), reload()), actions.fail);

  const device = me?.person ? me.thisDevice : undefined;
  return (
    <Section title={t("web.hostDevice.title")} description={t("web.hostDevice.hint")}>
      <Pane gap="md">
        {me?.revoked ? (
          <Banner tone="warning">{t("web.hostDevice.revoked")}</Banner>
        ) : device ? (
          <>
            <KeyValueList
              items={[
                { key: "name", label: t("web.hostDevice.name"), value: device.name },
                { key: "id", label: t("web.hostDevice.id"), value: <Text mono size="sm">{device.id}</Text> },
                { key: "since", label: t("web.hostDevice.since"), value: dateTime(device.since) },
              ]}
            />
            <Text tone="muted">{t("web.hostDevice.onlyOpen")}</Text>
          </>
        ) : waiting ? (
          <>
            <Text>{expired ? t("web.hostDevice.expired") : t("web.hostDevice.waiting")}</Text>
            {check && (
              <Text size="xl" mono weight="semibold">
                {check}
              </Text>
            )}
            <Pane direction="row" gap="sm">
              <Button onClick={cancel}>{t("web.hostDevice.cancel")}</Button>
            </Pane>
          </>
        ) : (
          <>
            <Text tone="muted">{t("web.hostDevice.why")}</Text>
            <Pane direction="row" gap="sm">
              <Button variant="primary" icon="key-round" onClick={() => void start()}>
                {t("web.hostDevice.start")}
              </Button>
            </Pane>
          </>
        )}
      </Pane>
    </Section>
  );
}
