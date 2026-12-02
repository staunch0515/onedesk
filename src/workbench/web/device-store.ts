/**
 * This browser's device keys and unlock code (stage 4.5 §6.2, §8.2), in the site's IndexedDB. The private keys are
 * WebCrypto keys that cannot be exported: they stay in this browser profile. Clearing the site's data loses this
 * device (§2 point 5); the sign-in page then starts over ("this browser needs approval again").
 */
import { fingerprint, hex, newBoxKey, newDeviceKey } from "./identity";

export interface StoredDevice {
  /** The identity number it belongs to (or asked to join). */
  number: string;
  name: string;
  signKey: CryptoKey;
  signPublic: string;
  /** Its fingerprint (the device id on the card). */
  device: string;
  boxKey: CryptoKey;
  boxPublic: string;
  /** The code that opens this browser's wrap of the key file on the host; random, never sent anywhere else. */
  unlock: string;
  created: number;
}

const DB = "onedesk-web";
const STORE = "device";
const KEY = "this";

function open(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const r = indexedDB.open(DB, 1);
    r.onupgradeneeded = () => r.result.createObjectStore(STORE);
    r.onsuccess = () => resolve(r.result);
    r.onerror = () => reject(r.error ?? new Error("indexedDB"));
  });
}

function run<T>(mode: IDBTransactionMode, op: (s: IDBObjectStore) => IDBRequest): Promise<T> {
  return open().then(
    (db) =>
      new Promise<T>((resolve, reject) => {
        const t = db.transaction(STORE, mode);
        const r = op(t.objectStore(STORE));
        t.oncomplete = () => {
          db.close();
          resolve(r.result as T);
        };
        t.onerror = () => {
          db.close();
          reject(t.error ?? new Error("indexedDB"));
        };
      }),
  );
}

/** The device kept in this browser, if any (and whole). */
export async function loadDevice(): Promise<StoredDevice | null> {
  try {
    const d = await run<StoredDevice | undefined>("readonly", (s) => s.get(KEY));
    return d && d.signKey && d.unlock && d.number ? d : null;
  } catch {
    return null;
  }
}

export function saveDevice(d: StoredDevice): Promise<void> {
  return run("readwrite", (s) => s.put(d, KEY));
}

export function forgetDevice(): Promise<void> {
  return run("readwrite", (s) => s.delete(KEY));
}

/** New keys and a new unlock code for `number`, kept in this browser. */
export async function makeDevice(number: string, name: string): Promise<StoredDevice> {
  const [sign, box] = await Promise.all([newDeviceKey(), newBoxKey()]);
  const d: StoredDevice = {
    number,
    name,
    signKey: sign.privateKey,
    signPublic: sign.publicKey,
    device: await fingerprint(sign.publicKey),
    boxKey: box.privateKey,
    boxPublic: box.publicKey,
    unlock: hex(crypto.getRandomValues(new Uint8Array(32))),
    created: Date.now(),
  };
  await saveDevice(d);
  return d;
}

/** A name for this browser on the card ("Chrome on macOS"), from what the browser says about itself. */
export function browserName(): string {
  const ua = navigator.userAgent;
  const browser = /Edg\//.test(ua) ? "Edge" : /Firefox\//.test(ua) ? "Firefox" : /Chrome\//.test(ua) ? "Chrome" : /Safari\//.test(ua) ? "Safari" : "Browser";
  const os = /Mac OS X/.test(ua) ? "macOS" : /Windows/.test(ua) ? "Windows" : /Android/.test(ua) ? "Android" : /iPhone|iPad/.test(ua) ? "iOS" : /Linux/.test(ua) ? "Linux" : "";
  return os ? `${browser} · ${os}` : browser;
}
