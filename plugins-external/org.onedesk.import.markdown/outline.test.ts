import { describe, expect, it } from "vitest";
// @ts-ignore plain JS module, no types
import { compareNames, frontMatter, leadingTitle, readOutline, refName, splitHeadings, withImages } from "./outline.js";

/** A folder in memory: path → text (a folder is any path that others start with). */
function fsOf(files: Record<string, string>) {
  const all = Object.keys(files);
  return {
    list: async (p: string) => {
      const pre = p.endsWith("/") ? p : `${p}/`;
      const names = new Map<string, boolean>();
      for (const f of all) {
        if (!f.startsWith(pre)) continue;
        const rest = f.slice(pre.length);
        const i = rest.indexOf("/");
        names.set(i < 0 ? rest : rest.slice(0, i), i >= 0);
      }
      return [...names].map(([name, dir]) => ({ name, dir, path: `${pre}${name}` }));
    },
    read: async (p: string) => {
      if (!(p in files)) throw new Error("notFound");
      return files[p];
    },
  };
}

const flat = (nodes: any[], depth = 0): string[] =>
  nodes.flatMap((n) => (n.group ? [`${"  ".repeat(depth)}[${n.name}]`, ...flat(n.children, depth + 1)] : [`${"  ".repeat(depth)}${n.name}`]));

describe("ordering", () => {
  it("numbers by value, README first, the rest by name", () => {
    const names = ["10-end.md", "b.md", "2-two.md", "README.md", "a.md", "1-one.md"];
    expect([...names].sort(compareNames)).toEqual(["README.md", "1-one.md", "2-two.md", "10-end.md", "a.md", "b.md"]);
  });
});

describe("front matter and titles", () => {
  it("title, tags (both ways), description, the rest kept", () => {
    const a = frontMatter("---\ntitle: \"Hello\"\ntags: [x, \"y\"]\ndescription: About it\nauthor: Ann\n---\nBody");
    expect(a.meta).toEqual({ title: "Hello", tags: ["x", "y"], description: "About it", rest: ["author: Ann"] });
    expect(a.body).toBe("Body");
    const b = frontMatter("---\ntags:\n  - one\n  - '#two'\n---\n");
    expect(b.meta.tags).toEqual(["one", "two"]);
    expect(frontMatter("no front matter").meta).toBeNull();
  });

  it("a first line `# Title` names the page and leaves the text", () => {
    expect(leadingTitle("\n# Hi there #\n\nText")).toEqual({ title: "Hi there", body: "Text" });
    expect(leadingTitle("Text\n# Later").title).toBe("");
  });

  it("names with the reference marks in them are escaped", () => {
    expect(refName("A/B#C|D")).toBe("A\\/B\\#C\\|D");
  });
});

describe("a folder becomes a book's outline", () => {
  // Obsidian-like: three levels, front matter, wiki links, Chinese and Japanese names, a broken link, a picture, a PDF.
  const files: Record<string, string> = {
    "/v/README.md": "# Field Notes\n\nWhat this is.",
    "/v/.obsidian/app.json": "{}",
    "/v/._README.md": "junk",
    "/v/1-basics/README.md": "# Basics\n\nThe start. See [[歩き方]] and [[missing page]].",
    "/v/1-basics/2-walking.md": "---\ntitle: 歩き方\ntags: [walk]\n---\nStep by step. ![a map](../pics/map.png)\n\n`[[not a link]]`",
    "/v/1-basics/10-running.md": "Run. Back to [the basics](README.md#the-start) or [walking](2-walking.md).",
    "/v/1-basics/deeper/更深.md": "# 更深的一层\n\nDeep. ![[map.png]] and [[10-running|run fast]].",
    "/v/2-more.md": "Plain page, no title. A [site](https://example.com) and a [[Field Notes]] mention.",
    "/v/pics/map.png": "PNG",
    "/v/pics/unused.png": "PNG",
    "/v/paper.pdf": "%PDF",
  };

  it("chapters, pages, order, names, tags, and what was left out", async () => {
    const o = await readOutline(fsOf(files), "/v", { folderName: "v" });
    expect(o.stopped).toBe(false);
    expect(o.name).toBe("Field Notes");
    expect(flat(o.nodes)).toEqual([
      "Field Notes",
      "[Basics]",
      "  Basics",
      "  歩き方",
      "  10-running",
      "  [deeper]",
      "    更深的一层",
      "2-more",
    ]);
    const walk = o.nodes[1].children[1];
    expect(walk.tags).toEqual(["walk"]);
    expect(o.skipped).toEqual(["paper.pdf", "pics/unused.png"]);
    expect(o.pages).toBe(6);
  });

  it("links become stand-ins for the book's references (by page key); a broken one stays plain text and is listed", async () => {
    const o = await readOutline(fsOf(files), "/v", { folderName: "v" });
    const keyOf = (name: string) => {
      const find = (ns: any[]): any => ns.map((n) => (n.group ? find(n.children) : n.name === name ? n : null)).find(Boolean);
      return find(o.nodes);
    };
    const [welcome, basics, walk, run, deep, more] = ["Field Notes", "Basics", "歩き方", "10-running", "更深的一层", "2-more"].map(keyOf);
    expect(basics.text).toBe(`The start. See [[@${walk.key}]] and missing page.`);
    expect(run.text).toBe(`Run. Back to the basics（[[@${basics.key}#the start]]） or walking（[[@${walk.key}]]）.`);
    expect(deep.text).toBe(`Deep. ![](<od-image:pics/map.png>) and run fast（[[@${run.key}]]）.`);
    expect(walk.text).toContain("![a map](<od-image:pics/map.png>)");
    expect(walk.text).toContain("`[[not a link]]`");
    expect(more.text).toBe(`Plain page, no title. A [site](https://example.com) and a [[@${welcome.key}]] mention.`);
    expect(o.broken).toEqual([{ page: "1-basics/README.md", link: "[[missing page]]" }]);
    expect(o.images).toEqual([{ rel: "pics/map.png", path: "/v/pics/map.png" }]);
    expect(withImages(walk.text, new Map([["pics/map.png", "f".repeat(64)]]))).toContain(`![a map](blob:${"f".repeat(64)})`);
    // Every page and chapter has its own key.
    const keys: string[] = [];
    const all = (ns: any[]) => ns.forEach((n) => (keys.push(n.key), n.group && all(n.children)));
    all(o.nodes);
    expect(new Set(keys).size).toBe(keys.length);
  });

  it("split at headings: a book's own export comes back as its chapters and pages, pictures and links too", async () => {
    const md = [
      "# Maths",
      "",
      "## Contents",
      "",
      "- Lesson 1",
      "- Part two",
      "  - Lesson 2",
      "",
      "## Chapter 1 Lesson 1",
      "",
      "One. ![p](<images/abc.png>) See [[Lesson 2]].",
      "",
      "## Chapter 2 Part two",
      "",
      "### Section 1 Lesson 2",
      "",
      "Two.",
    ].join("\n");
    const o = await readOutline(fsOf({ "/e/Maths.md": md, "/e/images/abc.png": "PNG" }), "/e", { folderName: "e", split: true });
    expect(o.name).toBe("Maths");
    expect(flat(o.nodes)).toEqual(["Lesson 1", "[Part two]", "  Lesson 2"]);
    const l2 = o.nodes[1].children[0];
    expect(o.nodes[0].text).toBe(`One. ![p](<od-image:images/abc.png>) See [[@${l2.key}]].`);
    expect(o.skipped).toEqual([]);
  });

  it("two of the same name side by side are told apart", async () => {
    const o = await readOutline(fsOf({ "/d/a.md": "# Same", "/d/b.md": "# Same" }), "/d", { folderName: "d" });
    expect(flat(o.nodes)).toEqual(["Same", "Same (2)"]);
  });

  it("more files than allowed: stops before reading any", async () => {
    const many: Record<string, string> = {};
    for (let i = 0; i < 12; i++) many[`/m/${i}.md`] = "x";
    const o = await readOutline(fsOf(many), "/m", { max: 10 });
    expect(o.stopped).toBe(true);
    expect(o.files).toBe(11);
  });
});

describe("one exported file split back at its headings", () => {
  it("the numbers a contents puts before titles come off when most headings have one", () => {
    const zh = splitHeadings("# 书\n\n## 第一章 开头\n\n一\n\n## 第二章 后来\n\n二\n\n## 2024 年的事\n\n三");
    expect(zh.sections.map((x: any) => x.name)).toEqual(["开头", "后来", "2024 年的事"]);
    const plain = splitHeadings("# B\n\n## 2024 in review\n\nx\n\n## Plans\n\ny\n\n## Notes\n\nz");
    expect(plain.sections.map((x: any) => x.name)).toEqual(["2024 in review", "Plans", "Notes"]);
  });

  it("the book, its chapters and pages; the contents list left out", () => {
    const md = [
      "# Maths",
      "",
      "A subtitle",
      "",
      "## Contents",
      "",
      "- Lesson 1",
      "- Part two",
      "  - Lesson 2",
      "",
      "## Lesson 1",
      "",
      "One.",
      "",
      "## Part two",
      "",
      "Intro to part two.",
      "",
      "### Lesson 2",
      "",
      "```",
      "## not a heading",
      "```",
    ].join("\n");
    const s = splitHeadings(md);
    expect(s.title).toBe("Maths");
    expect(s.intro).toBe("A subtitle");
    expect(s.sections.map((x: any) => [x.name, x.text, x.children.map((c: any) => c.name)])).toEqual([
      ["Lesson 1", "One.", []],
      ["Part two", "Intro to part two.", ["Lesson 2"]],
    ]);
    expect(s.sections[1].children[0].text).toBe("```\n## not a heading\n```");
  });
});
