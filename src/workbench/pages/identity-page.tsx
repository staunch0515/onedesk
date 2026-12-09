import { useEffect, useMemo, useState, type ReactNode } from "react";
import { Badge, Banner, Button, Checkbox, Dialog, DropdownMenu, FormField, IconButton, Input, LoadingState, Pane, Section, Select, Switch, Table, Text, type MenuEntry, type TableColumn } from "../../design";
import { useI18n } from "../i18n";
import type { OrgMember, PageDescriptor, Resource } from "../protocol";
import type { AppIdentity, DeviceInfo, LoginRequest, PendingRootKey, RecoveryCard, SignedBy } from "../protocol/generated";
import { useQuery, useWorkbench } from "../state/context";
import type { TabState } from "../state/store";
import { Frame } from "../parts/frame";
import { WebBrowserSection } from "../web/browser-section";
import { HostDeviceSection } from "../web/host-device-section";
import { webHost } from "../web/web-host";

export const IDENTITY_TARGET = "shell:identity";

/** The frame wants a descriptor; this page belongs to the shell, so it makes its own. */
export function identityDescriptor(title: string): PageDescriptor {
  return { target: IDENTITY_TARGET, title, icon: "fingerprint", found: true, state: "ok", breadcrumb: [{ label: title, icon: "fingerprint" }], page: "view", view: [], actions: [], resultTabs: [], usesEnv: false, hasInfo: false, readOnly: false, recompute: false, values: {}, autosave: false } as PageDescriptor;
}

type T = ReturnType<typeof useI18n>["t"];

/** Who signed, in words: oneself, a contact (checked or not), or someone not in the contacts; stage 2: on which
 * computer, who did it in an organisation's name, and whether that computer was revoked later. */
export function signedByText(t: T, s: SignedBy): string {
  const who =
    s.known === "self" ? t("identity.bySelf", { name: s.name }) : s.known === "checked" ? t("identity.byChecked", { name: s.name }) : s.known === "unchecked" ? t("identity.byUnchecked", { name: s.name }) : t("identity.byUnknown", { name: s.name });
  const parts = [who];
  if (s.via) parts.push(t("identity.via", { name: s.via }));
  if (s.deviceName) parts.push(s.deviceName);
  const text = parts.join(" · ");
  return s.mark === "revokedLater" ? `${text} — ${t("identity.revokedLater")}` : text;
}

/** A file path: the system dialog when there is one, else typed (the browser preview). */
function PathAsk({ open, title, onPath, onClose }: { open: boolean; title: string; onPath: (path: string) => void; onClose: () => void }) {
  const { t } = useI18n();
  const [path, setPath] = useState("");
  return (
    <Dialog
      open={open}
      onOpenChange={(o) => !o && onClose()}
      size="sm"
      title={title}
      footer={
        <>
          <Button onClick={onClose}>{t("common.cancel")}</Button>
          <Button variant="primary" disabled={!path.trim().startsWith("/")} onClick={() => onPath(path.trim())}>
            {t("identity.use")}
          </Button>
        </>
      }
    >
      <FormField label={t("identity.path")}>
        <Input value={path} onChange={(e) => setPath(e.target.value)} placeholder="/Users/…/card.odid" />
      </FormField>
    </Dialog>
  );
}

/** Asks for a path to write `name` to: the save dialog, else typed. */
function useSavePath(): { ask: (name: string, then: (path: string) => void) => void; dialog: ReactNode } {
  const { client } = useWorkbench();
  const { t } = useI18n();
  const [pending, setPending] = useState<((path: string) => void) | null>(null);
  const ask = (name: string, then: (path: string) => void) => {
    const pick = client.platform?.pickSaveFile;
    if (pick) void pick(name).then((p) => p && then(p));
    else setPending(() => then);
  };
  return {
    ask,
    dialog: (
      <PathAsk
        open={pending !== null}
        title={t("identity.saveTo")}
        onClose={() => setPending(null)}
        onPath={(p) => {
          pending?.(p);
          setPending(null);
        }}
      />
    ),
  };
}

/** Imports an identity card: the open dialog, else typed; then opens the contact (asking about a key change first). */
export function useImportCard(): { start: () => void; dialog: ReactNode } {
  const { client, actions } = useWorkbench();
  const { t } = useI18n();
  const [asking, setAsking] = useState(false);
  const rotation = useRotationAsk();
  const go = (path: string) =>
    client.contact
      ?.importCard(path)
      .then((r) => {
        if (r.rotated) rotation.ask(r.rotated, r.id);
        actions.open(`resource:${r.id}`);
      })
      .catch(actions.fail);
  return {
    start: () => {
      const pick = client.platform?.pickIdentityCard;
      if (pick)
        void pick().then((p) => {
          if (p) void go(p);
        });
      else setAsking(true);
    },
    dialog: (
      <>
        <PathAsk
          open={asking}
          title={t("identity.importCard")}
          onClose={() => setAsking(false)}
          onPath={(p) => {
            setAsking(false);
            void go(p);
          }}
        />
        {rotation.dialog}
      </>
    ),
  };
}

/** 身-14: a contact changed keys, with a proof from the old key — asked once. */
function useRotationAsk(): { ask: (r: { old: string; name: string; oldFingerprint: string; newFingerprint: string }, next: string) => void; dialog: ReactNode } {
  const { client, actions } = useWorkbench();
  const { t } = useI18n();
  const [pending, setPending] = useState<{ old: string; name: string; next: string } | null>(null);
  return {
    ask: (r, next) => setPending({ old: r.old, name: r.name, next }),
    dialog: (
      <Dialog
        open={pending !== null}
        onOpenChange={(o) => !o && setPending(null)}
        size="sm"
        title={t("contact.rotatedTitle", { name: pending?.name ?? "" })}
        description={t("contact.rotatedBody", { name: pending?.name ?? "" })}
        footer={
          <>
            <Button onClick={() => setPending(null)}>{t("contact.rotatedNo")}</Button>
            <Button
              variant="primary"
              onClick={() => {
                const p = pending;
                setPending(null);
                if (p) void client.contact?.confirmRotation(p.old, p.next).catch(actions.fail);
              }}
            >
              {t("contact.rotatedYes")}
            </Button>
          </>
        }
      />
    ),
  };
}

/** Two different groups to type back (1-based), not the same twice. */
function twoGroups(n: number): [number, number] {
  const a = 1 + Math.floor(Math.random() * n);
  let b = 1 + Math.floor(Math.random() * (n - 1));
  if (b >= a) b += 1;
  return a < b ? [a, b] : [b, a];
}

/** The recovery card (§9.2): shown, copied by hand, two groups typed back. `later`: may be put off. */
/** `cancel`: nothing has changed yet (a new key for 换身份证 or 升级), so it can be called off. */
function RecoveryDialog({ card, root, later, cancel, onDone, onClose }: { card: RecoveryCard | null; root?: string; later: boolean; cancel?: boolean; onDone: (answers: Array<[number, string]>) => void; onClose: () => void }) {
  const { client, actions } = useWorkbench();
  const { t, dateTime } = useI18n();
  const [step, setStep] = useState<"show" | "check">("show");
  const [answers, setAnswers] = useState<[string, string]>(["", ""]);
  const [wrong, setWrong] = useState(false);
  const pick = useMemo(() => twoGroups(card?.groups.length ?? 13), [card]);
  const save = useSavePath();
  useEffect(() => {
    setStep("show");
    setAnswers(["", ""]);
    setWrong(false);
  }, [card]);
  if (!card) return null;
  const norm = (s: string) => s.toUpperCase().replace(/[\s-]/g, "").replace(/[IL]/g, "1").replace(/O/g, "0");
  const check = () => {
    const ok = norm(answers[0]) === card.groups[pick[0] - 1] && norm(answers[1]) === card.groups[pick[1] - 1];
    setWrong(!ok);
    if (ok)
      onDone([
        [pick[0], answers[0]],
        [pick[1], answers[1]],
      ]);
  };
  const rows: string[][] = [];
  for (let i = 0; i < card.groups.length; i += 4) rows.push(card.groups.slice(i, i + 4));
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && (later || cancel) && onClose()}
      size="md"
      title={step === "show" ? t("recovery.title") : t("recovery.checkTitle")}
      description={step === "show" ? t("recovery.body") : t("recovery.checkBody", { a: pick[0], b: pick[1] })}
      footer={
        step === "show" ? (
          <>
            {later && <Button onClick={onClose}>{t("recovery.later")}</Button>}
            {cancel && <Button onClick={onClose}>{t("common.cancel")}</Button>}
            <Button
              icon="file-text"
              onClick={() => save.ask(t("recovery.fileName"), (p) => void client.identity?.recoveryExport(p, t("recovery.fileHead"), root ?? card.fingerprint).catch(actions.fail))}
            >
              {t("recovery.saveText")}
            </Button>
            <Button variant="primary" onClick={() => setStep("check")}>
              {t("recovery.copied")}
            </Button>
          </>
        ) : (
          <>
            <Button onClick={() => setStep("show")}>{t("recovery.back")}</Button>
            <Button variant="primary" disabled={!answers[0].trim() || !answers[1].trim()} onClick={check}>
              {t("recovery.check")}
            </Button>
          </>
        )
      }
    >
      {step === "show" ? (
        <Pane gap="md">
          <Pane gap="xs">
            <Text weight="semibold">{card.name}</Text>
            {card.number && <Text tone="muted">{t("identity.number")}: {card.number}</Text>}
            <Text mono size="sm">
              {card.fingerprint}
            </Text>
            <Text tone="muted" size="sm">
              {dateTime(card.madeAt)}
            </Text>
          </Pane>
          <Pane gap="xs">
            {rows.map((r, i) => (
              <Pane key={i} direction="row" gap="lg">
                {r.map((g, j) => (
                  // Numbered: the check asks for “group 10”, so nobody has to count (试用中数错过).
                  <Pane key={j} direction="row" gap="xs" align="center">
                    <Text tone="muted" size="sm" mono>
                      {i * 4 + j + 1}
                    </Text>
                    <Text mono size="lg">
                      {g}
                    </Text>
                  </Pane>
                ))}
              </Pane>
            ))}
          </Pane>
          <Banner tone="warning">{t("recovery.warning")}</Banner>
        </Pane>
      ) : (
        <Pane gap="md">
          <FormField label={t("recovery.group", { n: pick[0] })}>
            <Input value={answers[0]} onChange={(e) => setAnswers([e.target.value, answers[1]])} />
          </FormField>
          <FormField label={t("recovery.group", { n: pick[1] })}>
            <Input value={answers[1]} onChange={(e) => setAnswers([answers[0], e.target.value])} />
          </FormField>
          {wrong && <Banner tone="danger">{t("recovery.wrong")}</Banner>}
        </Pane>
      )}
      {save.dialog}
    </Dialog>
  );
}

/** Typing the 13 groups of a recovery code (with which group looks wrong). */
function CodeField({ value, onChange, problem }: { value: string; onChange: (v: string) => void; problem?: string }) {
  const { t } = useI18n();
  return (
    <FormField label={t("recovery.code")} description={problem ?? t("recovery.codeHint")}>
      <Input value={value} onChange={(e) => onChange(e.target.value)} placeholder="XXXXX XXXXX XXXXX …" />
    </FormField>
  );
}

function problemText(t: T, e: unknown): string | undefined {
  const p = (e as { params?: Record<string, string> })?.params;
  if (p?.reason === "badRecovery") return p.group ? t("recovery.groupWrong", { n: Number(p.group) }) : t("recovery.lengthWrong");
  return undefined;
}

/** Joining an identity already made elsewhere: by its number (another computer agrees) or with the recovery card. */
function JoinDialog({ open, onClose, onDone }: { open: boolean; onClose: () => void; onDone: (check?: string) => void }) {
  const { client, actions } = useWorkbench();
  const { t } = useI18n();
  const [mode, setMode] = useState<"number" | "code">("number");
  const [number, setNumber] = useState("");
  const [deviceName, setDeviceName] = useState(t("identity.defaultDevice"));
  const [code, setCode] = useState("");
  const [custodian, setCustodian] = useState(false);
  const [found, setFound] = useState<{ name: string; fingerprint: string } | null>(null);
  const [problem, setProblem] = useState<string | undefined>();
  const lookup = () => client.identity?.lookup(number).then((r) => setFound({ name: r.name, fingerprint: r.fingerprint }), actions.fail);
  const start = () => client.identity?.loginStart(number, deviceName).then((r) => onDone(r.check), actions.fail);
  const recover = () =>
    client.identity?.recoveryJoin({ code, custodian, deviceName, number: number || undefined }).then(
      () => onDone(),
      (e) => {
        const p = problemText(t, e);
        if (p) setProblem(p);
        else actions.fail(e);
      },
    );
  return (
    <Dialog
      open={open}
      onOpenChange={(o) => !o && onClose()}
      size="md"
      title={t("join.title")}
      footer={
        <>
          <Button onClick={onClose}>{t("common.cancel")}</Button>
          {mode === "number" ? (
            found ? (
              <Button variant="primary" onClick={() => void start()}>
                {t("join.itIs", { name: found.name })}
              </Button>
            ) : (
              <Button variant="primary" disabled={!number.trim() || !deviceName.trim()} onClick={() => void lookup()}>
                {t("join.login")}
              </Button>
            )
          ) : (
            <Button variant="primary" disabled={!code.trim() || !deviceName.trim()} onClick={() => void recover()}>
              {t("join.done")}
            </Button>
          )}
        </>
      }
    >
      <Pane gap="md">
        {mode === "number" ? (
          <>
            <FormField label={t("identity.number")} description={t("join.numberHint")}>
              <Input
                value={number}
                onChange={(e) => {
                  setNumber(e.target.value);
                  setFound(null);
                }}
                placeholder="XXXX-XXXX"
              />
            </FormField>
            <FormField label={t("join.deviceName")}>
              <Input value={deviceName} onChange={(e) => setDeviceName(e.target.value)} />
            </FormField>
            {found && (
              <Banner tone="info">
                {t("join.isIt", { name: found.name })} {found.fingerprint}
              </Banner>
            )}
            <Pane direction="row">
              <Button variant="ghost" icon="key-round" onClick={() => setMode("code")}>
                {t("join.useCode")}
              </Button>
            </Pane>
          </>
        ) : (
          <>
            <FormField label={t("identity.number")} description={t("join.numberOnCard")}>
              <Input value={number} onChange={(e) => setNumber(e.target.value)} placeholder="XXXX-XXXX" />
            </FormField>
            <CodeField
              value={code}
              onChange={(v) => {
                setCode(v);
                setProblem(undefined);
              }}
              problem={problem}
            />
            <FormField label={t("join.deviceName")}>
              <Input value={deviceName} onChange={(e) => setDeviceName(e.target.value)} />
            </FormField>
            <Checkbox checked={custodian} onCheckedChange={setCustodian} label={t("join.alsoAgree")} />
          </>
        )}
      </Pane>
    </Dialog>
  );
}

/** Waiting for another computer to agree (§1.2): the check code, asked again every few seconds. */
function Waiting({ check, onChanged }: { check: string | null; onChanged: () => void }) {
  const { client, actions } = useWorkbench();
  const { t } = useI18n();
  const [expired, setExpired] = useState(false);
  useEffect(() => {
    let stop = false;
    const tick = () =>
      client.identity?.loginPoll().then(
        (a) => {
          if (!stop && a.person) onChanged();
        },
        (e) => {
          if ((e as { params?: Record<string, string> })?.params?.reason === "loginExpired") setExpired(true);
        },
      );
    const timer = setInterval(() => void tick(), 3000);
    return () => {
      stop = true;
      clearInterval(timer);
    };
  }, [client, onChanged]);
  return (
    <Section title={t("waiting.title")} description={expired ? t("waiting.expired") : t("waiting.body")}>
      <Pane gap="md">
        {check && (
          <Text size="xl" mono weight="semibold">
            {check}
          </Text>
        )}
        <Pane direction="row" gap="sm">
          <Button onClick={() => void client.identity?.loginCancel().then(onChanged, actions.fail)}>{t("waiting.cancel")}</Button>
        </Pane>
      </Pane>
    </Section>
  );
}

/** A device that can agree: the new computers asking to log in, each checked by its code. */
function LoginRequests({ onChanged }: { onChanged: () => void }) {
  const { client, actions } = useWorkbench();
  const { t } = useI18n();
  const q = useQuery((c) => (c.identity ? c.identity.loginRequests() : Promise.resolve([] as LoginRequest[])), [], ["app.loginRequested", "app.identityChanged"]);
  const [asking, setAsking] = useState<LoginRequest | null>(null);
  const list = q.data ?? [];
  if (!list.length) return null;
  return (
    <Section title={t("approve.title")}>
      <Pane gap="sm">
        {list.map((r) => (
          <Pane key={r.device} direction="row" gap="sm" align="center">
            <Text weight="semibold">{r.name}</Text>
            <Button variant="primary" onClick={() => setAsking(r)}>
              {t("approve.look")}
            </Button>
          </Pane>
        ))}
      </Pane>
      <Dialog
        open={asking !== null}
        onOpenChange={(o) => !o && setAsking(null)}
        size="sm"
        title={t("approve.ask", { name: asking?.name ?? "" })}
        description={t("approve.body")}
        footer={
          <>
            <Button
              onClick={() => {
                const r = asking;
                setAsking(null);
                if (r) void client.identity?.loginReject(r.device).then(() => q.reload(), actions.fail);
              }}
            >
              {t("approve.notMe")}
            </Button>
            <Button
              variant="primary"
              onClick={() => {
                const r = asking;
                setAsking(null);
                if (r)
                  void client.identity?.loginApprove(r.device, r.check).then(() => {
                    q.reload();
                    onChanged();
                  }, actions.fail);
              }}
            >
              {t("approve.yes")}
            </Button>
          </>
        }
      >
        <Text size="xl" mono weight="semibold">
          {asking?.check}
        </Text>
      </Dialog>
    </Section>
  );
}

/** §6.7: revoking a computer — from now, or from the day it was lost. */
function RevokeDialog({ device, custodian, onClose, onDone }: { device: DeviceInfo | null; custodian: boolean; onClose: () => void; onDone: () => void }) {
  const { client, actions } = useWorkbench();
  const { t } = useI18n();
  const [from, setFrom] = useState<"now" | "day">("now");
  const [day, setDay] = useState("");
  const [reason, setReason] = useState("lost");
  const [code, setCode] = useState("");
  if (!device) return null;
  const at = from === "now" || !day ? Date.now() : new Date(`${day}T00:00:00`).getTime();
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      size="sm"
      title={t("revoke.title", { name: device.name })}
      description={t("revoke.body")}
      footer={
        <>
          <Button onClick={onClose}>{t("common.cancel")}</Button>
          <Button variant="danger" disabled={!custodian && !code.trim()} onClick={() => void client.identity?.revoke(device.id, at, reason, custodian ? undefined : code).then(onDone, actions.fail)}>
            {t("revoke.ok")}
          </Button>
        </>
      }
    >
      <Pane gap="md">
        <FormField label={t("revoke.from")}>
          <Select
            value={from}
            onValueChange={(v) => setFrom(v as "now" | "day")}
            options={[
              { value: "now", label: t("revoke.now") },
              { value: "day", label: t("revoke.day") },
            ]}
          />
        </FormField>
        {from === "day" && (
          <FormField label={t("revoke.date")}>
            <Input type="date" value={day} onChange={(e) => setDay(e.target.value)} />
          </FormField>
        )}
        <FormField label={t("revoke.reason")}>
          <Select
            value={reason}
            onValueChange={setReason}
            options={[
              { value: "lost", label: t("revoke.lost") },
              { value: "stolen", label: t("revoke.stolen") },
              { value: "retired", label: t("revoke.retired") },
            ]}
          />
        </FormField>
        {!custodian && <CodeField value={code} onChange={setCode} />}
      </Pane>
    </Dialog>
  );
}

/** 身-10 (§9.6): the identity from before becomes the person's — pick the key (when there are several), the name, then
 * the recovery card (must be copied). */
function UpgradeDialog({ open, legacyName, legacyOrg, onClose, onCard }: { open: boolean; legacyName: string; legacyOrg: string; onClose: () => void; onCard: (root: string, name: string, org: string, card: RecoveryCard) => void }) {
  const { client, actions } = useWorkbench();
  const { t } = useI18n();
  const plan = useQuery((c) => (open && c.identity ? c.identity.upgradePlan() : Promise.resolve(null)), [open], []);
  const [root, setRoot] = useState("");
  const [name, setName] = useState(legacyName);
  const [org, setOrg] = useState(legacyOrg);
  useEffect(() => {
    setName(legacyName);
    setOrg(legacyOrg);
  }, [legacyName, legacyOrg]);
  const keys = plan.data?.keys ?? [];
  useEffect(() => {
    if (!root && keys[0]) setRoot(keys[0].fingerprint);
  }, [keys, root]);
  const next = () =>
    client.identity?.upgradePrepare(root).then((c) => onCard(root, name.trim() || t("identity.defaultName"), org.trim(), { ...c, name: name.trim() }), actions.fail);
  return (
    <Dialog
      open={open}
      onOpenChange={(o) => !o && onClose()}
      size="md"
      title={t("upgrade.title")}
      description={t("upgrade.body")}
      footer={
        <>
          <Button onClick={onClose}>{t("upgrade.later")}</Button>
          <Button variant="primary" disabled={!root} onClick={() => void next()}>
            {t("upgrade.next")}
          </Button>
        </>
      }
    >
      <Pane gap="md">
        {keys.length > 1 && (
          <FormField label={t("upgrade.pick")} description={t("upgrade.pickHint")}>
            <Select value={root} onValueChange={setRoot} options={keys.map((k) => ({ value: k.fingerprint, label: `${k.fingerprint} — ${k.workspaces.join(t("org.join"))}` }))} />
          </FormField>
        )}
        <FormField label={t("identity.name")}>
          <Input value={name} onChange={(e) => setName(e.target.value)} />
        </FormField>
        <FormField label={t("identity.org")}>
          <Input value={org} onChange={(e) => setOrg(e.target.value)} />
        </FormField>
      </Pane>
    </Dialog>
  );
}

/** A recovery code typed for one action: this computer can agree from now on, or an organisation's seal comes here. */
function CodeDialog({ open, title, body, withNumber, onClose, onCode }: { open: boolean; title: string; body: string; withNumber?: boolean; onClose: () => void; onCode: (code: string, number: string) => Promise<unknown> | undefined }) {
  const { actions } = useWorkbench();
  const { t } = useI18n();
  const [code, setCode] = useState("");
  const [number, setNumber] = useState("");
  const [problem, setProblem] = useState<string | undefined>();
  return (
    <Dialog
      open={open}
      onOpenChange={(o) => !o && onClose()}
      size="sm"
      title={title}
      description={body}
      footer={
        <>
          <Button onClick={onClose}>{t("common.cancel")}</Button>
          <Button
            variant="primary"
            disabled={!code.trim() || (withNumber && !number.trim())}
            onClick={() =>
              void onCode(code, number)?.then(
                () => {
                  setCode("");
                  onClose();
                },
                (e) => {
                  const pr = problemText(t, e);
                  if (pr) setProblem(pr);
                  else actions.fail(e);
                },
              )
            }
          >
            {t("join.done")}
          </Button>
        </>
      }
    >
      <Pane gap="md">
        {withNumber && (
          <FormField label={t("identity.number")}>
            <Input value={number} onChange={(e) => setNumber(e.target.value)} placeholder="XXXX-XXXX" />
          </FormField>
        )}
        <CodeField
          value={code}
          onChange={(v) => {
            setCode(v);
            setProblem(undefined);
          }}
          problem={problem}
        />
      </Pane>
    </Dialog>
  );
}

const MAY = ["publish", "stamp", "letters", "attest", "books"] as const;

/** Stage 7 §13 (D740, D849): the members of an organisation whose seal is here — give one a membership (a title, what
 * they may do in its name, until when), hand it over as a file, revoke it. */
function OrgMembers({ org, name }: { org: string; name: string }) {
  const { client, actions } = useWorkbench();
  const { t, dateTime } = useI18n();
  const save = useSavePath();
  const [rows, setRows] = useState<OrgMember[]>([]);
  const [adding, setAdding] = useState(false);
  const [contacts, setContacts] = useState<Array<{ id: string; name: string }>>([]);
  const [contact, setContact] = useState("");
  const [title, setTitle] = useState("");
  const [may, setMay] = useState<string[]>(["books"]);
  const [until, setUntil] = useState("");
  const [revoking, setRevoking] = useState<OrgMember | null>(null);
  const [reason, setReason] = useState("");
  const reload = () => void client.identity?.orgMembers?.(org).then(setRows, actions.fail);
  useEffect(reload, [org]);
  const fileName = (m: { memberName: string; title: string }) => `${m.memberName}${m.title ? `-${m.title}` : ""} — ${name}.odmember.json`;
  const handOver = (m: { id: string; memberName: string; title: string }) => save.ask(fileName(m), (path) => void client.identity?.orgMemberExport?.(org, m.id, path).catch(actions.fail));
  const open = () => {
    void client.tree.children("contacts", null).then((p) => setContacts(p.nodes.map((n) => ({ id: n.key, name: typeof n.label === "string" ? n.label : n.key }))), actions.fail);
    setAdding(true);
  };
  const columns: TableColumn<OrgMember>[] = [
    { key: "name", header: t("orgMembers.member"), width: "sm", render: (m) => m.memberName },
    { key: "title", header: t("orgMembers.title"), width: "sm", render: (m) => m.title },
    { key: "may", header: t("orgMembers.may"), render: (m) => m.may.map((x) => t(`org.may.${x}` as "org.may.publish")).join(t("org.join")) },
    { key: "until", header: t("orgMembers.until"), width: "sm", render: (m) => (m.revokedAt != null ? t("orgMembers.revoked", { at: dateTime(m.revokedAt) }) : m.until != null ? dateTime(m.until) : t("orgMembers.noEnd")) },
    {
      key: "act",
      header: "",
      width: "lg",
      render: (m) =>
        m.revokedAt == null ? (
          <Pane direction="row" gap="xs">
            <Button size="sm" icon="download" onClick={() => handOver(m)}>
              {t("orgMembers.file")}
            </Button>
            <Button size="sm" variant="danger" onClick={() => setRevoking(m)}>
              {t("orgMembers.revoke")}
            </Button>
          </Pane>
        ) : null,
    },
  ];
  return (
    <Pane gap="sm">
      {rows.length > 0 && <Table columns={columns} rows={rows} getRowKey={(m) => m.id} isRowMuted={(m) => m.revokedAt != null} />}
      <Pane direction="row">
        <Button size="sm" icon="user-plus" onClick={open}>
          {t("orgMembers.add")}
        </Button>
      </Pane>
      <Dialog
        open={adding}
        onOpenChange={(o) => !o && setAdding(false)}
        size="sm"
        title={t("orgMembers.addTitle", { org: name })}
        description={t("orgMembers.addBody")}
        footer={
          <>
            <Button onClick={() => setAdding(false)}>{t("common.cancel")}</Button>
            <Button
              variant="primary"
              disabled={!contact || may.length === 0}
              onClick={() => {
                const u = until ? Date.parse(`${until}T23:59:59`) : undefined;
                void client.identity
                  ?.orgMemberIssue?.({ org, contact, title: title.trim(), may, ...(u ? { until: u } : {}) })
                  .then((r) => {
                    setAdding(false);
                    reload();
                    handOver({ id: r.id, memberName: contacts.find((c) => c.id === contact)?.name ?? "", title: title.trim() });
                  }, actions.fail);
              }}
            >
              {t("orgMembers.issue")}
            </Button>
          </>
        }
      >
        <FormField label={t("orgMembers.member")} description={contacts.length === 0 ? t("orgMembers.noContacts") : undefined}>
          <Select value={contact} onValueChange={setContact} options={contacts.map((c) => ({ value: c.id, label: c.name }))} />
        </FormField>
        <FormField label={t("orgMembers.title")}>
          <Input value={title} placeholder={t("orgMembers.titleHint")} onChange={(e) => setTitle(e.target.value)} />
        </FormField>
        <FormField label={t("orgMembers.may")}>
          <Pane gap="xs">
            {MAY.map((x) => (
              <Checkbox key={x} label={t(`org.may.${x}` as "org.may.publish")} checked={may.includes(x)} onCheckedChange={(c) => setMay(c ? [...may, x] : may.filter((y) => y !== x))} />
            ))}
          </Pane>
        </FormField>
        <FormField label={t("orgMembers.until")} description={t("orgMembers.untilHint")}>
          <Input type="date" value={until} onChange={(e) => setUntil(e.target.value)} />
        </FormField>
      </Dialog>
      <Dialog
        open={revoking !== null}
        onOpenChange={(o) => !o && setRevoking(null)}
        size="sm"
        title={t("orgMembers.revokeTitle", { name: revoking?.memberName ?? "" })}
        description={t("orgMembers.revokeBody")}
        footer={
          <>
            <Button onClick={() => setRevoking(null)}>{t("common.cancel")}</Button>
            <Button
              variant="danger"
              onClick={() => {
                const m = revoking!;
                setRevoking(null);
                void client.identity?.orgMemberRevoke?.(org, m.id, reason.trim()).then(setRows, actions.fail);
              }}
            >
              {t("orgMembers.revoke")}
            </Button>
          </>
        }
      >
        <FormField label={t("revoke.reason")}>
          <Input value={reason} onChange={(e) => setReason(e.target.value)} />
        </FormField>
      </Dialog>
      {save.dialog}
    </Pane>
  );
}

/** Stage 2 (§1.7): the person on this computer — claim one, log in, the recovery card, my computers, organisations. */
export function IdentityPage({ tab }: { tab: TabState }) {
  const { client, actions } = useWorkbench();
  const { t, dateTime } = useI18n();
  const q = useQuery((c) => (c.identity ? c.identity.get() : Promise.resolve(null as AppIdentity | null)), [], ["identity", "app.identityChanged"]);
  const ws = useQuery((c) => (c.identity ? c.identity.workspace() : Promise.resolve(null)), [], ["identity", "app.identityChanged"]);
  const [name, setName] = useState("");
  const [org, setOrg] = useState("");
  const [card, setCard] = useState<{ card: RecoveryCard; root?: string; later: boolean; cancel?: boolean; then: (a: Array<[number, string]>) => void } | null>(null);
  const [check, setCheck] = useState<string | null>(null);
  const [joining, setJoining] = useState(false);
  const [revoking, setRevoking] = useState<DeviceInfo | null>(null);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [orgName, setOrgName] = useState("");
  const [orgAsk, setOrgAsk] = useState(false);
  const [upgrading, setUpgrading] = useState(false);
  const [codeFor, setCodeFor] = useState<"custodian" | "org" | null>(null);
  const [rotating, setRotating] = useState(false);
  const [rotateReason, setRotateReason] = useState("suspected");
  const save = useSavePath();
  const importer = useImportCard();
  const [askMember, setAskMember] = useState(false);
  const takeFrom = (path: string) => void client.identity?.membershipAccept?.(path).then(reload, actions.fail);
  const takeMembership = () => {
    const pick = client.platform?.pickDocumentFile;
    if (pick)
      void pick().then((p) => {
        if (p) takeFrom(p);
      });
    else setAskMember(true);
  };
  const a = q.data;
  const p = a?.person;
  useEffect(() => {
    setName(p?.name ?? "");
    setOrg(p?.org ?? "");
  }, [p?.name, p?.org]);
  const reload = () => {
    q.reload();
    ws.reload();
  };
  const run = (x: Promise<unknown> | undefined) => x?.then(reload, actions.fail);
  const showCard = () =>
    client.identity?.recoveryCode().then(
      (c) =>
        setCard({
          card: c,
          later: true,
          then: (answers) => void client.identity?.recoveryConfirm(answers).then(() => {
            setCard(null);
            reload();
          }, actions.fail),
        }),
      actions.fail,
    );
  const create = () =>
    client.identity?.create({ name: name.trim(), org: org.trim(), deviceName: t("identity.defaultDevice") }).then(() => {
      reload();
      void showCard();
    }, actions.fail);
  const upgradeWith = (root: string, nm: string, og: string, c: RecoveryCard) => {
    setUpgrading(false);
    setCard({
      card: c,
      later: false,
      cancel: true,
      then: (answers) =>
        void client.identity!.upgrade({ root, name: nm, org: og, deviceName: t("identity.defaultDevice"), answers }).then(() => {
          setCard(null);
          reload();
        }, actions.fail),
    });
  };
  const rotate = async () => {
    setRotating(false);
    const c = await client.identity!.rotatePrepare();
    setCard({
      card: c,
      later: false,
      cancel: true,
      then: (answers) =>
        void client.identity!.rotate(rotateReason, answers).then(() => {
          setCard(null);
          reload();
        }, actions.fail),
    });
  };
  const descriptor = identityDescriptor(t("identity.title"));
  const deviceColumns: Array<TableColumn<DeviceInfo>> = [
    { key: "name", header: t("devices.name"), render: (d) => <Text weight={d.thisOne ? "semibold" : undefined}>{d.name}</Text> },
    { key: "since", header: t("devices.since"), width: "md", render: (d) => <Text tone="muted">{dateTime(d.since)}</Text> },
    {
      key: "state",
      header: t("devices.state"),
      width: "md",
      render: (d) => (
        <Pane direction="row" gap="xs">
          {d.thisOne && <Badge>{t("devices.thisOne")}</Badge>}
          {d.thisOne && p?.custodian && <Badge tone="success">{t("devices.canAgree")}</Badge>}
          {d.revokedAt != null && <Badge tone="danger">{t("devices.revoked")}</Badge>}
        </Pane>
      ),
    },
    {
      key: "menu",
      header: "",
      width: "xs",
      render: (d) => {
        const items: MenuEntry[] = d.thisOne
          ? p?.custodian
            ? [{ key: "leave", label: t("devices.leave"), onSelect: () => void run(client.identity?.custodianLeave()) }]
            : [{ key: "join", label: t("devices.join"), onSelect: () => setCodeFor("custodian") }]
          : d.revokedAt == null
            ? [{ key: "revoke", label: t("devices.revoke"), icon: "ban", onSelect: () => setRevoking(d) }]
            : [];
        return items.length ? <DropdownMenu align="end" items={items} trigger={<IconButton icon="ellipsis" size="sm" label={t("devices.more")} />} /> : null;
      },
    },
  ];

  return (
    <Frame tab={tab} descriptor={descriptor}>
      <Pane grow scroll pad="lg" gap="lg" width="form">
        {webHost() ? (
          // The web version (stage 4.5 §8.3): the browser is the device; the identity itself is managed on a computer.
          <>
            <WebBrowserSection />
            <HostDeviceSection />
          </>
        ) : a === undefined || a === null ? (
          <LoadingState layout="inline" label={t("common.loading")} />
        ) : a.waiting ? (
          <Waiting check={check} onChanged={reload} />
        ) : !p ? (
          <>
            {a.upgrade && (
              <Banner tone="info" title={t("upgrade.title")} actions={<Button variant="primary" onClick={() => setUpgrading(true)}>{t("upgrade.start")}</Button>}>
                {t("upgrade.body")}
              </Banner>
            )}
            <Section title={t("identity.none")} description={t("identity.noneHint")}>
              <Pane gap="md">
                <FormField label={t("identity.name")}>
                  <Input value={name} onChange={(e) => setName(e.target.value)} />
                </FormField>
                <FormField label={t("identity.org")}>
                  <Input value={org} onChange={(e) => setOrg(e.target.value)} />
                </FormField>
                <Pane direction="row" gap="sm">
                  <Button variant="primary" icon="fingerprint" disabled={!name.trim()} onClick={() => void create()}>
                    {t("identity.create")}
                  </Button>
                  <Button icon="log-in" onClick={() => setJoining(true)}>
                    {t("identity.join")}
                  </Button>
                </Pane>
              </Pane>
            </Section>
          </>
        ) : (
          <>
            {a.revoked && <Banner tone="danger">{t("identity.thisRevoked")}</Banner>}
            {!p.recoveryConfirmed && p.custodian && (
              <Banner tone="warning" actions={<Button onClick={() => void showCard()}>{t("recovery.copyNow")}</Button>}>
                {t("recovery.notCopied")}
              </Banner>
            )}
            {ws.data?.legacy && !ws.data.ownerIsMe && ws.data.owner && <Banner tone="info">{t("identity.notMine", { name: ws.data.legacy.name })}</Banner>}
            <Section
              title={t("identity.mine")}
              description={t("identity.mineHint")}
              actions={
                <DropdownMenu
                  align="end"
                  items={[
                    ...(p.custodian ? [{ key: "rotate", label: t("rotate.menu"), icon: "refresh-cw", onSelect: () => setRotating(true) }] : []),
                    { key: "delete", label: t("identity.delete"), icon: "trash-2", onSelect: () => setConfirmDelete(true) },
                  ]}
                  trigger={<IconButton icon="ellipsis" label={t("devices.more")} />}
                />
              }
            >
              <Pane gap="md">
                <FormField label={t("identity.name")} description={p.custodian ? undefined : t("identity.renameElsewhere")}>
                  <Input value={name} readOnly={!p.custodian} onChange={(e) => setName(e.target.value)} onBlur={() => p.custodian && name.trim() && name.trim() !== p.name && run(client.identity?.rename({ name: name.trim() }))} />
                </FormField>
                <FormField label={t("identity.org")}>
                  <Input value={org} readOnly={!p.custodian} onChange={(e) => setOrg(e.target.value)} onBlur={() => p.custodian && org.trim() !== p.org && run(client.identity?.rename({ org: org.trim() }))} />
                </FormField>
                <FormField label={t("identity.number")} description={t("identity.numberHint")}>
                  <Text size="lg" mono>
                    {p.number ?? t("identity.numberLater")}
                  </Text>
                </FormField>
                <FormField label={t("identity.fingerprint")} description={t("identity.fingerprintHint")}>
                  <Text size="lg" mono>
                    {p.fingerprint}
                  </Text>
                </FormField>
                <Pane direction="row" gap="sm">
                  <Button icon="download" onClick={() => save.ask(`${p.name}.odid`, (path) => void client.identity?.exportCard(path).catch(actions.fail))}>
                    {t("identity.exportCard")}
                  </Button>
                  {p.custodian && (
                    <Button icon="key-round" onClick={() => void showCard()}>
                      {t("recovery.show")}
                    </Button>
                  )}
                </Pane>
              </Pane>
            </Section>
            {p.custodian && <LoginRequests onChanged={reload} />}
            <Section title={t("devices.title")} description={t("devices.hint")}>
              <Table columns={deviceColumns} rows={p.devices} getRowKey={(d) => d.id} isRowMuted={(d) => d.revokedAt != null} />
            </Section>
            <Section title={t("org.title")} description={t("org.hint")}>
              <Pane gap="sm">
                {a.orgs.map((o) => (
                  <Pane key={o.fingerprint} gap="xs">
                    <Pane direction="row" gap="sm" align="center">
                      <Text weight="semibold">{o.name}</Text>
                      <Text tone="muted" size="sm">
                        {o.may.length > 0 ? t("org.member", { may: o.may.map((m) => t(`org.may.${m}` as "org.may.publish")).join(t("org.join")) }) : t("org.notMember")}
                      </Text>
                      <Button size="sm" icon="download" onClick={() => save.ask(`${o.name}.odid`, (path) => void client.identity?.exportCard(path, o.fingerprint).catch(actions.fail))}>
                        {t("org.export")}
                      </Button>
                    </Pane>
                    {o.custodian && client.identity?.orgMembers && <OrgMembers org={o.fingerprint} name={o.name} />}
                  </Pane>
                ))}
                <Pane direction="row" gap="sm">
                  <Button icon="building-2" onClick={() => setOrgAsk(true)}>
                    {t("org.create")}
                  </Button>
                  <Button icon="key-round" onClick={() => setCodeFor("org")}>
                    {t("org.joinWithCode")}
                  </Button>
                  {client.identity?.membershipAccept && (
                    <Button icon="badge-check" onClick={takeMembership}>
                      {t("org.takeMembership")}
                    </Button>
                  )}
                </Pane>
              </Pane>
            </Section>
          </>
        )}
        <Section title={t("identity.contacts")} description={t("identity.contactsHint")}>
          <Pane direction="row">
            <Button icon="user-plus" onClick={importer.start}>
              {t("identity.importCard")}
            </Button>
          </Pane>
        </Section>
      </Pane>
      {card && <RecoveryDialog card={card.card} root={card.root} later={card.later} cancel={card.cancel} onDone={card.then} onClose={() => setCard(null)} />}
      <JoinDialog
        open={joining}
        onClose={() => setJoining(false)}
        onDone={(c) => {
          setJoining(false);
          setCheck(c ?? null);
          reload();
        }}
      />
      <RevokeDialog
        device={revoking}
        custodian={p?.custodian ?? false}
        onClose={() => setRevoking(null)}
        onDone={() => {
          setRevoking(null);
          reload();
        }}
      />
      <Dialog
        open={orgAsk}
        onOpenChange={(o) => !o && setOrgAsk(false)}
        size="sm"
        title={t("org.create")}
        description={t("org.createBody")}
        footer={
          <>
            <Button onClick={() => setOrgAsk(false)}>{t("common.cancel")}</Button>
            <Button
              variant="primary"
              disabled={!orgName.trim()}
              onClick={() => {
                setOrgAsk(false);
                void client.identity?.orgCreate(orgName.trim()).then((r) => {
                  reload();
                  const made = r.orgs.find((o) => o.name === orgName.trim());
                  if (made)
                    void client.identity?.recoveryCode(made.fingerprint).then((c) => setCard({ card: c, root: made.fingerprint, later: false, then: () => setCard(null) }), actions.fail);
                }, actions.fail);
              }}
            >
              {t("org.createOk")}
            </Button>
          </>
        }
      >
        <FormField label={t("org.name")}>
          <Input value={orgName} onChange={(e) => setOrgName(e.target.value)} />
        </FormField>
      </Dialog>
      <Dialog
        open={confirmDelete}
        onOpenChange={(o) => !o && setConfirmDelete(false)}
        size="sm"
        title={t("identity.deleteTitle")}
        description={t("identity.deleteBody")}
        footer={
          <>
            <Button onClick={() => setConfirmDelete(false)}>{t("common.cancel")}</Button>
            <Button
              variant="danger"
              onClick={() => {
                setConfirmDelete(false);
                run(client.identity?.delete());
              }}
            >
              {t("identity.delete")}
            </Button>
          </>
        }
      />
      <UpgradeDialog open={upgrading} legacyName={ws.data?.legacy?.name ?? ""} legacyOrg={ws.data?.legacy?.org ?? ""} onClose={() => setUpgrading(false)} onCard={upgradeWith} />
      <CodeDialog
        open={codeFor === "custodian"}
        title={t("devices.join")}
        body={t("devices.joinBody")}
        onClose={() => setCodeFor(null)}
        onCode={(code) => client.identity?.custodianJoin(code).then(reload)}
      />
      <CodeDialog
        open={codeFor === "org"}
        title={t("org.joinWithCode")}
        body={t("org.joinBody")}
        withNumber
        onClose={() => setCodeFor(null)}
        onCode={(code, number) => client.identity?.lookup(number).then((f) => client.identity!.orgJoin(code, f.card)).then(reload)}
      />
      <Dialog
        open={rotating}
        onOpenChange={(o) => !o && setRotating(false)}
        size="sm"
        title={t("rotate.title")}
        description={t("rotate.body")}
        footer={
          <>
            <Button onClick={() => setRotating(false)}>{t("common.cancel")}</Button>
            <Button variant="danger" onClick={() => void rotate().catch(actions.fail)}>
              {t("rotate.go")}
            </Button>
          </>
        }
      >
        <FormField label={t("revoke.reason")}>
          <Select
            value={rotateReason}
            onValueChange={setRotateReason}
            options={[
              { value: "suspected", label: t("rotate.suspected") },
              { value: "lostCustodian", label: t("rotate.lostCustodian") },
              { value: "routine", label: t("rotate.routine") },
            ]}
          />
        </FormField>
      </Dialog>
      {save.dialog}
      {importer.dialog}
      <PathAsk
        open={askMember}
        title={t("org.takeMembership")}
        onClose={() => setAskMember(false)}
        onPath={(p) => {
          setAskMember(false);
          takeFrom(p);
        }}
      />
    </Frame>
  );
}

/** D487 §33, stage 2: one contact — whose card, its fingerprint to compare, whether it was checked, its computers. */
export function ContactPage({ tab, descriptor }: { tab: TabState; descriptor: PageDescriptor }) {
  const { client, actions } = useWorkbench();
  const { t } = useI18n();
  const id = descriptor.resourceId ?? "";
  const q = useQuery((c) => c.resource.get(id), [id], [`resource:${id}`]);
  const [asking, setAsking] = useState(false);
  const [forgetting, setForgetting] = useState(false);
  const save = useSavePath();
  const r = q.data as Resource | null | undefined;
  const body = (r?.body ?? {}) as Record<string, unknown>;
  const checked = body.checked === true;
  const rootKeys = Array.isArray(body.rootKeys) ? body.rootKeys.filter((k): k is string => typeof k === "string") : [];
  const forget = () => client.contact?.clearRootKeys?.(id).then(() => q.reload(), actions.fail);
  // D808 (7-5 §7): later root keys seen first after the first generation retired wait until the user checked them.
  const pending = Array.isArray(body.rootKeysPending) ? body.rootKeysPending.filter((k): k is PendingRootKey => typeof k?.key === "string" && typeof k?.fingerprint === "string") : [];
  const accept = () => client.contact?.acceptRootKeys?.(id).then(() => q.reload(), actions.fail);
  const fp = String(body.fingerprint ?? "");
  const set = (on: boolean) => client.contact?.setChecked(id, on).then(() => q.reload(), actions.fail);
  const blocked = body.blocked === true;
  const block = (on: boolean) => client.contact?.block?.(id, on).then(() => q.reload(), actions.fail);
  return (
    <Frame tab={tab} descriptor={descriptor}>
      <Pane grow scroll pad="lg" gap="lg" width="form">
        {!r ? (
          <LoadingState layout="inline" label={t("common.loading")} />
        ) : (
          <Section
            title={
              <Pane direction="row" gap="xs" align="center">
                <Text weight="semibold">{r.name}</Text>
                {checked ? <Badge tone="success" icon="badge-check">{t("contact.checked")}</Badge> : <Badge tone="warning">{t("contact.unchecked")}</Badge>}
                {blocked && <Badge tone="danger">{t("contact.blocked")}</Badge>}
              </Pane>
            }
            description={String(body.org ?? "")}
          >
            <Pane gap="md">
              <FormField label={t("identity.fingerprint")} description={t("contact.compareHint", { name: r.name })}>
                <Text size="xl" mono>
                  {fp}
                </Text>
              </FormField>
              {typeof body.number === "string" && (
                <FormField label={t("identity.number")}>
                  <Text mono>{body.number}</Text>
                </FormField>
              )}
              {typeof body.replacedBy === "string" && <Banner tone="info">{t("contact.replaced", { fingerprint: body.replacedBy })}</Banner>}
              {typeof body.rotationUnproven === "string" && <Banner tone="warning">{t("contact.rotationUnproven", { fingerprint: body.rotationUnproven })}</Banner>}
              <Text size="sm" tone="muted">
                {t(body.source === "package" ? "contact.fromPackage" : "contact.fromCard")}
              </Text>
              {rootKeys.length > 0 && (
                <FormField label={t("contact.rootKeys")} description={t("contact.rootKeysHint", { name: r.name })}>
                  <Pane gap="xs">
                    {rootKeys.map((k) => (
                      <Text key={k} size="sm" mono>
                        {k}
                      </Text>
                    ))}
                    {client.contact?.clearRootKeys && (
                      <Pane direction="row">
                        <Button onClick={() => setForgetting(true)}>{t("contact.rootKeysForget")}</Button>
                      </Pane>
                    )}
                  </Pane>
                </FormField>
              )}
              {pending.length > 0 && (
                <FormField label={t("contact.rootKeysPending")} description={t("contact.rootKeysPendingHint", { name: r.name })}>
                  <Pane gap="xs">
                    {pending.map((k) => (
                      <Text key={k.key} size="lg" mono>
                        {k.fingerprint}
                      </Text>
                    ))}
                    {client.contact?.acceptRootKeys && (
                      <Pane direction="row">
                        <Button onClick={() => void accept()}>{t("contact.rootKeysAccept")}</Button>
                      </Pane>
                    )}
                  </Pane>
                </FormField>
              )}
              <Switch checked={checked} label={t("contact.checkedSwitch")} description={t("contact.checkedHint")} onCheckedChange={(on) => (on ? setAsking(true) : void set(false))} />
              {client.contact?.block && <Switch checked={blocked} label={t("contact.blockSwitch")} description={t("contact.blockHint")} onCheckedChange={(on) => void block(on)} />}
              {Boolean(body.card) && (
                <Pane direction="row">
                  <Button icon="download" onClick={() => save.ask(`${r.name}.odid`, (p) => void client.contact?.exportCard(id, p).catch(actions.fail))}>
                    {t("identity.exportCard")}
                  </Button>
                </Pane>
              )}
              {!checked && <Banner tone="info">{t("contact.whyCheck")}</Banner>}
            </Pane>
          </Section>
        )}
      </Pane>
      <Dialog
        open={asking}
        onOpenChange={(o) => !o && setAsking(false)}
        size="sm"
        title={t("contact.confirmTitle")}
        description={t("contact.confirmBody", { name: r?.name ?? "", fingerprint: fp })}
        footer={
          <>
            <Button onClick={() => setAsking(false)}>{t("common.cancel")}</Button>
            <Button
              variant="primary"
              onClick={() => {
                setAsking(false);
                void set(true);
              }}
            >
              {t("contact.confirmOk")}
            </Button>
          </>
        }
      />
      <Dialog
        open={forgetting}
        onOpenChange={(o) => !o && setForgetting(false)}
        size="sm"
        title={t("contact.rootKeysForgetTitle", { name: r?.name ?? "" })}
        description={t("contact.rootKeysForgetBody", { name: r?.name ?? "" })}
        footer={
          <>
            <Button onClick={() => setForgetting(false)}>{t("common.cancel")}</Button>
            <Button
              variant="danger"
              onClick={() => {
                setForgetting(false);
                void forget();
              }}
            >
              {t("contact.rootKeysForgetOk")}
            </Button>
          </>
        }
      />
      {save.dialog}
    </Frame>
  );
}
