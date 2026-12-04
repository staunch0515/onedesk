// @vitest-environment jsdom
import "../testing/jsdom-setup";
import { describe, expect, it } from "vitest";
import { preparePrint, stillLoading } from "./print";

describe("printing (D582)", () => {
  it("copies the view into the one thing on paper, with what was typed into its fields; taken away after", () => {
    const area = document.createElement("div");
    area.innerHTML = `<p>Voucher</p><input id="a" /><textarea id="b"></textarea><input id="c" type="checkbox" />`;
    document.body.appendChild(area);
    (area.querySelector("#a") as HTMLInputElement).value = "42.00";
    (area.querySelector("#b") as HTMLTextAreaElement).value = "paid";
    (area.querySelector("#c") as HTMLInputElement).checked = true;

    const done = preparePrint(area);
    const roots = document.querySelectorAll(".od-print-root");
    expect(roots).toHaveLength(1);
    const root = roots[0]!;
    expect(root.getAttribute("data-theme")).toBe("light");
    expect(root.textContent).toContain("Voucher");
    expect(root.querySelector("#a")!.getAttribute("value")).toBe("42.00");
    expect(root.querySelector("#b")!.textContent).toBe("paid");
    expect(root.querySelector("#c")!.hasAttribute("checked")).toBe(true);
    expect(document.documentElement.classList.contains("od-printing")).toBe(true);

    // Printing again replaces the copy; never two.
    const again = preparePrint(area);
    expect(document.querySelectorAll(".od-print-root")).toHaveLength(1);
    again();
    done();
    expect(document.querySelectorAll(".od-print-root")).toHaveLength(0);
    expect(document.documentElement.classList.contains("od-printing")).toBe(false);
    area.remove();
  });

  it("knows when a part is still being fetched", () => {
    const area = document.createElement("div");
    area.innerHTML = `<div data-od-loading=""></div>`;
    expect(stillLoading(area)).toBe(true);
    area.innerHTML = `<div></div>`;
    expect(stillLoading(area)).toBe(false);
  });
});
