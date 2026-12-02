import { readFileSync } from "node:fs";
import { describe, expect, it, vi } from "vitest";
// @ts-ignore plain JS module, no types
import plugin, { authParts, buildRequest, joinUrl, paramNames, fillParams, keepOf, loginOf } from "./main.js";
import { RENDER_KEYS, checkActionResult, checkView, onlyKeys, registry } from "../../plugins/_testing/view-check";

const load = (f: string) => JSON.parse(readFileSync(new URL(`./locales/${f}.json`, import.meta.url), "utf8")) as Record<string, string>;
const EN = load("en-US");
const ZH = load("zh-CN");
const JA = load("ja-JP");
const t = (key: string) => ({ "en-US": EN[key], "zh-CN": ZH[key], "ja-JP": JA[key] });

type Host = Record<string, any>;
function fakeHost(over: Host = {}): Host {
  return {
    params: { get: vi.fn(async () => ({ found: false, value: "", sourceName: "" })) },
    network: { request: vi.fn(async () => ({ status: 200, statusText: "OK", headers: { "content-type": "text/plain" }, body: "hello", truncated: false })) },
    ...over,
  };
}
const SECRET = "keychain-name-1";
const conn = (body: Record<string, unknown>) => ({ id: "c1", body: { url: "https://api.example.com/v1", auth: "none", authName: "", headers: "", testPath: "", ...body } });
const ctxOf = (host: Host, resource: unknown, extra: Record<string, unknown> = {}) => ({ target: "resource:c1", locale: "en-US", host, t, params: {}, resource, ...extra });

describe("connection: request building", () => {
  it("none: no auth added", () => {
    const r = buildRequest(ctxOf({}, null), conn({}).body, { path: "/items" });
    expect(r).toEqual({ method: "GET", url: "https://api.example.com/v1/items" });
  });
  it("bearer: Authorization header with a secret reference, never a value", () => {
    const r = buildRequest(ctxOf({}, null), conn({ auth: "bearer", secret: { secret: SECRET } }).body, { path: "items" });
    expect(r.headers).toEqual({ Authorization: `Bearer {{secret:${SECRET}}}` });
  });
  it("basic: the host builds base64(user:secret); only the reference and the user name are in the request", () => {
    const body = conn({ auth: "basic", username: "aladdin", secret: { secret: SECRET } }).body;
    expect(authParts(body).header).toEqual(["Authorization", `Basic {{secret:${SECRET}|basic:aladdin}}`]);
    expect(buildRequest(ctxOf({}, null), body, {}).headers).toEqual({ Authorization: `Basic {{secret:${SECRET}|basic:aladdin}}` });
  });
  it("basic: a user name is required and cannot hold a colon", () => {
    const base = { auth: "basic", secret: { secret: SECRET } };
    expect(() => buildRequest(ctxOf({}, null), conn({ ...base }).body, {})).toThrow(EN["error.noUsername"]);
    expect(() => buildRequest(ctxOf({}, null), conn({ ...base, username: "a:b" }).body, {})).toThrow(EN["error.badUsername"]);
  });
  it("custom header: uses the given name and replaces a caller's header of the same name", () => {
    const body = conn({ auth: "header", authName: "X-Api-Key", secret: { secret: SECRET }, headers: "x-api-key: old\nAccept: a/b" }).body;
    const r = buildRequest(ctxOf({}, null), body, { path: "/x", headers: { "X-API-KEY": "evil", "X-Other": "1" } });
    expect(r.headers).toEqual({ Accept: "a/b", "X-Other": "1", "X-Api-Key": `{{secret:${SECRET}}}` });
  });
  it("query: appends name={{secret|url}} (the host percent-encodes it) after the caller's own pairs, encoded", () => {
    const body = conn({ auth: "query", authName: "api_key", secret: { secret: SECRET } }).body;
    const r = buildRequest(ctxOf({}, null), body, { path: "/x", query: { q: "a b&c" } });
    expect(r.url).toBe(`https://api.example.com/v1/x?q=a%20b%26c&api_key={{secret:${SECRET}|url}}`);
  });
  it("an auth method that needs a secret refuses to run without one; a bad header name is refused", () => {
    expect(() => buildRequest(ctxOf({}, null), conn({ auth: "bearer" }).body, {})).toThrow(EN["error.noSecret"]);
    expect(() => buildRequest(ctxOf({}, null), conn({ auth: "header", authName: "bad name", secret: { secret: SECRET } }).body, {})).toThrow(EN["error.noAuthName"]);
    expect(() => buildRequest(ctxOf({}, null), conn({}).body, { headers: { "a b": "1" } })).toThrow();
  });
  it("body: strings as given, objects as JSON, not for GET", () => {
    const b = conn({}).body;
    expect(buildRequest(ctxOf({}, null), b, { method: "post", body: { a: 1 } }).body).toBe('{"a":1}');
    expect(buildRequest(ctxOf({}, null), b, { method: "POST", body: "raw" }).body).toBe("raw");
    expect(buildRequest(ctxOf({}, null), b, { method: "GET", body: "raw" }).body).toBeUndefined();
    expect(() => buildRequest(ctxOf({}, null), b, { method: "TRACE" })).toThrow(EN["error.method"]);
  });
  it("a path cannot leave the connection's host", () => {
    expect(joinUrl("https://a.example/v1/", "https://evil.example/x")).toBeNull();
    expect(joinUrl("https://a.example/v1", "//evil.example/x")).toBe("https://a.example/v1/evil.example/x");
    expect(joinUrl("https://a.example", "/@evil.example")).toBe("https://a.example/@evil.example");
    expect(joinUrl("https://a.example", "\\evil")).toBeNull();
    expect(joinUrl("https://a.example/v1", "")).toBe("https://a.example/v1");
    expect(() => buildRequest(ctxOf({}, null), conn({}).body, { path: "http://evil.example" })).toThrow(EN["error.badPath"]);
    expect(() => buildRequest(ctxOf({}, null), conn({ url: "ftp://x" }).body, {})).toThrow(EN["error.badUrl"]);
  });
  it("environment: :name in the address is filled from the values", () => {
    expect(paramNames("https://:env_host/v1")).toEqual(["env_host"]);
    expect(fillParams("https://:env_host/v1", { env_host: "test.example.com" })).toBe("https://test.example.com/v1");
  });
});

describe("connection: a caller cannot name secrets", () => {
  const body = conn({ auth: "bearer", secret: { secret: SECRET } }).body;
  const ref = "{{secret:other}}";
  const bad: [string, Record<string, unknown>][] = [
    ["path", { path: `/x/${ref}` }],
    ["query value", { query: { a: ref } }],
    ["query name", { query: { [ref]: "1" } }],
    ["header value", { headers: { "X-Leak": `Bearer ${ref}` } }],
    ["header name", { headers: { [ref]: "1" } }],
    ["body text", { method: "POST", body: `a=${ref}` }],
    ["body object", { method: "POST", body: { nested: [{ k: ref }] } }],
    ["the connection's own secret", { path: `/x?k={{secret:${SECRET}}}` }],
  ];
  it.each(bad)("%s: refused before anything is sent", async (_name, input) => {
    expect(() => buildRequest(ctxOf({}, null), body, input)).toThrow(EN["error.secretRef"]);
    const { actions } = registry(plugin);
    const host = fakeHost();
    await expect(actions.request(ctxOf(host, conn({ auth: "bearer", secret: { secret: SECRET } })), input)).rejects.toThrow(EN["error.secretRef"]);
    expect(host.network.request).not.toHaveBeenCalled();
  });
  it("ordinary braces and the word secret are fine; the connection's own authentication still works", () => {
    const r = buildRequest(ctxOf({}, null), body, { method: "POST", path: "/secret", query: { q: "{{x}}" }, body: '{"secret": "{{name}}"}' });
    expect(r.headers).toEqual({ Authorization: `Bearer {{secret:${SECRET}}}` });
  });
});

describe("connection: plugin", () => {
  it("registers what the manifest declares", () => {
    const r = registry(plugin);
    expect(Object.keys(r.pages)).toEqual(["editor"]);
    expect(Object.keys(r.actions).sort()).toEqual(["request", "signIn", "signOut", "status", "test"]);
  });

  it("render: the secret field is a secret field and the saved resource never holds a value", async () => {
    const { pages } = registry(plugin);
    const out = await pages.editor.render(ctxOf(fakeHost(), conn({ auth: "bearer", secret: { secret: SECRET } })));
    expect(checkView(out.view)).toEqual([]);
    expect(onlyKeys(out, RENDER_KEYS)).toEqual([]);
    const auth = out.view.find((n: any) => n.id === "auth");
    expect(auth.fields.map((f: any) => f.name)).toEqual(["auth", "secret"]);
    expect(auth.fields[1]).toMatchObject({ kind: "secret", bind: "body.secret" });
    expect(JSON.stringify(out)).not.toContain("hunter2");
  });

  it("render: header/query show a name field; none shows only the method", async () => {
    const { pages } = registry(plugin);
    const names = async (auth: string) => (await pages.editor.render(ctxOf(fakeHost(), conn({ auth })))).view.find((n: any) => n.id === "auth").fields.map((f: any) => f.name);
    expect(await names("none")).toEqual(["auth"]);
    expect(await names("header")).toEqual(["auth", "authName", "secret"]);
    expect(await names("query")).toEqual(["auth", "authName", "secret"]);
    expect(await names("basic")).toEqual(["auth", "username", "secret"]);
  });

  it("render: an environment parameter in the address gets a strip with the environment value", async () => {
    const { pages } = registry(plugin);
    const host = fakeHost({ params: { get: vi.fn(async () => ({ found: true, value: "test.example.com", sourceName: "Test" })) } });
    const out = await pages.editor.render(ctxOf(host, conn({ url: "https://:env_host/v1" })));
    const strip = out.view.find((n: any) => n.id === "params");
    expect(strip.fields[0]).toMatchObject({ name: "env_host", param: true, envValue: "test.example.com", envSource: "Test" });
  });

  it("request: sends through the network host interface and returns the body", async () => {
    const { actions } = registry(plugin);
    const host = fakeHost();
    const res = await actions.request(ctxOf(host, conn({ auth: "bearer", secret: { secret: SECRET } })), { path: "/items", query: { a: "1" } });
    expect(checkActionResult(res)).toEqual([]);
    expect(res.output).toEqual({ type: "text", text: "hello" });
    expect(host.network.request).toHaveBeenCalledWith({ method: "GET", url: "https://api.example.com/v1/items?a=1", headers: { Authorization: `Bearer {{secret:${SECRET}}}` } });
  });

  it("request: inline gives status, headers and body as JSON; the secret value is not in the result", async () => {
    const { actions } = registry(plugin);
    const res = await actions.request(ctxOf(fakeHost(), conn({ auth: "bearer", secret: { secret: SECRET } })), { inline: true });
    expect(JSON.parse(res.output.text)).toMatchObject({ status: 200, body: "hello" });
    expect(res.output.text).not.toContain("{{secret");
  });

  it("request: without a connection fails; a network error carries its code", async () => {
    const { actions } = registry(plugin);
    await expect(actions.request(ctxOf(fakeHost(), undefined), {})).rejects.toThrow(EN["error.noConnection"]);
    const host = fakeHost({ network: { request: async () => { throw Object.assign(new Error("x"), { code: "denied", params: { reason: "notAllowed" } }); } } });
    await expect(actions.request(ctxOf(host, conn({})), {})).rejects.toMatchObject({ code: "denied", message: expect.stringContaining("denied/notAllowed") });
  });

  it("test: success shows the status; an error status fails in the result area", async () => {
    const { actions } = registry(plugin);
    const host = fakeHost();
    const ok = await actions.test(ctxOf(host, conn({ testPath: "/health" })), {});
    expect(checkActionResult(ok)).toEqual([]);
    expect(ok.output.text).toContain("200");
    expect(host.network.request.mock.calls[0][0].url).toBe("https://api.example.com/v1/health");
    const bad = fakeHost({ network: { request: async () => ({ status: 401, headers: {}, body: "" }) } });
    await expect(actions.test(ctxOf(bad, conn({})), {})).rejects.toThrow("401");
  });

  it("test: uses unsaved values from the page input", async () => {
    const { actions } = registry(plugin);
    const host = fakeHost();
    await actions.test(ctxOf(host, conn({})), { "body.url": "https://other.example.com" });
    expect(host.network.request.mock.calls[0][0].url).toBe("https://other.example.com");
  });
});

describe("connection: a connector signs in, the host keeps the token (stage 4.5b)", () => {
  const DESC = {
    label: "Fake",
    logins: [
      { id: "pw", kind: "password", label: "Password", request: { method: "POST", path: "/api/auth/login", body: { user: "{{user}}", password: "{{once:password|json}}" } }, capture: { from: "json:/accessToken", expiresIn: "json:/expiresIn", also: { refresh: "json:/refreshToken" } } },
      { id: "sso", kind: "oauth", label: "SSO", authorize: "/oauth/authorize", token: "/oauth/token", clientId: "desk" },
    ],
    sessionStorage: "memory",
    auth: { header: "Authorization", value: "Bearer {{session}}" },
    logout: { method: "POST", path: "/api/auth/logout", headers: { Authorization: "Bearer {{session}}" }, body: { refreshToken: "{{session.refresh|json}}" } },
    stepUp: { when: { status: 403, json: "/code", equals: "MFA_REQUIRED" }, ask: { title: "Code", fields: [{ name: "code", label: "Code", secret: true, kind: "code" }] }, request: { method: "POST", path: "/api/auth/step-up", body: { code: "{{once:code|json}}" } }, capture: { from: "json:/accessToken" } },
    realAddress: true,
  };
  const withConnector = (over: Host = {}) =>
    fakeHost({
      interfaces: { list: vi.fn(async () => [{ plugin: "test.fake", label: "Fake system" }]), call: vi.fn(async () => ({ data: DESC })) },
      network: {
        request: vi.fn(async () => ({ status: 200, statusText: "OK", headers: {}, body: '{"ok":true}', session: { name: "c-c1", captured: true } })),
        hasSession: vi.fn(async () => false),
        endSession: vi.fn(async () => null),
        oauth: vi.fn(async () => ({ ok: true, status: 200 })),
      },
      ui: { ask: vi.fn(async () => ({ values: { user: 'ann "a"' } })) },
      ...over,
    });
  const fake = (body: Record<string, unknown> = {}) => conn({ connector: "test.fake", ...body });

  it("the sign-in way and where the token is kept: only what the connector allows, stricter at most", () => {
    expect(loginOf(DESC, { login: "sso" }).id).toBe("sso");
    expect(loginOf(DESC, { login: "nope" }).id).toBe("pw");
    expect(keepOf(DESC, { keep: "keychain" })).toBe("memory");
    expect(keepOf({ ...DESC, sessionStorage: "keychain" }, { keep: "" })).toBe("keychain");
    expect(keepOf({ ...DESC, sessionStorage: "keychain" }, { keep: "memory" })).toBe("memory");
  });

  it("render: the system and sign-in way instead of an authentication method; signed in or not in words", async () => {
    const { pages } = registry(plugin);
    const host = withConnector();
    const out = await pages.editor.render(ctxOf(host, fake()));
    expect(checkView(out.view)).toEqual([]);
    const ids = out.view.map((n: any) => n.id);
    expect(ids).toContain("connector");
    expect(ids).not.toContain("auth");
    const fields = out.view.find((n: any) => n.id === "connector").fields;
    expect(fields.map((f: any) => f.name)).toEqual(["connector", "login"]);
    expect(fields[0].options.map((o: any) => o.value)).toEqual(["", "test.fake"]);
    expect(out.view.find((n: any) => n.id === "connector-note").text).toBe(EN["signIn.state.out"]);
    expect(host.network.hasSession).toHaveBeenCalledWith("c-c1");
  });

  it("request: the session in the connector's header, the second verification and the real address go along; the caller's own idempotency too", async () => {
    const { actions } = registry(plugin);
    const host = withConnector();
    const res = await actions.request(ctxOf(host, fake()), { method: "POST", path: "/api/approve", body: { id: 7 }, idempotent: true, inline: true });
    const sent = host.network.request.mock.calls[0][0];
    expect(sent.headers.Authorization).toBe("Bearer {{session:c-c1}}");
    expect(sent.realAddress).toBe(true);
    expect(sent.idempotent).toBe(true);
    expect(sent.stepUp.request).toEqual({ method: "POST", url: "https://api.example.com/v1/api/auth/step-up", body: '{"code":"{{once:code|json}}"}' });
    expect(sent.stepUp.captureSession).toEqual({ name: "c-c1", from: "json:/accessToken", storage: "memory" });
    expect(res.data).toMatchObject({ status: 200, body: '{"ok":true}' });
  });

  it("request: a caller cannot name the session or a once value itself", async () => {
    const { actions } = registry(plugin);
    for (const bad of [{ path: "/x/{{session:c-c1}}" }, { headers: { a: "{{once:password}}" } }]) {
      await expect(actions.request(ctxOf(withConnector(), fake()), bad)).rejects.toThrow(EN["error.secretRef"]);
    }
  });

  it("request: not signed in is data the connector shows as words, not a failure", async () => {
    const { actions } = registry(plugin);
    const host = withConnector({ network: { request: async () => { throw Object.assign(new Error("x"), { code: "denied", params: { reason: "noSession" } }); } } });
    const res = await actions.request(ctxOf(host, fake()), { inline: true });
    expect(res.data).toEqual({ status: 0, error: "noSession" });
  });

  it("signIn: asks the person; the password goes only as {{once:password}}; the token is captured with the sign-out request", async () => {
    const { actions } = registry(plugin);
    const host = withConnector();
    const res = await actions.signIn(ctxOf(host, fake()), {});
    expect(checkActionResult(res)).toEqual([]);
    const ask = host.ui.ask.mock.calls[0][0];
    expect(ask.fields[1]).toMatchObject({ name: "password", secret: true, kind: "password" });
    const sent = host.network.request.mock.calls[0][0];
    expect(sent).toMatchObject({ method: "POST", url: "https://api.example.com/v1/api/auth/login", realAddress: true });
    expect(JSON.parse(sent.body)).toEqual({ user: 'ann "a"', password: "{{once:password|json}}" });
    expect(sent.captureSession).toEqual({
      name: "c-c1",
      from: "json:/accessToken",
      expiresIn: "json:/expiresIn",
      storage: "memory",
      also: { refresh: "json:/refreshToken" },
      logout: {
        method: "POST",
        url: "https://api.example.com/v1/api/auth/logout",
        headers: { Authorization: "Bearer {{session:c-c1}}" },
        // The refresh token the sign-in answer gave goes with the sign-out (D566).
        body: '{"refreshToken":"{{session:c-c1.refresh|json}}"}',
      },
    });
    expect(res.output.text).toBe("Signed in to Fake.");
  });

  it("signIn: a refused sign-in fails in the result area; the other system's page for SSO", async () => {
    const { actions } = registry(plugin);
    const bad = withConnector({ network: { request: vi.fn(async () => ({ status: 401, headers: {}, body: "" })) } });
    await expect(actions.signIn(ctxOf(bad, fake()), {})).rejects.toThrow("401");
    const host = withConnector();
    await actions.signIn(ctxOf(host, fake({ login: "sso" })), {});
    expect(host.network.oauth.mock.calls[0][0]).toMatchObject({ authorizeUrl: "https://api.example.com/v1/oauth/authorize", tokenUrl: "https://api.example.com/v1/oauth/token", clientId: "desk", captureSession: { name: "c-c1", from: "json:/access_token" } });
  });

  it("signIn: a system that asks for a code at sign-in gets it in a second request that brings the token", async () => {
    const { actions } = registry(plugin);
    const challenged = { ...DESC, logins: [{ ...DESC.logins[0], challenge: { when: { json: "/status", equals: "MFA_REQUIRED" }, take: "/challenge", request: { method: "POST", path: "/api/auth/challenge/verify", body: { challenge: "{{challenge}}", code: "{{once:code|json}}" } } } }] };
    const request = vi
      .fn()
      .mockResolvedValueOnce({ status: 200, headers: {}, body: JSON.stringify({ status: "MFA_REQUIRED", challenge: "ch-1" }), session: { name: "c-c1", captured: false } })
      .mockResolvedValueOnce({ status: 200, headers: {}, body: "{}", session: { name: "c-c1", captured: true } });
    const host = withConnector({ interfaces: { list: vi.fn(async () => []), call: vi.fn(async () => ({ data: challenged })) }, network: { request } });
    const res = await actions.signIn(ctxOf(host, fake()), {});
    expect(res.output.text).toBe("Signed in to Fake.");
    expect(host.ui.ask.mock.calls[1][0].fields).toEqual([{ name: "code", label: EN["signIn.code"], secret: true, kind: "code" }]);
    const verify = request.mock.calls[1][0];
    expect(verify.url).toBe("https://api.example.com/v1/api/auth/challenge/verify");
    expect(JSON.parse(verify.body)).toEqual({ challenge: "ch-1", code: "{{once:code|json}}" });
    expect(verify.captureSession).toMatchObject({ name: "c-c1", from: "json:/accessToken" });
  });

  it("signOut: the host signs out and forgets; status says whether signed in", async () => {
    const { actions } = registry(plugin);
    const host = withConnector();
    await actions.signOut(ctxOf(host, fake()), {});
    expect(host.network.endSession).toHaveBeenCalledWith("c-c1");
    expect((await actions.status(ctxOf(host, fake()), {})).data).toEqual({ signedIn: false, connector: "test.fake" });
  });
});

describe("connection: locales and manifest", () => {
  const manifest = JSON.parse(readFileSync(new URL("./manifest.json", import.meta.url), "utf8"));
  it("en, zh and ja have the same keys, and every key the code uses exists", () => {
    expect(Object.keys(ZH).sort()).toEqual(Object.keys(EN).sort());
    expect(Object.keys(JA).sort()).toEqual(Object.keys(EN).sort());
    const src = readFileSync(new URL("./main.js", import.meta.url), "utf8");
    for (const m of src.matchAll(/(?:tr\(ctx, |ctx\.t\(|fail\(ctx, )"([a-zA-Z.]+)"/g)) expect(EN[m[1]!], m[1]).toBeDefined();
  });
  it("the address grants the network, the secret is a secret field, the plaintext flag is off", () => {
    const k = manifest.contributes.kinds[0];
    expect(k.fields.url).toEqual({ type: "text", grants: "network" });
    expect(k.fields.secret.type).toBe("secret");
    expect(k.defaults.secret).toBeUndefined();
    expect(manifest.requires.secrets.plaintext).toBe(false);
    expect(manifest.exports.actions).toContain("request");
  });
});
