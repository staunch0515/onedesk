// The check page against the public specification's own samples (§25.6, crates/formats/tests/data), so this page and
// the reference implementation in Rust agree.
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { check, checkLetter, checkRead } from "./check";
import { checkNumber, grouped, encodeBits, sha256 } from "./crypto";
import { utf8 } from "./json";
import { unwrap } from "./pdf";
import { readPackage } from "./verify";
import { readZip, PACKAGE_LIMITS, writeStored } from "./zip";

const DATA = join(__dirname, "../../../crates/formats/tests/data");
const read = (name: string) => new Uint8Array(readFileSync(join(DATA, name)));
const expected = JSON.parse(readFileSync(join(DATA, "readable/expected.json"), "utf8")) as Record<string, { result: string; amount?: string; subject?: string }> & { code: string };

describe("readable letter samples (§25.6)", () => {
  for (const name of ["good.pdf", "pages-changed.pdf", "compact.pdf"]) {
    it(`${name} checks, with the check number and the amount signed`, async () => {
      const r = await check(read(`readable/${name}`));
      expect(r.ok).toBe(true);
      if (!r.ok) return;
      expect(r.code).toBe(expected.code);
      expect(r.subject).toBe(expected[name]!.subject);
      expect(r.kept).toHaveLength(1);
      const amount = r.kept[0]!.facts.find((f) => f.key === "amount");
      expect(amount?.value).toBe("1280.00");
      expect(r.kept[0]!.name).toBe("CK-003");
      expect(r.kept[0]!.text).toContain("| Steel pipe | 8 | 1280.00 |");
      expect(r.fingerprint).toMatch(/^([0-9A-F]{4} ){7}[0-9A-F]{4}$/);
      expect(r.block).toBe(true);
      expect(r.revokedLater).toBe(false);
      expect(r.member).toBeNull();
    });
  }

  it("the embedded letter is the sample letter, byte for byte", async () => {
    const l = read("readable/letter.odletter");
    for (const name of ["good.pdf", "pages-changed.pdf", "compact.pdf"]) expect(await unwrap(read(`readable/${name}`))).toEqual(l);
  });

  it("no-letter.pdf: noLetter", async () => {
    expect(await check(read("readable/no-letter.pdf"))).toMatchObject({ ok: false, reason: "noLetter" });
  });

  it("not a PDF at all: noLetter", async () => {
    expect(await check(utf8("PK\u0003\u0004 not a pdf"))).toMatchObject({ ok: false, reason: "noLetter" });
  });
});

describe("the check number (§25.3)", () => {
  it("is Rust's for the sample letter", () => {
    expect(checkNumber(read("readable/letter.odletter"))).toBe("KST7-72Z6-2Y9D");
  });
  it("is twelve characters in three groups of four", () => {
    const c = checkNumber(utf8("abc"));
    expect(c).toMatch(/^[0-9A-HJKMNP-TV-Z]{4}-[0-9A-HJKMNP-TV-Z]{4}-[0-9A-HJKMNP-TV-Z]{4}$/);
    expect(c).not.toBe(checkNumber(utf8("abd")));
    expect(grouped(encodeBits(sha256(utf8("abc")), 12), 4)).toBe(c);
  });
});

/** The letter with `package.json` changed by `edit`, zipped again properly (right CRC). */
async function rezip(bytes: Uint8Array, edit: (json: string) => string): Promise<Uint8Array> {
  const entries = await readZip(bytes, PACKAGE_LIMITS);
  return writeStored(entries.map((e) => (e.name === "package.json" ? { name: e.name, data: utf8(edit(new TextDecoder().decode(e.data))) } : e)));
}

describe("the letter layer (C2–C4) on the .odletter samples", () => {
  it("the sample letter is valid", async () => {
    expect(await checkLetter(read("readable/letter.odletter"))).toMatchObject({ ok: true, code: "KST7-72Z6-2Y9D", subject: "Issue note CK-003" });
  });

  it("alg-letter.odletter (a device of a newer algorithm): tooNew, not a bad signature", async () => {
    const r = await checkLetter(read("alg-letter.odletter"));
    expect(r).toMatchObject({ ok: false, reason: "tooNew", why: { code: "tooNew", what: "alg", alg: "test-dup" } });
  });

  it("the amount changed and the zip written again properly: badSignature", async () => {
    const l = await rezip(read("readable/letter.odletter"), (j) => j.replaceAll("1280.00", "9280.00"));
    expect(await checkLetter(l)).toMatchObject({ ok: false, reason: "badSignature" });
  });

  it("a byte flipped (the CRC no longer matches): badPackage", async () => {
    const l = read("readable/letter.odletter").slice();
    const text = new TextDecoder("latin1").decode(l);
    const at = text.indexOf("1280.00");
    l[at] = "9".charCodeAt(0);
    expect(await checkLetter(l)).toMatchObject({ ok: false, reason: "badPackage", why: { code: "corrupt" } });
  });

  it("the same zip with the letter's package format raised: tooNew", async () => {
    const l = await rezip(read("readable/letter.odletter"), (j) => j.replace('"format":2', '"format":3'));
    expect(await checkLetter(l)).toMatchObject({ ok: false, reason: "tooNew", why: { what: "package", format: 3 } });
  });

  it("not a letter (a student printing, signed by a device): badPackage, though its signature is valid", async () => {
    const p = await readPackage(read("v2-student.odpack"));
    const v2 = JSON.parse(readFileSync(join(DATA, "v2-expected.json"), "utf8")) as { person: { root: string; mac: string; name: string } };
    expect(p.signing).toMatchObject({ status: "valid", fingerprint: v2.person.root, name: v2.person.name, by: { device: v2.person.mac } });
    expect(checkRead(p, read("v2-student.odpack"))).toMatchObject({ ok: false, reason: "badPackage" });
  });

  it("a letter written to someone (v1-letter.odletter, format 1, signed): notReadable", async () => {
    const p = await readPackage(read("v1-letter.odletter"));
    expect(p.signing.status).toBe("valid");
    expect(p.pkg.letter?.to.length).toBeGreaterThan(0);
    expect(await checkLetter(read("v1-letter.odletter"))).toMatchObject({ ok: false, reason: "notReadable" });
  });

  it("every format 1 sample's signature checks (package.json written again as serde_json writes it)", async () => {
    const keys = JSON.parse(readFileSync(join(DATA, "keys.json"), "utf8")) as Record<string, { publicKey?: string }>;
    for (const name of ["v1-archive.odpack", "v1-student.odpack", "v1-teacher.odpack", "v1-letter.odletter", "v1-reply.odletter"]) {
      const p = await readPackage(read(name));
      if (name === "v1-archive.odpack") expect(p.signing.status).toBe("unsigned");
      else expect(p.signing, name).toMatchObject({ status: "valid" });
      if (p.signing.status === "valid") expect(Object.values(keys).map((k) => k.publicKey)).toContain(p.signing.publicKey);
    }
    expect((await readPackage(read("v1-unsigned.odpack"))).signing.status).toBe("unsigned");
  });
});
