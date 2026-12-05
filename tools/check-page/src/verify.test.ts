// The signature block (V1–V7), identity cards, the registry lookup (C5) and "seen before", with throwaway identities
// made in `fixtures.ts`, and the organisation-signed plugin sample of the reference implementation.
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { check, checkLetter, knownFrom, lookupCard } from "./check";
import { checkSig, fingerprint, knownAlgs, namedAlg, normalizeCode } from "./crypto";
import { card, deviceCert, key, letter, membership, pdfWith, revocation } from "./fixtures";
import { JNum, parseJson, writeCanonical, writeFloat } from "./json";
import { load, lookup, remember, save, forget, type Store } from "./seen";
import { checkFor, entriesMessage, openPerson } from "./verify";
import { readZip } from "./zip";

const DATA = join(__dirname, "../../../crates/formats/tests/data");
const read = (name: string) => new Uint8Array(readFileSync(join(DATA, name)));

const person = key("person");
const device = key("device");
const other = key("other");
const org = key("org");

describe("the signature block (V2–V7)", () => {
  it("a person's letter holds and names them from their card", async () => {
    expect(await checkLetter(letter({ person, device }))).toMatchObject({ ok: true, name: "Zhang", fingerprint: person.fp, member: null, at: 1000, revokedLater: false });
  });

  it("without a card the shown name is the block's `publisher`", async () => {
    expect(await checkLetter(letter({ person, device, card: null }))).toMatchObject({ ok: true, name: "Shown" });
  });

  it("V6: a device revoked before it signed: revokedDevice", async () => {
    const c = card(person, { devices: [deviceCert(person, device)], revoked: [revocation(person, "device", device.fp, 500)] });
    expect(await checkLetter(letter({ person, device, card: c, at: 1000 }))).toMatchObject({ ok: false, reason: "revokedDevice" });
  });

  it("V7: revoked after it signed: holds, and says so", async () => {
    const c = card(person, { devices: [deviceCert(person, device)], revoked: [revocation(person, "device", device.fp, 5000)] });
    expect(await checkLetter(letter({ person, device, card: c, at: 1000 }))).toMatchObject({ ok: true, revokedLater: true });
  });

  it("V5: signed before the device's certificate: badSignature", async () => {
    expect(await checkLetter(letter({ person, device, since: 2000, at: 1000 }))).toMatchObject({ ok: false, reason: "badSignature" });
  });

  it("V2: a card of another root: badSignature", async () => {
    expect(await checkLetter(letter({ person, device, card: card(other) }))).toMatchObject({ ok: false, reason: "badSignature" });
  });

  it("an organisation's name: the organisation first, then the member who signed", async () => {
    const m = membership(org, person);
    const r = await checkLetter(letter({ person, device, org: { key: org, member: m, card: card(org, { kind: "org", name: "Org Shop Ltd" }) } }));
    expect(r).toMatchObject({ ok: true, name: "Org Shop Ltd", fingerprint: org.fp, member: { name: "Zhang", fingerprint: person.fp } });
    if (r.ok) expect(r.roots).toEqual([org.fp, person.fp]);
  });

  it("V3/V5: a membership that does not allow letters: notMember; outside its time: memberExpired", async () => {
    const no = membership(org, person, { may: ["publish"] });
    expect(await checkLetter(letter({ person, device, org: { key: org, member: no, card: null } }))).toMatchObject({ ok: false, reason: "notMember" });
    const late = membership(org, person, { until: 500 });
    expect(await checkLetter(letter({ person, device, at: 1000, org: { key: org, member: late, card: null } }))).toMatchObject({ ok: false, reason: "memberExpired" });
    const someoneElse = membership(org, other);
    expect(await checkLetter(letter({ person, device, org: { key: org, member: someoneElse, card: null } }))).toMatchObject({ ok: false, reason: "notMember" });
  });

  it("V6 for a membership the organisation revoked before: revokedDevice", async () => {
    const m = membership(org, person, { id: "cd".repeat(16) });
    const oc = card(org, { kind: "org", name: "Org Shop Ltd", revoked: [revocation(org, "member", "cd".repeat(16), 10)] });
    expect(await checkLetter(letter({ person, device, org: { key: org, member: m, card: oc } }))).toMatchObject({ ok: false, reason: "revokedDevice" });
  });

  it("C4: written to someone: notReadable", async () => {
    expect(await checkLetter(letter({ person, device, to: [other.fp] }))).toMatchObject({ ok: false, reason: "notReadable" });
  });

  it("C2: a reply is not a readable letter: badPackage", async () => {
    // (A reply carries no resources; a letter-shaped one with another variant is refused the same way.)
    expect(await checkLetter(letter({ person, device, variant: "student" }))).toMatchObject({ ok: false, reason: "badPackage" });
  });

  it("the organisation-signed plugin sample (deflated zip) holds, as in the reference implementation", async () => {
    const expected = JSON.parse(readFileSync(join(DATA, "v2-expected.json"), "utf8")) as { org: { root: string; name: string }; person: { name: string; root: string } };
    for (const [name, root, shown] of [
      ["v2-org-signed-plugin.odplugin", expected.org.root, "OneDesk Sample"],
      ["v2-signed-plugin.odplugin", expected.person.root, expected.person.name],
    ] as const) {
      const files = await readZip(read(name), { maxBytes: 1 << 20, maxEntries: 10_000, allowDeflate: true, allowDescriptor: true });
      const manifest = JSON.parse(new TextDecoder().decode(files.find((f) => f.name === "manifest.json")!.data)) as { id: string; version: string };
      const sig = files.find((f) => f.name === "signature.json")!;
      const msg = entriesMessage("onedesk-plugin/1", [manifest.id, manifest.version], files);
      expect(checkFor(sig.data, msg, "publish"), name).toMatchObject({ status: "valid", fingerprint: root, name: shown });
      // One byte of a signed file changed: not valid.
      const changed = files.map((f) => (f.name === "manifest.json" ? { name: f.name, data: f.data.map((b, i) => (i === 0 ? b ^ 1 : b)) } : f));
      expect(checkFor(sig.data, entriesMessage("onedesk-plugin/1", [manifest.id, manifest.version], changed), "publish").status).toBe("invalid");
    }
  });

  it("identity cards: the format 2 samples open; a changed one is refused; a newer algorithm's says tooNew", () => {
    const expected = JSON.parse(readFileSync(join(DATA, "v2-expected.json"), "utf8")) as { person: { root: string; laptop: string; serial: number } };
    const c = JSON.parse(readFileSync(join(DATA, "v2-card.odid"), "utf8")) as { format: number; signed: string; signature: string };
    const p = openPerson(c);
    expect([p.root, p.serial, p.devices.size]).toEqual([expected.person.root, expected.person.serial, 2]);
    expect([...p.revoked.values()].some((r) => r.id === expected.person.laptop)).toBe(true);
    expect(() => openPerson({ ...c, signed: c.signed.replace("Sample", "Sampel") })).toThrow("badCard");
    const alg = JSON.parse(readFileSync(join(DATA, "alg-card.odid"), "utf8")) as { format: number; signed: string; signature: string };
    expect(() => openPerson(alg)).toThrow("tooNew");
  });
});

describe("C1 on small PDFs", () => {
  it("a letter found by its name, and without a name (the last embedded zip)", async () => {
    const l = letter({ person, device });
    expect(await check(pdfWith(l, true))).toMatchObject({ ok: true });
    expect(await check(pdfWith(l, false))).toMatchObject({ ok: true });
    expect(await check(pdfWith(null))).toMatchObject({ ok: false, reason: "noLetter" });
  });
});

describe("keys and algorithms (D599)", () => {
  it("named algorithms", () => {
    expect(namedAlg("test-dup:AAAA")).toBe("test-dup");
    expect(namedAlg("ABC:")).toBeNull();
    expect(namedAlg(":abc")).toBeNull();
    expect(() => knownAlgs(["test-dup:AAAA"])).toThrow("tooNew");
    expect(() => knownAlgs([`ed25519:${person.pub}`])).toThrow("badSignature");
    expect(() => checkSig(person.pub, new Uint8Array([1]), "00".repeat(64))).toThrow("badSignature");
  });
  it("the fingerprint of §12.2", () => {
    expect(fingerprint(person.pub)).toMatch(/^([0-9A-F]{4} ){7}[0-9A-F]{4}$/);
    expect(fingerprint("00")).toBeNull();
  });
  it("check numbers as people type them", () => {
    expect(normalizeCode("kst7-72z6-2y9d")).toBe("KST772Z62Y9D");
    expect(normalizeCode("I0O L")).toBe("1001");
    expect(normalizeCode("U")).toBeNull();
  });
});

describe("JSON as serde_json reads and writes it", () => {
  it("numbers keep their lexeme; floats are written as serde_json writes them", () => {
    expect(parseJson("2")).toBe(2);
    expect(parseJson("2.0")).toBeInstanceOf(JNum);
    expect(writeFloat(1e21)).toBe("1e+21");
    expect(writeFloat(1.5e-7)).toBe("1.5e-7");
    expect(writeFloat(0.1)).toBe("0.1");
    expect(writeFloat(100)).toBe("100.0");
    expect(writeFloat(-2.25)).toBe("-2.25");
    expect(writeCanonical(parseJson('{"b":1,"a":[1.50,"x\\u0001"],"é":0,"z":null}'))).toBe('{"a":[1.5,"x\\u0001"],"b":1,"z":null,"é":0}');
  });
  it("is strict where serde_json is", () => {
    expect(() => parseJson('{"a":1,}')).toThrow();
    expect(() => parseJson('"\\ud800"')).toThrow();
    expect(() => parseJson("[1] x")).toThrow();
    expect(() => parseJson("[".repeat(200))).toThrow();
    expect(Object.getPrototypeOf(parseJson('{"__proto__":{"x":1}}'))).toBeNull();
  });
});

describe("C5: the registry lookup", () => {
  const fakeFetch = (answers: Record<string, { status: number; body?: unknown }>) => {
    const asked: string[] = [];
    const f = async (url: string) => {
      asked.push(url);
      const a = answers[url] ?? { status: 404 };
      return { ok: a.status >= 200 && a.status < 300, status: a.status, text: async () => JSON.stringify(a.body ?? {}) };
    };
    return { f, asked };
  };
  const compactFp = person.fp.replace(/ /g, "").toLowerCase();

  it("asks only with the root fingerprint, and a later card makes a device revoked before signing fail (V6)", async () => {
    const l = letter({ person, device, at: 1000 });
    const later = card(person, { serial: 2, devices: [deviceCert(person, device)], revoked: [revocation(person, "device", device.fp, 500)] });
    const { f, asked } = fakeFetch({ [`https://registry.example/v1/card?fp=${compactFp}`]: { status: 200, body: { number: "ABCD1234", card: JSON.stringify(later) } } });
    const found = await lookupCard("https://registry.example/", person.fp, f);
    expect(found.status).toBe("found");
    expect(asked).toEqual([`https://registry.example/v1/card?fp=${compactFp}`]);
    expect(await check(pdfWith(l), knownFrom([found]))).toMatchObject({ ok: false, reason: "revokedDevice" });
  });

  it("revoked after signing: holds, revoked later (V7)", async () => {
    const later = card(person, { serial: 2, devices: [deviceCert(person, device)], revoked: [revocation(person, "device", device.fp, 9000)] });
    const { f } = fakeFetch({ [`https://r.example/v1/card?fp=${compactFp}`]: { status: 200, body: { card: JSON.stringify(later) } } });
    const found = await lookupCard("https://r.example", person.fp, f);
    expect(await check(pdfWith(letter({ person, device, at: 1000 })), knownFrom([found]))).toMatchObject({ ok: true, revokedLater: true });
  });

  it("not registered, a bad answer, a card of another root, a network error", async () => {
    expect(await lookupCard("https://r.example", person.fp, fakeFetch({}).f)).toEqual({ status: "notFound" });
    const bad = fakeFetch({ [`https://r.example/v1/card?fp=${compactFp}`]: { status: 200, body: { card: "{}" } } });
    expect(await lookupCard("https://r.example", person.fp, bad.f)).toEqual({ status: "failed" });
    const wrong = fakeFetch({ [`https://r.example/v1/card?fp=${compactFp}`]: { status: 200, body: { card: JSON.stringify(card(other)) } } });
    expect(await lookupCard("https://r.example", person.fp, wrong.f)).toEqual({ status: "failed" });
    expect(await lookupCard("https://r.example", person.fp, () => Promise.reject(new Error("offline")))).toEqual({ status: "failed" });
    const server = fakeFetch({ [`https://r.example/v1/card?fp=${compactFp}`]: { status: 500 } });
    expect(await lookupCard("https://r.example", person.fp, server.f)).toEqual({ status: "failed" });
  });
});

describe("seen before (design §7.3)", () => {
  const memory = (): Store & { data: Map<string, string> } => {
    const data = new Map<string, string>();
    return { data, getItem: (k) => data.get(k) ?? null, setItem: (k, v) => void data.set(k, v), removeItem: (k) => void data.delete(k) };
  };

  it("first time, again (count and first time), the same name with another fingerprint, forget", () => {
    const s = memory();
    expect(lookup(load(s), "Shop", "AAAA")).toEqual({ kind: "first" });
    save(s, remember(load(s), "Shop", "AAAA", 100));
    save(s, remember(load(s), "Shop", "AAAA", 200));
    expect(lookup(load(s), "Shop", "AAAA")).toEqual({ kind: "again", count: 2, first: 100 });
    expect(lookup(load(s), "Shop", "BBBB")).toEqual({ kind: "otherFingerprint", others: ["AAAA"], count: 0, first: null });
    save(s, remember(load(s), "Shop", "BBBB", 300));
    // Still a warning for the impostor next time: the name has two fingerprints.
    expect(lookup(load(s), "Shop", "BBBB")).toMatchObject({ kind: "otherFingerprint", others: ["AAAA"], count: 1 });
    forget(s);
    expect(load(s)).toEqual([]);
  });

  it("broken or missing storage is nothing remembered", () => {
    const s = memory();
    s.setItem("onedesk-check-seen", "{not json");
    expect(load(s)).toEqual([]);
    expect(load(null)).toEqual([]);
  });
});
