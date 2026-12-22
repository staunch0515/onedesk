// @vitest-environment jsdom
import "../testing/jsdom-setup";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { Logo } from "./logo";
import { SignInFrame } from "./sign-in-frame";

const tokens = readFileSync(join(process.cwd(), "src/design/tokens.css"), "utf8");

describe("Logo (D1000)", () => {
  it("is one picture named OneDesk", () => {
    render(<Logo />);
    expect(screen.getByRole("img", { name: "OneDesk" })).toBeTruthy();
  });

  it("heads the web version's sign-in page", () => {
    render(<SignInFrame title="Sign in">x</SignInFrame>);
    expect(screen.getByRole("img", { name: "OneDesk" })).toBeTruthy();
  });

  it("uses dark text in the light theme and white text in both dark ones", () => {
    const uses = [...tokens.matchAll(/--logo-lockup:\s*url\("\.\/assets\/logo\/([\w-]+)\.svg"\)/g)].map((m) => m[1]);
    expect(uses).toEqual(["lockup-horizontal-color", "lockup-horizontal-white", "lockup-horizontal-white"]);
  });
});
