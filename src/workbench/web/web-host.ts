/**
 * The web version's host (`onedesk-server`, stage 4.5 §8): its login API, called from the sign-in page. Same origin
 * only; the session is an HttpOnly cookie the page never sees.
 */
import type { StoredDevice } from "./device-store";
import { canonicalNumber, loginAnswer, pairRequest, recoverCard, registrySignature, type RecoverError } from "./identity";

export interface HostInfo {
  /** What the administrator called this host. */
  name: string;
  /** Who runs it (网-1: they can see the workspaces on it). */
  admin: string;
  origin: string;
}

export interface SessionInfo {
  number: string;
  device: string;
  passphrase: boolean;
  browsers: Array<{ device: string; since: number; this: boolean }>;
  host: HostInfo;
}

/** An answer of the host that is not 200: its error code (`notAdmitted`, `deviceNotOnCard`, …) and the rest. */
export interface HostRefusal {
  error: string;
  status: number;
  passphrase?: boolean;
}

async function call<T>(method: "GET" | "POST", path: string, body?: unknown): Promise<T | HostRefusal> {
  let r: Response;
  try {
    r = await fetch(path, {
      method,
      credentials: "same-origin",
      headers: body === undefined ? {} : { "content-type": "application/json" },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
  } catch {
    return { error: "hostUnreachable", status: 0 };
  }
  const data = (await r.json().catch(() => ({}))) as Record<string, unknown>;
  if (!r.ok) return { ...data, error: String(data.error ?? "host"), status: r.status } as HostRefusal;
  return data as T;
}

export function refused(x: unknown): x is HostRefusal {
  return typeof x === "object" && x !== null && "error" in x && "status" in x;
}

/** The host's facts, when this page was served by one; null for the desktop window, the dev host and the demo. */
export async function hostInfo(): Promise<HostInfo | null> {
  try {
    const r = await fetch("/api/login/info", { credentials: "same-origin" });
    if (!r.ok || !(r.headers.get("content-type") ?? "").includes("application/json")) return null;
    const v = (await r.json()) as Partial<HostInfo>;
    return typeof v.origin === "string" && typeof v.name === "string" ? { name: v.name, admin: v.admin ?? "", origin: v.origin } : null;
  } catch {
    return null;
  }
}

export async function session(): Promise<SessionInfo | null> {
  const s = await call<SessionInfo>("GET", "/api/session");
  return refused(s) ? null : s;
}

/** Asks the person's computer to let this browser in (the computer shows the same check code). */
export async function askToJoin(d: StoredDevice): Promise<{ name: string; check: string } | HostRefusal> {
  const number = canonicalNumber(d.number);
  if (!number) return { error: "badNumber", status: 400 };
  const request = await pairRequest(number, d.name, { privateKey: d.signKey, publicKey: d.signPublic }, d.boxPublic, Date.now());
  return call("POST", "/api/login/pair", { request });
}

/** Whether this browser is on the person's card yet. */
export async function admitted(d: StoredDevice): Promise<boolean> {
  const r = await call<{ admitted: boolean }>("POST", "/api/login/admitted", { number: d.number, device: d.device });
  return !refused(r) && r.admitted;
}

/** Signs the host's challenge; opens the key file with this browser's unlock code (or, the first time on a key file
 * that already has others, with the passphrase; `reset`: start a new one when every way to open it is gone). */
export async function logIn(d: StoredDevice, host: HostInfo, extra: { passphrase?: string; reset?: boolean } = {}): Promise<{ number: string; name: string } | HostRefusal> {
  const c = await call<{ challenge: string; origin: string }>("POST", "/api/login/challenge", { number: d.number, device: d.device });
  if (refused(c)) return c;
  const signature = await loginAnswer(d.signKey, c.origin || host.origin, c.challenge);
  return call("POST", "/api/login/answer", { challenge: c.challenge, signature, unlock: d.unlock, ...extra });
}

/** The recovery-card way in (§8.2 step 2): the browser signs its own certificate with the root, here, and the host
 * takes the new card to the registry. The root never leaves this function. */
export async function recover(d: StoredDevice, code: string): Promise<{ admitted: true } | HostRefusal | { error: RecoverError; group?: number; status: 0 }> {
  const c = await call<{ number: string; card: string }>("POST", "/api/login/card", { number: d.number });
  if (refused(c)) return c;
  const now = Date.now();
  const made = await recoverCard(c.card, code, { publicKey: d.signPublic, boxKey: d.boxPublic, name: d.name }, now);
  if (!("card" in made)) return { ...made, status: 0 };
  const registry = await registrySignature({ privateKey: d.signKey, publicKey: d.signPublic }, "PUT", `/v1/card/${c.number}`, now, made.card);
  return call("POST", "/api/login/recovered", { number: c.number, device: d.device, card: made.card, registrySignature: registry });
}

export async function logOut(): Promise<void> {
  await call("POST", "/api/logout", {});
}

/** Sets (or, with null, removes) the key file's passphrase: another browser can then open it without this one. */
export async function setPassphrase(passphrase: string | null): Promise<HostRefusal | null> {
  const r = await call<object>("POST", "/api/session/passphrase", { passphrase });
  return refused(r) ? r : null;
}

/** The WebSocket of this host (same origin; the session cookie goes with it). */
export function webSocketBase(): string {
  return `${window.location.protocol === "https:" ? "wss" : "ws"}://${window.location.host}/ws`;
}

/**
 * Stops the trackpad's long sideways swipe from taking the page back (linux-trial; §8.3): a horizontal wheel that no
 * element under the pointer can scroll any further is swallowed. Inner horizontal scrolling still works.
 */
export function blockSwipeNavigation(target: Window = window): () => void {
  const canScroll = (el: Element | null, dx: number): boolean => {
    for (let e = el; e && e !== document.documentElement; e = e.parentElement) {
      const s = getComputedStyle(e);
      if (!/(auto|scroll)/.test(s.overflowX) || e.scrollWidth <= e.clientWidth) continue;
      if (dx < 0 ? e.scrollLeft > 0 : e.scrollLeft + e.clientWidth < e.scrollWidth - 1) return true;
    }
    return false;
  };
  const onWheel = (ev: WheelEvent) => {
    if (Math.abs(ev.deltaX) <= Math.abs(ev.deltaY)) return;
    if (!canScroll(ev.target instanceof Element ? ev.target : null, ev.deltaX)) ev.preventDefault();
  };
  target.addEventListener("wheel", onWheel, { passive: false });
  return () => target.removeEventListener("wheel", onWheel);
}

let current: HostInfo | null = null;

/** Set once at start when the page came from a host; the shell asks it to show "this browser" instead of desktop parts. */
export function setWebHost(info: HostInfo | null) {
  current = info;
}

export function webHost(): HostInfo | null {
  return current;
}
