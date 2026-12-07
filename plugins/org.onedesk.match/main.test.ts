import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
// @ts-ignore plain JS module, no types
import plugin from "./main.js";
import { checkView, registry } from "../_testing/view-check";

const manifest = JSON.parse(readFileSync(new URL("./manifest.json", import.meta.url), "utf8"));
const locale = (f: string) => JSON.parse(readFileSync(new URL(`./locales/${f}.json`, import.meta.url), "utf8"));
const ZH = locale("zh-CN");
const EN = locale("en-US");
const t = (key: string) => ({ "en-US": EN[key] ?? key, "zh-CN": ZH[key] ?? key });
const P = "org.onedesk.match";
const say = (key: string, vars: Record<string, string | number> = {}) => Object.entries(vars).reduce((s, [k, v]) => s.split(`{${k}}`).join(String(v)), ZH[key] as string);

/** Strategy pages, the memberships held here, contacts; `interfaces.call` reaches the pages here. */
function world(pages: Record<string, { kind: string; body: Record<string, any> }>, orgs: any[] = [], contacts: any[] = []) {
  const { actions } = registry(plugin);
  const calls: string[] = [];
  const host: any = {
    letters: {
      async me() {
        return { name: "我", orgs };
      },
      async contacts() {
        return contacts;
      },
    },
    interfaces: {
      async call(_i: string, _a: string, input: any, o: { resource: string }) {
        calls.push(o.resource);
        return { data: (await actions.match(ctx(o.resource), input)).data };
      },
    },
  };
  const ctx = (id: string, extra: Record<string, any> = {}) => ({ t, locale: "zh-CN", host, params: {}, resource: { id, kind: `${P}:${pages[id]!.kind}`, name: id, body: pages[id]!.body }, ...extra });
  const match = async (id: string, input: any) => (await actions.match(ctx(id), input)).data;
  return { ctx, match, calls };
}

const call = (forPart: any, subject = "居家办公情况调查") => ({ call: { for: forPart, who: { kind: "anyone" }, answer: { signed: true, anonymous: "open" } }, subject, from: { name: "张三", fingerprint: "Z", known: "unchecked" }, via: { listing: "https://example.org/calls" } });

describe("the manifest", () => {
  it("five kinds, each a strategy implementing onedesk.match/1; on the New menu; three languages", () => {
    expect(manifest.contributes.kinds.map((k: any) => k.id)).toEqual(["all", "tags", "places", "facts", "bySource"]);
    expect(manifest.implements["onedesk.match/1"]).toEqual({ actions: ["match"], kind: "all", kinds: ["tags", "places", "facts", "bySource"] });
    expect(manifest.contributes.menus.new).toEqual(["all", "tags", "places", "facts", "bySource"]);
    // Nothing leaves this computer: no network, no files.
    expect(manifest.requires).toEqual({ resources: true });
    for (const f of ["en-US", "ja-JP"]) expect(Object.keys(locale(f)).sort(), f).toEqual(Object.keys(ZH).sort());
  });
});

describe("the five strategies (§7.2)", () => {
  it("take everything", async () => {
    const w = world({ a: { kind: "all", body: {} } });
    expect(await w.match("a", call({}))).toEqual({ result: "yes", why: ZH["why.all"] });
  });

  it("by tags: an unwanted word is no; enough wanted words (in tags, subject or description) is yes", async () => {
    const w = world({
      t: { kind: "tags", body: { want: [{ word: "中文教育" }, { word: "东京" }], avoid: [{ word: "广告" }], atLeast: 1 } },
      t2: { kind: "tags", body: { want: [{ word: "中文教育" }, { word: "东京" }], avoid: [], atLeast: 2 } },
      t3: { kind: "tags", body: { want: [], avoid: [{ word: "广告" }] } },
    });
    expect(await w.match("t", call({ tags: ["中文教育"] }))).toEqual({ result: "yes", why: say("why.tags.yes", { words: "中文教育" }) });
    expect((await w.match("t", call({ text: "面向东京的老师" }))).result).toBe("yes");
    expect(await w.match("t", call({ tags: ["中文教育", "广告"] }))).toEqual({ result: "no", why: say("why.tags.avoid", { word: "广告" }) });
    expect(await w.match("t", call({ tags: ["数学"] }))).toEqual({ result: "no", why: ZH["why.tags.none"] });
    expect(await w.match("t2", call({ tags: ["中文教育"] }))).toEqual({ result: "no", why: say("why.tags.notEnough", { n: 1, need: 2 }) });
    expect((await w.match("t3", call({ tags: ["数学"] }))).result).toBe("yes");
  });

  it("by place or organisation: “Japan” holds “Japan/Tokyo”; Osaka is not Tokyo; organisations from the memberships held here", async () => {
    const w = world({ tokyo: { kind: "places", body: { places: [{ place: "日本/东京" }] } }, osaka: { kind: "places", body: { places: [{ place: "日本 / 大阪" }] } }, none: { kind: "places", body: {} } }, [{ root: "ORG", name: "某某学会" }]);
    expect(await w.match("tokyo", call({ places: ["日本/东京"] }))).toEqual({ result: "yes", why: say("why.places.yes", { place: "日本/东京" }) });
    expect((await w.match("tokyo", call({ places: ["日本"] }))).result).toBe("yes");
    expect(await w.match("osaka", call({ places: ["日本/东京"] }))).toEqual({ result: "no", why: say("why.places.no", { theirs: "东京", mine: "大阪" }) });
    // A call for a smaller place than mine does not hold me.
    expect((await w.match("tokyo", call({ places: ["日本/东京/新宿"] }))).result).toBe("no");
    expect(await w.match("none", call({ places: ["日本"] }))).toEqual({ result: "unsure", why: ZH["why.places.noneMine"] });
    expect(await w.match("none", call({ orgs: ["ORG"] }))).toEqual({ result: "yes", why: say("why.orgs.yes", { org: "某某学会" }) });
    expect(await w.match("none", call({ orgs: ["OTHER"] }))).toEqual({ result: "no", why: ZH["why.orgs.no"] });
    expect(await w.match("none", call({}))).toEqual({ result: "yes", why: ZH["why.places.open"] });
  });

  it("by my situation: my answer among those that fit passes; another is no; a question I have not written is unsure", async () => {
    const w = world({ me: { kind: "facts", body: { facts: [{ key: "职业", value: "教师" }, { key: "语言", value: "中文，日语" }] } } });
    const facts = (f: any[]) => call({ facts: f });
    expect(await w.match("me", facts([{ key: "职业", any: ["教师", "讲师"] }, { key: "语言", any: ["日语"] }]))).toEqual({ result: "yes", why: say("why.facts.yes", { keys: "职业、语言" }) });
    expect(await w.match("me", facts([{ key: "职业", any: ["医生"] }]))).toEqual({ result: "no", why: say("why.facts.no", { key: "职业", any: "医生", mine: "教师" }) });
    expect(await w.match("me", facts([{ key: "职业", any: ["教师"] }, { key: "年龄段", any: ["30-39"] }]))).toEqual({ result: "unsure", why: say("why.facts.missing", { keys: "年龄段" }) });
    // A “no” wins over an “unsure”.
    expect((await w.match("me", facts([{ key: "年龄段", any: ["30-39"] }, { key: "职业", any: ["医生"] }]))).result).toBe("no");
  });

  it("by source: the first row that fits hands it on; the rest goes to “the rest”; a page pointing to itself is unsure", async () => {
    const w = world(
      {
        src: { kind: "bySource", body: { rows: [{ source: "person", who: "c1", strategy: "all" }, { source: "listing", listing: "example.org", strategy: "osaka" }], rest: "" } },
        all: { kind: "all", body: {} },
        osaka: { kind: "places", body: { places: [{ place: "日本/大阪" }] } },
        loop: { kind: "bySource", body: { rows: [], rest: "loop" } },
      },
      [],
      [{ id: "c1", fingerprint: "Z" }],
    );
    expect((await w.match("src", call({ places: ["日本/东京"] }))).result).toBe("yes");
    expect(w.calls).toEqual(["all"]);
    const other = { ...call({ places: ["日本/东京"] }), from: { fingerprint: "Y" } };
    expect((await w.match("src", other)).result).toBe("no");
    expect(w.calls).toEqual(["all", "osaka"]);
    expect(await w.match("src", { ...other, via: { post: "m1" } })).toEqual({ result: "yes", why: ZH["why.source.rest"] });
    expect(await w.match("loop", call({}))).toEqual({ result: "unsure", why: ZH["why.source.self"] });
  });
});

describe("the pages", () => {
  it("each strategy's page: what it does, its fields, where to choose it; my situation stays here", async () => {
    const w = world({ a: { kind: "all", body: {} }, t: { kind: "tags", body: {} }, p: { kind: "places", body: {} }, f: { kind: "facts", body: {} }, s: { kind: "bySource", body: {} } }, [{ root: "ORG", name: "某某学会" }]);
    const { pages } = registry(plugin);
    for (const [id, kind] of [["a", "all"], ["t", "tags"], ["p", "places"], ["f", "facts"], ["s", "bySource"]]) {
      const v = await pages[kind!].render(w.ctx(id!));
      checkView(v.view);
      expect(v.view[0].text).toBe(ZH[`page.${kind}`]);
    }
    expect((await pages.places.render(w.ctx("p"))).view.find((n: any) => n.id === "orgs").text).toBe(say("page.orgs", { orgs: "某某学会" }));
    expect((await pages.facts.render(w.ctx("f"))).view.find((n: any) => n.id === "private").text).toBe(ZH["page.private"]);
    const s = await pages.bySource.render(w.ctx("s"));
    expect(s.view.find((n: any) => n.id === "strategy").fields[0].columns.map((c: any) => c.name)).toEqual(["source", "listing", "who", "strategy"]);
  });
});
