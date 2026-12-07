// @vitest-environment jsdom
// What the page shows (design §8.3), and that nothing from a letter is ever read as HTML.
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { check } from "./check";
import { key, letter, pdfWith } from "./fixtures";
import { pickLang, WORDS, type Lang } from "./i18n";
import type { Seen } from "./seen";
import { render, type Handlers, type Model } from "./ui";

const REPO = join(__dirname, "../../..");
const read = (name: string) => new Uint8Array(readFileSync(join(REPO, "crates/formats/tests/data/readable", name)));
const noop: Handlers = { onFile() {}, onLang() {}, onForget() {}, onLookup() {}, onAuto() {}, onAnother() {} };

async function shown(pdf: Uint8Array, opts: { lang?: Lang; seen?: Seen | null; qr?: string | null; registry?: boolean } = {}): Promise<HTMLElement> {
  const result = await check(pdf);
  const root = document.createElement("div");
  const model: Model = { kind: "result", result, seen: opts.seen === undefined ? { kind: "again", count: 2, first: 0 } : opts.seen, qr: opts.qr ?? null, lookup: null };
  const lang = opts.lang ?? "en-US";
  render(root, model, WORDS[lang], { lang, registry: opts.registry ?? false, auto: false, forgotten: false }, noop);
  return root;
}

describe("the result", () => {
  it("green: the signer, fingerprint, check number, and what is signed", async () => {
    const root = await shown(read("good.pdf"));
    const text = root.textContent ?? "";
    expect(root.querySelector(".od-good")).not.toBeNull();
    expect(text).toContain("✓ The signature holds");
    expect(text).toContain("(name written by the issuer)");
    expect(text).toContain("KST7-72Z6-2Y9D");
    expect(text).toContain("Issue note CK-003");
    expect(text).toContain("1280.00");
    expect(text).toContain("Below is what is signed");
    expect(root.querySelector(".od-text")?.textContent).toContain("| Steel pipe | 8 | 1280.00 |");
    expect(root.querySelector(".od-fp")?.textContent).toMatch(/^([0-9A-F]{4} ){7}[0-9A-F]{4}$/);
    expect(text).toContain("If the device was lost or revoked later");
  });

  it("pages-changed.pdf shows the amount signed, not the one on the page", async () => {
    const text = (await shown(read("pages-changed.pdf"))).textContent ?? "";
    expect(text).toContain("1280.00");
    expect(text).not.toContain("0128.00");
  });

  it("yellow: the first time this browser sees the fingerprint; a known name with another fingerprint", async () => {
    const first = await shown(read("good.pdf"), { seen: { kind: "first" } });
    expect(first.querySelector(".od-warn")).not.toBeNull();
    expect(first.textContent).toContain("first time this device checks");
    const other = await shown(read("good.pdf"), { seen: { kind: "otherFingerprint", others: ["AAAA BBBB"], count: 0, first: null } });
    expect(other.querySelector(".od-warn .od-strong")?.textContent).toContain("AAAA BBBB");
  });

  it("the check number from a QR code: this one, or not this one", async () => {
    expect((await shown(read("good.pdf"), { qr: "KST772Z62Y9D" })).textContent).toContain("This is the document the QR code is for");
    const other = await shown(read("good.pdf"), { qr: "0000AAAA1111" });
    expect(other.querySelector(".od-warn")?.textContent).toContain("0000-AAAA-1111");
  });

  it("red: no letter, one sentence, the code only under details", async () => {
    const root = await shown(read("no-letter.pdf"), { seen: null });
    expect(root.querySelector(".od-bad h2")?.textContent).toBe("✗ Does not match. Do not trust this document");
    expect(root.querySelector(".od-reason")?.textContent).toContain("Ask the sender for the original file");
    expect(root.querySelector("details")?.textContent).toContain("noLetter");
    expect(root.querySelector(".od-banner > p.od-reason")?.textContent).not.toContain("noLetter");
  });

  it("in Chinese and Japanese too", async () => {
    expect((await shown(read("good.pdf"), { lang: "zh-CN" })).textContent).toContain("✓ 签名对得上");
    expect((await shown(read("good.pdf"), { lang: "zh-CN" })).textContent).toContain("（开具人自己填的名字）");
    expect((await shown(read("no-letter.pdf"), { lang: "ja-JP", seen: null })).textContent).toContain("✗ 一致しません");
  });

  it("a letter's Markdown with <script> is shown as text, never as HTML", async () => {
    const root = await shown(pdfWith(letter({ person: key("p"), device: key("d") })));
    expect(root.querySelector("script")).toBeNull();
    expect(root.querySelector(".od-text")?.textContent).toBe("<script>alert(1)</script>\n| a | b |\n|---|---|");
    expect(root.textContent).toContain("12.50");
  });

  it("what a letter refers to and does not carry is listed as its package describes it (D822)", async () => {
    const targets = {
      t1: { name: "Rates", in: { root: "b1", title: "Tax", publisherName: "Lee", edition: 2 } },
      t2: { name: "Days", in: { root: "c1", title: "Calendar" } },
      t3: { name: "Hours" },
    };
    const text = (await shown(pdfWith(letter({ person: key("p"), device: key("d"), targets })))).textContent ?? "";
    expect(text).toContain("It refers to these, which it does not carry");
    expect(text).toContain("“Rates” in “Tax” from Lee, edition 2");
    expect(text).toContain("“Days” in “Calendar”");
    expect(text).toContain("“Hours”");
    expect((await shown(pdfWith(letter({ person: key("p"), device: key("d") })))).textContent).not.toContain("does not carry");
  });

  it("a description out of bounds is refused, as the format library refuses it", async () => {
    const bad = await check(pdfWith(letter({ person: key("p"), device: key("d"), targets: { t1: { name: "x", in: { root: "" } } } })));
    expect(bad.ok).toBe(false);
    const long = await check(pdfWith(letter({ person: key("p"), device: key("d"), targets: { t1: { name: "x".repeat(1001) } } })));
    expect(long.ok).toBe(false);
  });

  it("the online lookup button only when a registry is set", async () => {
    expect((await shown(read("good.pdf"))).textContent).not.toContain("Look it up online");
    expect((await shown(read("good.pdf"), { registry: true })).textContent).toContain("Look it up online");
  });

  it("every language has every word", () => {
    const keys = Object.keys(WORDS["zh-CN"]).sort();
    for (const l of ["en-US", "ja-JP"] as const) expect(Object.keys(WORDS[l]).sort()).toEqual(keys);
    expect(pickLang(["ja", "en"])).toBe("ja-JP");
    expect(pickLang(["zh-TW"])).toBe("zh-CN");
    expect(pickLang(["fr-FR"])).toBe("en-US");
  });
});

describe("the page's code and the built file", () => {
  it("never writes HTML from strings", () => {
    for (const f of ["ui.ts", "main.ts", "i18n.ts", "check.ts"]) {
      const src = readFileSync(join(__dirname, f), "utf8");
      expect(src, f).not.toMatch(/innerHTML|outerHTML|insertAdjacentHTML|document\.write|DOMParser|createContextualFragment/);
    }
  });

  it("the committed page is what the sources give, loads nothing, and is small", { timeout: 60_000 }, () => {
    execFileSync(process.execPath, [join(REPO, "tools/check-page/build.mjs"), "--check"], { cwd: REPO, stdio: "pipe" });
    const html = readFileSync(join(REPO, "docs/book-spec/check/onedesk-check.html"), "utf8");
    expect(html).not.toMatch(/https?:\/\//);
    expect(html).not.toMatch(/<(script|link|img|iframe)[^>]+(src|href)=/i);
    expect(html).not.toMatch(/innerHTML|outerHTML|insertAdjacentHTML|document\.write/);
    expect(html).toContain("connect-src 'none'");
    expect(Buffer.byteLength(html)).toBeLessThanOrEqual(150 * 1024);
  });
});
