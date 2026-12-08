// Test helpers only (not part of the page): identities, cards and signed letters made here with throwaway keys, to
// reach the cases the specification's samples do not cover (revoked devices, organisations, memberships).
import * as ed from "@noble/ed25519";
import { fingerprint, hex, sha256 } from "./crypto";
import { utf8 } from "./json";
import { entriesMessage, sealMessage, type Card2, type Doc } from "./verify";
import { writeStored, type Entry } from "./zip";

export type Key = { secret: Uint8Array; pub: string; fp: string };

export function key(seed: string): Key {
  const secret = sha256(utf8(`fixture ${seed}`));
  const pub = hex(ed.getPublicKey(secret));
  return { secret, pub, fp: fingerprint(pub)! };
}

export const sign = (k: Key, msg: Uint8Array) => hex(ed.sign(msg, k.secret));

export function doc(body: unknown, domain: string, k: Key): Doc {
  const signed = JSON.stringify(body);
  return { signed, signature: sign(k, utf8(`${domain}\n${signed}`)) };
}

export function deviceCert(root: Key, dev: Key, since = 0): Doc {
  return doc({ root: root.fp, rootKey: root.pub, device: dev.fp, name: "Laptop", signKey: dev.pub, boxKey: "11".repeat(32), since, issued: since }, "onedesk-device/1", root);
}

export function revocation(root: Key, target: "device" | "member", id: string, at: number): Doc {
  return doc({ root: root.fp, rootKey: root.pub, target, id, at, issued: at }, "onedesk-revoke/1", root);
}

export function membership(org: Key, member: Key, opts: { id?: string; may?: string[]; since?: number; until?: number | null } = {}): Doc {
  return doc(
    { id: opts.id ?? "ab".repeat(16), org: org.fp, orgKey: org.pub, orgName: "Org Shop", member: member.fp, memberKey: member.pub, memberName: "Li", may: opts.may ?? ["letters"], since: opts.since ?? 0, until: opts.until ?? null, issued: 0 },
    "onedesk-member/1",
    org,
  );
}

export function card(root: Key, opts: { name?: string; kind?: string; serial?: number; devices?: Doc[]; revoked?: Doc[] } = {}): Card2 {
  const body = { kind: opts.kind ?? "person", name: opts.name ?? "Zhang", org: "", rootKey: root.pub, fingerprint: root.fp, serial: opts.serial ?? 1, updatedAt: 0, devices: opts.devices ?? [], revoked: opts.revoked ?? [], previous: [] };
  const d = doc(body, "onedesk-card/2", root);
  return { format: 2, signed: d.signed, signature: d.signature };
}

export type LetterOpts = {
  person: Key;
  device: Key;
  card?: Card2 | null;
  at?: number;
  since?: number;
  to?: string[];
  org?: { key: Key; member: Doc; card: Card2 | null };
  variant?: string;
  /** §9.2 `targets`, as written. */
  targets?: Record<string, unknown>;
};

/** A signed letter (format 2, a signature block) with one kept page. */
export function letter(o: LetterOpts): Uint8Array {
  const at = o.at ?? 1_000;
  const pkg = {
    format: 2,
    publisher: "w",
    publisherName: "Shop",
    root: "r",
    title: "Note",
    edition: 1,
    printing: 1,
    variant: o.variant ?? "letter",
    publishedAt: at,
    resources: [
      { id: "r", kind: "k:letter", parent: null, pos: 0, name: "Note", body: {} },
      { id: "p1", kind: "k:page", parent: "r", pos: 0, name: "CK-9", body: { text: "<script>alert(1)</script>" } },
    ],
    sealed: [],
    ...(o.targets ? { targets: o.targets } : {}),
    letter: {
      id: "l1",
      subject: "Note CK-9",
      to: o.to ?? [],
      kept: [{ page: "p1", facts: { issuer: "Shop", amount: "12.50", currency: "CNY" }, text: "<script>alert(1)</script>\n| a | b |\n|---|---|" }],
    },
  };
  const entries: Entry[] = [{ name: "package.json", data: utf8(JSON.stringify(pkg)) }];
  const content = entriesMessage("onedesk-package/2", [], entries);
  const asRoot = o.org ? o.org.key.fp : o.person.fp;
  const memberId = o.org ? (JSON.parse(o.org.member.signed) as { id: string }).id : null;
  const block = {
    format: 2,
    as: asRoot,
    at,
    device: deviceCert(o.person, o.device, o.since ?? 0),
    ...(o.org ? { member: o.org.member, ...(o.org.card ? { orgCard: o.org.card } : {}) } : {}),
    ...(o.card === null ? {} : { card: o.card ?? card(o.person, { devices: [deviceCert(o.person, o.device, o.since ?? 0)] }) }),
    publisher: "Shown",
    signature: sign(o.device, sealMessage(asRoot, at, o.device.fp, memberId, content)),
  };
  entries.push({ name: "signature.json", data: utf8(JSON.stringify(block)) });
  return writeStored(entries);
}

/** A minimal PDF (a cross-reference table) with `letter` as an embedded file; `named`: in a file specification. */
export function pdfWith(letterBytes: Uint8Array | null, named = true): Uint8Array {
  const objs: (string | Uint8Array)[] = ["<< /Type /Catalog /Pages 2 0 R >>", "<< /Type /Pages /Kids [] /Count 0 >>"];
  if (letterBytes) {
    const head = utf8(`<< /Type /EmbeddedFile /Length ${letterBytes.length} >>\nstream\n`);
    const tail = utf8("\nendstream");
    const s = new Uint8Array(head.length + letterBytes.length + tail.length);
    s.set(head);
    s.set(letterBytes, head.length);
    s.set(tail, head.length + letterBytes.length);
    objs.push(s);
    if (named) objs.push("<< /Type /Filespec /F (onedesk-letter.odletter) /EF << /F 3 0 R >> >>");
  }
  const parts: Uint8Array[] = [utf8("%PDF-1.4\n")];
  let len = parts[0]!.length;
  const at: number[] = [];
  objs.forEach((o, i) => {
    at.push(len);
    const b = typeof o === "string" ? utf8(o) : o;
    for (const p of [utf8(`${i + 1} 0 obj\n`), b, utf8("\nendobj\n")]) {
      parts.push(p);
      len += p.length;
    }
  });
  const xref = `xref\n0 ${objs.length + 1}\n0000000000 65535 f\r\n${at.map((a) => `${String(a).padStart(10, "0")} 00000 n\r\n`).join("")}trailer\n<< /Size ${objs.length + 1} /Root 1 0 R >>\nstartxref\n${len}\n%%EOF\n`;
  parts.push(utf8(xref));
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let k = 0;
  for (const p of parts) {
    out.set(p, k);
    k += p.length;
  }
  return out;
}
