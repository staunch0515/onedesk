// @vitest-environment jsdom
import "../../design/testing/jsdom-setup";
import { act, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { qrPath } from "../../design";
import { createMockClient } from "../protocol/mock";
import type { ReadableLayout } from "../protocol/generated";
import { kernelLikeClient, renderInShell } from "../testing/harness";
import { checkAddress, checkLink, ReadableLetter, ReadableLetterMaker, toBase64 } from "./readable-letter";

type Handler = (topic: string, payload?: unknown) => void;

const LAYOUT: ReadableLayout = {
  id: "L1",
  subject: "Issue note CK-003",
  signer: { name: "Shop", fingerprint: "33AE B0A0 CB6C 2B9C 01B0 0AA9 C742 5F78", at: 1796500000000 },
  code: "KST7-72Z6-2Y9D",
  pages: [
    { name: "CK-003", facts: { number: "CK-003", amount: "1280.00", currency: "CNY" }, text: "Total 1280.00" },
    { name: "Note", facts: {}, text: "" },
  ],
};

function setup(platform: { pdfOfView?: (r: unknown) => Promise<Uint8Array> }, config: string | null = null) {
  const mock = createMockClient({ fresh: true, quiet: true });
  const handlers = new Map<string, Handler[]>();
  const readablePdf = vi.fn(async () => undefined);
  const client = kernelLikeClient(mock, {
    letter: { inspect: vi.fn(), receive: vi.fn(), readablePdf } as never,
    platform: platform as never,
    workspace: { ...mock.workspace, getConfig: async () => config } as never,
    events: {
      subscribe: (topic: string, h: Handler) => {
        handlers.set(topic, [...(handlers.get(topic) ?? []), h]);
        return () => handlers.set(topic, (handlers.get(topic) ?? []).filter((x) => x !== h));
      },
    } as never,
  });
  renderInShell(client, <ReadableLetterMaker />);
  const send = (payload: unknown) => act(() => (handlers.get("letter.layoutReadable") ?? []).forEach((h) => h("letter.layoutReadable", payload)));
  return { readablePdf, send };
}

describe("readable letters: the sheet people read (D595, D597)", () => {
  it("shows what the letter says: subject, issuer and fingerprint, each page's facts and text; no address unless one is set", () => {
    renderInShell(kernelLikeClient(createMockClient({ fresh: true, quiet: true }), {}), <ReadableLetter layout={LAYOUT} address={null} />);
    expect(screen.getByText("Issue note CK-003")).toBeTruthy();
    expect(screen.getByText(/Issued by Shop/)).toBeTruthy();
    expect(screen.getByText(/33AE B0A0/)).toBeTruthy();
    expect(screen.getByText("1280.00")).toBeTruthy();
    expect(screen.getByText("This page has no readable form.")).toBeTruthy();
    expect(screen.getByText(/Check it with “Check a document…” in OneDesk/)).toBeTruthy();
    expect(screen.getByText("Check number KST7-72Z6-2Y9D")).toBeTruthy();
    // No address set: no link, no QR code.
    expect(document.querySelector("a")).toBeNull();
    expect(document.querySelector(".od-qr")).toBeNull();
  });

  it("with an address: a link and a QR code carrying the address and the check number only", () => {
    renderInShell(kernelLikeClient(createMockClient({ fresh: true, quiet: true }), {}), <ReadableLetter layout={LAYOUT} address="https://check.example" />);
    expect(document.querySelector("a")?.getAttribute("href")).toBe("https://check.example#KST7-72Z6-2Y9D");
    expect(document.querySelector(".od-qr path")?.getAttribute("d")).toBe(qrPath("https://check.example#KST7-72Z6-2Y9D").d);
    expect(screen.getByText(/open https:\/\/check.example \(only this address counts\)/)).toBeTruthy();
  });

  it("only an address a browser opens is printed", () => {
    expect(checkAddress(" https://check.example/ ")).toBe("https://check.example/");
    expect(checkAddress("javascript:alert(1)")).toBeNull();
    expect(checkAddress("")).toBeNull();
    expect(checkAddress(null)).toBeNull();
    expect(checkLink("https://c.example", "AAAA-BBBB-CCCC")).toBe("https://c.example#AAAA-BBBB-CCCC");
    expect(toBase64(new Uint8Array([37, 80, 68, 70, 0, 255]))).toBe("JVBERgD/");
  });

  it("the window draws the sheet, makes its PDF and answers; the web version says it cannot", async () => {
    let hidden = false;
    const pdfOfView = vi.fn(async () => ((hidden = document.documentElement.hasAttribute("data-od-sheet")), new Uint8Array([37, 80, 68, 70])));
    const { readablePdf, send } = setup({ pdfOfView });
    send(LAYOUT);
    await waitFor(() => expect(readablePdf).toHaveBeenCalledWith("L1", "JVBERg==", undefined));
    expect(pdfOfView).toHaveBeenCalledTimes(1);
    // While it was made, the rest of the window was hidden; afterwards it is back.
    expect(hidden).toBe(true);
    await waitFor(() => expect(document.documentElement.hasAttribute("data-od-sheet")).toBe(false));
    await waitFor(() => expect(document.querySelector(".od-sheet")).toBeNull());

    const web = setup({});
    web.send({ ...LAYOUT, id: "L2" });
    await waitFor(() => expect(web.readablePdf).toHaveBeenCalledWith("L2", null, "notHere"));
  });

  it("a PDF that could not be made is said so", async () => {
    const { readablePdf, send } = setup({ pdfOfView: async () => Promise.reject(new Error("no")) });
    send(LAYOUT);
    await waitFor(() => expect(readablePdf).toHaveBeenCalledWith("L1", null, "failed"));
  });
});

describe("readable letters: the check page address (D597)", () => {
  it("empty by default; a good address is kept, a bad one is not", async () => {
    const { fireEvent } = await import("@testing-library/react");
    const { ReadableSection } = await import("./readable-letter");
    const mock = createMockClient({ fresh: true, quiet: true });
    const setConfig = vi.fn(async () => undefined);
    const client = kernelLikeClient(mock, {
      letter: { inspect: vi.fn(), receive: vi.fn(), readablePdf: vi.fn() } as never,
      workspace: { ...mock.workspace, getConfig: async () => null, setConfig } as never,
    });
    renderInShell(client, <ReadableSection />);
    const input = (await screen.findByLabelText("Check page address")) as HTMLInputElement;
    expect(input.value).toBe("");
    fireEvent.change(input, { target: { value: "javascript:alert(1)" } });
    expect(screen.getByText(/An address starting with https:\/\//)).toBeTruthy();
    fireEvent.blur(input);
    expect(setConfig).not.toHaveBeenCalled();
    fireEvent.change(input, { target: { value: "https://check.example" } });
    fireEvent.blur(input);
    await waitFor(() => expect(setConfig).toHaveBeenCalledWith("letters.checkPage", "https://check.example"));
  });
});
