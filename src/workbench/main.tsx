/**
 * Entry of the workbench prototype (stage 0). Open /workbench.html.
 * URL options, used by the screenshot script: ?reset (fresh demo data and layout), ?quiet (no
 * background run at start), ?theme=light|dark, ?density=compact, ?lang=zh-CN.
 *
 * This file is the only place that names the mock and the connection (week1-protocol §2):
 *   - inside the Tauri window: the kernel through the main process (mixed with demo data, D265);
 *   - `?kernel=ws://127.0.0.1:<port>&token=<token>`: the same, through `onedesk-devhost`;
 *   - served by the web version's host (`onedesk-server`, stage 4.5 §8.3): its sign-in page first, then its `/ws`;
 *   - neither: pure demo data (the look reference; `e2e/workbench.spec.ts` runs this).
 * If a connection was asked for and fails, the interface falls back to demo data and says so.
 */
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "../design";
import { App, readSettings } from "./app";
import type { ProtocolClient } from "./protocol";
import { createMixedClient } from "./protocol/mixed-client";
import { createMockClient } from "./protocol/mock";
import { connectKernel, isTauri } from "./protocol/real";
import { openStartupPage } from "./state/startup";
import { createStore, type LayoutState } from "./state/store";
import { SignInRoot } from "./web/sign-in";
import { blockSwipeNavigation, hostInfo, session, setWebHost, webSocketBase, type HostInfo } from "./web/web-host";

/** The sign-in page until this browser has a session on the host. */
function signIn(host: HostInfo): Promise<void> {
  return new Promise((resolve) => {
    const root = createRoot(document.getElementById("root")!);
    root.render(
      <StrictMode>
        <SignInRoot
          host={host}
          onSignedIn={() => {
            root.unmount();
            resolve();
          }}
        />
      </StrictMode>,
    );
  });
}

async function start() {
  const query = new URLSearchParams(window.location.search);
  const reset = query.has("reset");
  // A long sideways trackpad swipe must not take the page back (Chromium on Linux; stage 4.5 §8.3).
  blockSwipeNavigation();
  // Served by a host: sign in first; a session that ends later (signed out, revoked, idle) brings the sign-in back.
  const host = !isTauri() && !query.get("kernel") ? await hostInfo() : null;
  setWebHost(host);
  if (host && !(await session())) await signIn(host);
  const web = host ? { base: webSocketBase(), onLost: () => void session().then((s) => s || window.location.reload()) } : undefined;
  let client: ProtocolClient;
  let startupError: string | undefined;
  try {
    const kernel = await connectKernel(query, () => query.get("lang") ?? document.documentElement.lang ?? "en-US", web);
    client = kernel ? createMixedClient(kernel, createMockClient({ fresh: reset, quiet: true })) : createMockClient({ fresh: reset, quiet: query.has("quiet") });
  } catch (error) {
    startupError = error instanceof Error ? error.message : String(error);
    client = createMockClient({ fresh: reset, quiet: query.has("quiet") });
  }

  if (query.get("theme")) await client.workspace.setConfig("ui.theme", query.get("theme")!);
  if (query.get("density")) await client.workspace.setConfig("ui.density", query.get("density")!);
  if (query.get("lang")) await client.workspace.setConfig("ui.language", query.get("lang")!);

  const saved = reset ? null : await client.ui.get<Partial<LayoutState>>("layout");
  const store = createStore(saved, (layout) => void client.ui.set("layout", layout));

  if (!saved) {
    // First connection of this client: a default environment and the welcome set of tabs.
    const [envs, targets] = await Promise.all([client.params.envOptions(), client.workspace.startTargets()]);
    const tabs = targets.map((target, i) => ({ id: `t-start-${i}`, target, title: "", icon: "loader", pinned: false, envId: envs[0]?.id ?? null, params: {} }));
    store.set({ lastEnvId: envs[0]?.id ?? null, tabs, activeTabId: tabs[0]?.id ?? null });
    const first = targets.find((x) => x.startsWith("resource:"));
    if (first) {
      const res = await client.resource.get(first.slice(9));
      if (res) {
        const path = await client.tree.path(res.tree, res.id);
        store.set((s) => ({ expanded: { ...s.expanded, [res.tree]: path.slice(0, -1) } }));
      }
    }
  }

  // No tab came back (nothing saved, or all closed before the last quit): the startup page, once (D382).
  await openStartupPage(client, store);

  // A reload or quit within the quiet moment of the last change must not lose it (a closed tab would come back).
  window.addEventListener("pagehide", () => store.flush());
  document.addEventListener("visibilitychange", () => document.visibilityState === "hidden" && store.flush());

  const settings = await readSettings(client);
  createRoot(document.getElementById("root")!).render(
    <StrictMode>
      <App client={client} store={store} settings={settings} startupError={startupError} />
    </StrictMode>,
  );
}

void start();
