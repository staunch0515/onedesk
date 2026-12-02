/**
 * The web version's sign-in page (stage 4.5 §8.2, §8.3): shown before the workbench when the page comes from a host
 * (`onedesk-server`) and there is no session. This browser becomes one of the person's devices: their computer
 * approves it once, or they use the recovery card here; after that it signs in by itself with its own key.
 */
import { useEffect, useRef, useState } from "react";
import { Banner, Button, FormField, Input, LoadingState, Pane, SignInCode, SignInFrame, Text, Textarea, ThemeProvider } from "../../design";
import { I18nProvider, useI18n, type MessageKey } from "../i18n";
import { DEMO_LANGUAGES } from "../i18n/lang-files";
import { browserName, forgetDevice, loadDevice, makeDevice, type StoredDevice } from "./device-store";
import { canonicalNumber } from "./identity";
import { admitted, askToJoin, logIn, recover, refused, type HostInfo, type HostRefusal } from "./web-host";

type Step =
  | { kind: "checking" }
  | { kind: "start"; again: boolean }
  | { kind: "waiting"; check: string; device: StoredDevice }
  | { kind: "recovery"; device: StoredDevice }
  | { kind: "unlock"; device: StoredDevice; passphrase: boolean };

/** Remembers that this browser had a device, so a later visit with the keys gone says so (§8.3). */
const HAD = "onedesk.web.hadDevice";
function hadDevice(): string | null {
  try {
    return localStorage.getItem(HAD);
  } catch {
    return null;
  }
}
function rememberDevice(number: string) {
  try {
    localStorage.setItem(HAD, number);
  } catch {
    /* private mode */
  }
}

export function SignInPage({ host, onSignedIn }: { host: HostInfo; onSignedIn: () => void }) {
  const { t } = useI18n();
  const [step, setStep] = useState<Step>({ kind: "checking" });
  const [number, setNumber] = useState(hadDevice() ?? "");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [code, setCode] = useState("");
  const [passphrase, setPassphrase] = useState("");

  const say = (r: HostRefusal | { error: string; group?: number }) => {
    const known: Record<string, MessageKey> = {
      notAdmitted: "web.error.notAdmitted",
      unknownNumber: "web.error.unknownNumber",
      deviceNotOnCard: "web.error.deviceNotOnCard",
      badUnlock: "web.error.badUnlock",
      wrongPassphrase: "web.error.wrongPassphrase",
      tooMany: "web.error.tooMany",
      hostUnreachable: "web.error.hostUnreachable",
      registryUnreachable: "web.error.registryUnreachable",
      challengeExpired: "web.error.challengeExpired",
      badCard: "web.error.badCard",
      notMine: "web.signIn.notMine",
      length: "web.signIn.recoveryLength",
      group: "web.signIn.recoveryGroup",
      badNumber: "web.signIn.badNumber",
    };
    const key = known[r.error];
    setError(key ? t(key, { admin: host.admin || host.name, group: "group" in r ? (r.group ?? "") : "" }) : t("web.error.other", { code: r.error }));
  };

  /** Signs in with the device; on success the workbench takes over. */
  const enter = async (d: StoredDevice, extra: { passphrase?: string; reset?: boolean } = {}) => {
    const r = await logIn(d, host, extra);
    if (!refused(r)) {
      rememberDevice(d.number);
      // Ask the browser to keep this site's data (§8.3); a refusal is shown in My identity.
      void navigator.storage?.persist?.().catch(() => false);
      onSignedIn();
      return;
    }
    if (r.error === "needUnlock") return setStep({ kind: "unlock", device: d, passphrase: Boolean(r.passphrase) });
    if (r.error === "deviceNotOnCard") {
      setStep({ kind: "start", again: false });
      return say(r);
    }
    say(r);
    if (step.kind === "checking") setStep({ kind: "start", again: false });
  };

  // On opening: a browser that already has its keys signs in by itself.
  useEffect(() => {
    void (async () => {
      const d = await loadDevice();
      if (d) {
        setNumber(d.number);
        await enter(d);
      } else setStep({ kind: "start", again: hadDevice() !== null });
    })();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // While the computer has not approved yet: look every few seconds.
  const polling = useRef(0);
  useEffect(() => {
    if (step.kind !== "waiting") return;
    const run = ++polling.current;
    const id = window.setInterval(() => {
      void admitted(step.device).then((ok) => {
        if (ok && run === polling.current) {
          window.clearInterval(id);
          void enter(step.device);
        }
      });
    }, 3000);
    return () => window.clearInterval(id);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [step]);

  /** Fresh keys for the number typed (the old ones, if any, belong to another number or were never approved). */
  const device = async (): Promise<StoredDevice | null> => {
    const n = canonicalNumber(number);
    if (!n) {
      setError(t("web.signIn.badNumber"));
      return null;
    }
    const old = await loadDevice();
    if (old && old.number === n) return old;
    if (old) await forgetDevice();
    return makeDevice(n, browserName());
  };

  const act = (f: () => Promise<void>) => async () => {
    setBusy(true);
    setError(null);
    try {
      await f();
    } finally {
      setBusy(false);
    }
  };

  const ask = act(async () => {
    const d = await device();
    if (!d) return;
    const r = await askToJoin(d);
    if (refused(r)) return say(r);
    setStep({ kind: "waiting", check: r.check, device: d });
  });

  const useRecovery = act(async () => {
    const d = await device();
    if (d) setStep({ kind: "recovery", device: d });
  });

  const foot = (
    <Pane gap="sm">
      {host.admin && <Text size="sm" tone="muted">{t("web.signIn.foot", { host: host.name, admin: host.admin })}</Text>}
      <Text size="sm" tone="muted">{t("web.signIn.footKeys")}</Text>
    </Pane>
  );
  const errorBanner = error && <Banner tone="danger">{error}</Banner>;

  if (step.kind === "checking") return <SignInFrame title={t("web.signIn.title", { host: host.name })} foot={foot}><LoadingState layout="inline" label={t("web.signIn.signingIn")} /></SignInFrame>;

  if (step.kind === "waiting")
    return (
      <SignInFrame title={t("web.signIn.waitTitle")} lead={t("web.signIn.waitLead", { name: step.device.name })} foot={foot}>
        <SignInCode>{step.check}</SignInCode>
        {errorBanner}
        <LoadingState layout="inline" label={t("web.signIn.waiting")} />
        <Pane direction="row" gap="sm">
          <Button onClick={() => setStep({ kind: "start", again: false })}>{t("web.signIn.back")}</Button>
        </Pane>
      </SignInFrame>
    );

  if (step.kind === "recovery")
    return (
      <SignInFrame title={t("web.signIn.recoveryTitle")} lead={t("web.signIn.recoveryLead")} foot={foot}>
        <FormField label={t("web.signIn.recoveryField")}>
          <Textarea value={code} onChange={(e) => setCode(e.target.value)} rows={4} spellCheck={false} autoComplete="off" />
        </FormField>
        {errorBanner}
        <Pane direction="row" gap="sm">
          <Button
            variant="primary"
            disabled={busy || !code.trim()}
            onClick={act(async () => {
              const r = await recover(step.device, code);
              if ("admitted" in r) {
                setCode("");
                await enter(step.device);
              } else say(r);
            })}
          >
            {t("web.signIn.recoverySubmit")}
          </Button>
          <Button onClick={() => setStep({ kind: "start", again: false })}>{t("web.signIn.back")}</Button>
        </Pane>
      </SignInFrame>
    );

  if (step.kind === "unlock")
    return (
      <SignInFrame title={t("web.signIn.unlockTitle")} lead={t("web.signIn.unlockLead")} foot={foot}>
        {step.passphrase && (
          <>
            <FormField label={t("web.signIn.passphrase")}>
              <Input type="password" value={passphrase} onChange={(e) => setPassphrase(e.target.value)} autoComplete="current-password" />
            </FormField>
            <Pane direction="row" gap="sm">
              <Button variant="primary" disabled={busy || !passphrase} onClick={act(() => enter(step.device, { passphrase }))}>
                {t("web.signIn.open")}
              </Button>
            </Pane>
          </>
        )}
        {errorBanner}
        <Text size="sm" tone="muted">{t("web.signIn.resetLead")}</Text>
        <Pane direction="row" gap="sm">
          <Button variant="danger" disabled={busy} onClick={act(() => enter(step.device, { reset: true }))}>
            {t("web.signIn.reset")}
          </Button>
        </Pane>
      </SignInFrame>
    );

  return (
    <SignInFrame title={t("web.signIn.title", { host: host.name })} lead={t("web.signIn.lead")} foot={foot}>
      {step.again && (
        <Banner tone="warning" title={t("web.signIn.again")}>
          {t("web.signIn.againLead")}
        </Banner>
      )}
      <FormField label={t("web.signIn.number")} description={t("web.signIn.numberHint")}>
        <Input value={number} onChange={(e) => setNumber(e.target.value)} mono autoComplete="username" placeholder="ABCD-2345" />
      </FormField>
      {errorBanner}
      <Pane direction="row" gap="sm" wrap>
        <Button variant="primary" icon="laptop" disabled={busy || !number.trim()} onClick={ask}>
          {t("web.signIn.askComputer")}
        </Button>
        <Button icon="key-round" disabled={busy || !number.trim()} onClick={useRecovery}>
          {t("web.signIn.useRecovery")}
        </Button>
      </Pane>
    </SignInFrame>
  );
}

/** The sign-in page with what it needs around it: the theme and the browser's language (no kernel yet). */
export function SignInRoot({ host, onSignedIn }: { host: HostInfo; onSignedIn: () => void }) {
  const wanted = navigator.language;
  const lang = DEMO_LANGUAGES.find((l) => l.locale === wanted) ?? DEMO_LANGUAGES.find((l) => l.locale.split("-")[0] === wanted.split("-")[0]);
  return (
    <ThemeProvider>
      <I18nProvider locale={lang?.locale ?? "en-US"} texts={lang?.texts} builtin={lang?.builtin ?? true}>
        <SignInPage host={host} onSignedIn={onSignedIn} />
      </I18nProvider>
    </ThemeProvider>
  );
}
