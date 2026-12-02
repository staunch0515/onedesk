import { describe, expect, it } from "vitest";
import vectors from "./identity-vectors.json";
import {
  canonicalNumber,
  checkCode,
  decodeBits,
  decodeRecovery,
  encodeBits,
  fingerprint,
  keyFromSeed,
  loginAnswer,
  normalize,
  pairRequest,
  recoverCard,
  registrySignature,
  unhex,
  verify,
} from "./identity";

const { rust, browser } = vectors;

/** What the TypeScript makes from the Rust data; `crates/host/tests/web_vectors.rs` checks it is right. */
async function made() {
  const device = await keyFromSeed(unhex(browser.seed)!);
  const id = await fingerprint(device.publicKey);
  const rec = await recoverCard(rust.card, rust.recovery, { publicKey: device.publicKey, boxKey: browser.boxKey, name: browser.name }, browser.now);
  if (!("card" in rec)) throw new Error(rec.error);
  return {
    publicKey: device.publicKey,
    device: id,
    checkCode: await checkCode(id),
    macCheckCode: await checkCode(rust.macDevice),
    pair: await pairRequest(rust.number, browser.name, device, browser.boxKey, browser.now),
    answer: await loginAnswer(device.privateKey, browser.origin, browser.challenge),
    recoveredCard: rec.card,
    registrySignature: await registrySignature(device, "PUT", `/v1/card/${rust.number}`, browser.now, rec.card),
  };
}

describe("the browser's identity code matches the Rust formats", () => {
  it("decodes the recovery card to the root and names a wrong group", async () => {
    const r = await decodeRecovery(rust.recovery.toLowerCase().replace(/0/g, "o"));
    expect("seed" in r && Buffer.from(r.seed).toString("hex")).toBe(rust.rootSeed);
    const groups = rust.recovery.split("-");
    const wrong = groups.map((g, i) => (i === 4 ? `${g.slice(0, 4)}${g[4] === "0" ? "1" : "0"}` : g)).join(" ");
    expect(await decodeRecovery(wrong)).toEqual({ error: "group", group: 5 });
    expect(await decodeRecovery("ABCD")).toEqual({ error: "length" });
  });

  it("makes the same fingerprints and check codes", async () => {
    expect(await fingerprint(rust.rootKey)).toBe(rust.rootFingerprint);
    expect(await checkCode(rust.macDevice)).toBe(rust.macCheckCode);
    expect(canonicalNumber("abcd-2345")).toBe("ABCD2345");
    expect(canonicalNumber("abc")).toBeNull();
    expect(normalize("a!")).toBeNull();
    const bytes = Uint8Array.from({ length: 32 }, (_, i) => (i * 37) & 255);
    expect(Array.from(decodeBits(encodeBits(bytes, 52))!.slice(0, 32))).toEqual(Array.from(bytes));
  });

  it("refuses a recovery card of someone else", async () => {
    const other = await recoverCard(rust.card.replace(rust.rootFingerprint, "0000 0000 0000 0000 0000 0000 0000 0000"), rust.recovery, { publicKey: rust.rootKey, boxKey: browser.boxKey, name: "x" }, 1);
    expect(other).toEqual({ error: "notMine" });
    expect(await recoverCard("{}", rust.recovery, { publicKey: rust.rootKey, boxKey: browser.boxKey, name: "x" }, 1)).toEqual({ error: "badCard" });
  });

  it("signs what the host and the registry check (checked again in Rust)", async () => {
    const m = await made();
    expect(await verify(m.publicKey, `onedesk-login/1\n${browser.origin}\n${browser.challenge}`, m.answer)).toBe(true);
    if (process.env.OD_WRITE_WEB_VECTORS) {
      const { writeFileSync } = await import("node:fs");
      writeFileSync(new URL("./identity-vectors.json", import.meta.url), `${JSON.stringify({ ...vectors, ts: m }, null, 2)}\n`);
      return;
    }
    expect(m).toEqual((vectors as { ts: unknown }).ts);
  });
});
