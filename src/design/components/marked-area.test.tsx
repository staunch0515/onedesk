// @vitest-environment jsdom
import "../testing/jsdom-setup";
import { render } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { anchorMark, areaText, MarkedArea, selectionIn } from "./marked-area";

describe("anchorMark (D553)", () => {
  const text = "the cat sat on the mat, the cat ran";
  it("takes the place it was at when the words there are its words", () => {
    expect(anchorMark(text, { exact: "cat", start: 4, end: 7 })).toEqual([4, 7]);
  });
  it("finds the words by what stands before and after them when the place moved", () => {
    expect(anchorMark("Now " + text, { exact: "cat", prefix: "mat, the ", start: 28, end: 31 })).toEqual([32, 35]);
    expect(anchorMark(text, { exact: "cat", suffix: " ran" })).toEqual([28, 31]);
  });
  it("takes the one place the words are, and gives up when they are in several or none", () => {
    expect(anchorMark(text, { exact: "ran" })).toEqual([32, 35]);
    expect(anchorMark(text, { exact: "cat" })).toBeNull();
    expect(anchorMark(text, { exact: "dog" })).toBeNull();
    expect(anchorMark(text, { exact: "" })).toBeNull();
  });
});

describe("selectionIn (D553)", () => {
  it("gives the selected words, where they are and a few words around them; nothing outside the area", () => {
    const { container } = render(
      <div>
        <p id="before">Outside.</p>
        <MarkedArea areaKey="k">
          <p>
            First <b>bold</b> words here.
          </p>
        </MarkedArea>
      </div>,
    );
    const area = container.querySelector("[data-od-marked]") as HTMLElement;
    expect(areaText(area)).toBe("First bold words here.");
    const bold = container.querySelector("b")!.firstChild!;
    const sel = document.getSelection()!;
    const r = document.createRange();
    r.setStart(bold, 1);
    r.setEnd(container.querySelector(".od-marked__content p")!.lastChild!, 6);
    sel.removeAllRanges();
    sel.addRange(r);
    expect(selectionIn(area)).toEqual({ exact: "old words", prefix: "First b", suffix: " here.", start: 7, end: 16 });
    // A selection that starts outside counts from the start of the area.
    const r2 = document.createRange();
    r2.setStart(container.querySelector("#before")!.firstChild!, 2);
    r2.setEnd(bold, 2);
    sel.removeAllRanges();
    sel.addRange(r2);
    expect(selectionIn(area)?.exact).toBe("First bo");
    // Only outside, or nothing selected.
    const r3 = document.createRange();
    r3.setStart(container.querySelector("#before")!.firstChild!, 0);
    r3.setEnd(container.querySelector("#before")!.firstChild!, 3);
    sel.removeAllRanges();
    sel.addRange(r3);
    expect(selectionIn(area)).toBeNull();
    sel.removeAllRanges();
    expect(selectionIn(area)).toBeNull();
  });
});
