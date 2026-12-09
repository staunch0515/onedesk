import type { AlgorithmsView, AppIdentity, AssistProvider, ContactImportResult, LoginRequest, RecoveryCard, UpgradePlan, WorkspaceIdentity, PackageImportResult, PackageInfo, ProposalCount, ProposalCreateResult, ProposalDraftResult, ProposalSendResult, ProposalView, ResourceAt, BlobInfo, ConnectionState, EmbedActResult, EmbedResult, RefSuggestion, EventMessage, HelloResult, TreePage, SyncStatus, SyncJoinResult, PostStatus, PostCard, OriginalInfo, OriginalCheck, ReadableCheck } from "../generated";
import type { OrgMember, ProtocolClient } from "../client";
import type { ExportResult, ImportPreview, ImportResult, KnownParam, RefInfo, RunExportResult, InstallPreview, InstallRequest, PluginVersionParams, SecretInfo, UndoUpgradeResult, UpgradeResult, PageEventResult, PaletteCommand, PluginDetail, Run, ViewNode, TreeMoveResult, AuditFacets, AuditFilter, McpInfo, McpStatus, AuditRow, EnvOption, EnvView, HistoryEntry, ResolvedParam, ResultAction, SearchHit, CommandContext, CommandEffect, NewItem, PageContext, PageDescriptor, PageSaveResult, PluginGrants, Resource, TreeInfo, TreeNode, WorkspaceEntry, WorkspacesResult, WorkspaceInfo, LanguageInfo, ShellTexts, WorkspaceUsage, HistoryTidyResult, LoosenItem } from "../types";
import { EventBus } from "./event-bus";
import { KernelError } from "../errors";
import type { Transport } from "./transport";

/** Must equal `PROTOCOL_VERSION` in crates/protocol. */
export const PROTOCOL_VERSION = "1";

/** The part of ProtocolClient the kernel implements in week 1 (week1-protocol §3). */
export interface KernelClient {
  readonly hello: HelloResult;
  readonly transport: Transport;
  workspace: Pick<ProtocolClient["workspace"], "info" | "list" | "create" | "switchTo" | "rename" | "remove" | "openWindow" | "getConfig" | "setConfig" | "export" | "importPreview" | "import" | "packageInspect" | "packageImport" | "packageSetGuess" | "createJoining" | "reopen">;
  params: ProtocolClient["params"];
  refs: ProtocolClient["refs"];
  search: ProtocolClient["search"];
  audit: ProtocolClient["audit"];
  mcp: ProtocolClient["mcp"];
  proposal: NonNullable<ProtocolClient["proposal"]>;
  retention: NonNullable<ProtocolClient["retention"]>;
  sync: NonNullable<ProtocolClient["sync"]>;
  post: NonNullable<ProtocolClient["post"]>;
  originals: NonNullable<ProtocolClient["originals"]>;
  identity: NonNullable<ProtocolClient["identity"]>;
  contact: NonNullable<ProtocolClient["contact"]>;
  letter: NonNullable<ProtocolClient["letter"]>;
  tree: Pick<ProtocolClient["tree"], "list" | "children" | "path" | "move" | "createGroup" | "rename">;
  resource: Pick<ProtocolClient["resource"], "get" | "delete" | "history" | "restore" | "listDeleted" | "undelete" | "purge" | "setFavorite" | "setAiVisible"> & { at: NonNullable<ProtocolClient["resource"]["at"]> };
  page: Pick<ProtocolClient["page"], "resolve" | "save" | "event">;
  run: ProtocolClient["run"];
  result: ProtocolClient["result"];
  assist?: ProtocolClient["assist"];
  blob?: ProtocolClient["blob"];
  command: ProtocolClient["command"];
  plugin: Pick<ProtocolClient["plugin"], "grants" | "grantFolder" | "revokeFolder" | "replaceFolder" | "get" | "setEnabled" | "setSetting" | "reload" | "activateVersion" | "setPinned" | "undoUpgrade" | "confirmPermissions" | "installRequests" | "answerInstallRequest">;
  app: NonNullable<ProtocolClient["app"]>;
  secrets: NonNullable<ProtocolClient["secrets"]>;
  ui: ProtocolClient["ui"];
  /** `i18n.languages` / `i18n.shell` (D379). */
  i18n: NonNullable<ProtocolClient["i18n"]>;
  events: ProtocolClient["events"];
  /** Connection state as last reported by the main process. */
  connection(): ConnectionState;
}

/** Removes `null` and `undefined` members: the kernel's optional fields are absent, not null. */
/** The wire type of a parameter `basis` is the node's numeric `rev`; the UI carries it as text. */
const rev = (basis?: string) => (basis === undefined || basis === "" ? undefined : Number(basis));

export function compact<T extends Record<string, unknown>>(value: T): Record<string, unknown> {
  return Object.fromEntries(Object.entries(value).filter(([, v]) => v !== null && v !== undefined));
}

function pageContext(context?: PageContext, locale?: string): Record<string, unknown> | undefined {
  const out = compact({ envId: context?.envId, draft: context?.draft, params: context?.params, row: context?.row, locale: context?.locale ?? locale });
  return Object.keys(out).length > 0 ? out : undefined;
}

/** Says hello (version check) and returns a client for the kernel-backed methods. */
export async function createKernelClient(transport: Transport, locale?: () => string): Promise<KernelClient> {
  const call = <T,>(method: string, params?: unknown) => transport.request(method, params) as Promise<T>;
  const hello = await call<HelloResult>("hello", { protocol: PROTOCOL_VERSION });
  if (hello.protocol !== PROTOCOL_VERSION) throw new KernelError("versionMismatch", { expected: PROTOCOL_VERSION, actual: String(hello.protocol) });

  const bus = new EventBus();
  let connection: ConnectionState = "restored";
  transport.onEvent((event: EventMessage) => {
    if (event.topic === "connection") {
      connection = event.payload as ConnectionState;
      bus.emit("connection", connection);
      if (connection === "restored") bus.refreshAll();
      return;
    }
    bus.emit(event.topic, event.payload);
  });

  return {
    hello,
    transport,
    workspace: {
      info: () => call<WorkspaceInfo>("workspace.info"),
      list: async () => (await call<WorkspacesResult>("app.workspaces")).items,
      create: (name) => call<WorkspaceEntry>("app.createWorkspace", { name }),
      createJoining: (name) => call<WorkspaceEntry>("app.createWorkspace", { name, join: true }),
      reopen: () => call<WorkspaceEntry>("app.reopenWorkspace", {}),
      switchTo: (id) => call<WorkspaceEntry>("app.switchWorkspace", { id }),
      rename: async (id, name) => void (await call("app.renameWorkspace", { id, name })),
      remove: async (id) => void (await call("app.deleteWorkspace", { id })),
      openWindow: async (id) => {
        if (!transport.openWindow) throw new KernelError("unsupported", {});
        await transport.openWindow(id);
      },
      getConfig: async (name) => ((await call<string | null>("workspace.getConfig", { name })) ?? null),
      setConfig: async (name, value) => void (await call("workspace.setConfig", { name, value })),
      export: (folder) => call<ExportResult>("workspace.export", { folder }),
      importPreview: (folder) => call<ImportPreview>("workspace.importPreview", { folder }),
      import: (folder, fingerprint, parent) => call<ImportResult>("workspace.import", compact({ folder, fingerprint, parent })),
      packageInspect: (path) => call<PackageInfo>("package.inspect", { path }),
      packageImport: (path, acceptRoot, guess) => call<PackageImportResult>("package.import", { path, ...(acceptRoot ? { acceptRoot } : {}), ...(guess ? { guess } : {}) }),
      packageSetGuess: (root, guess) => call<null>("package.setGuess", { root, guess }).then(() => undefined),
    },
    refs: {
      outgoing: (id) => call<RefInfo[]>("refs.outgoing", { id }),
      incoming: (id) => call<RefInfo[]>("refs.incoming", { id }),
      suggest: (text, limit) => call<RefSuggestion[]>("refs.suggest", compact({ text, limit })),
      rewrite: (source, field, seq) => call<{ text: string }>("refs.rewrite", { source, field, seq }),
      embed: (p) => call<EmbedResult>("resource.embed", compact({ id: p.id, section: p.section, envId: p.envId ?? undefined, locale: locale?.(), args: p.args ?? undefined, params: p.params, inline: p.inline, within: p.within })),
      embedAct: (p) => call<EmbedActResult>("resource.embedAct", compact({ id: p.id, section: p.section, envId: p.envId ?? undefined, locale: locale?.(), args: p.args ?? undefined, params: p.params, action: p.action, values: p.values })),
    },
    params: {
      env: async (envId) => ((await call<EnvView | null>("params.env", { envId })) ?? null),
      envOptions: () => call<EnvOption[]>("params.envOptions"),
      resolve: (envId, name) => call<ResolvedParam>("params.resolve", compact({ envId, name })),
      set: async (node, name, value, basis, type) => void (await call("params.set", compact({ node, name, value, basis: rev(basis), type }))),
      unset: async (node, name, basis) => void (await call("params.unset", compact({ node, name, basis: rev(basis) }))),
      acknowledge: async (node, name, basis) => void (await call("params.acknowledge", compact({ node, name, basis: rev(basis) }))),
      rename: async (node, name, newName, basis) => void (await call("params.rename", compact({ node, name, newName, basis: rev(basis) }))),
      known: () => call<KnownParam[]>("params.known"),
    },
    app: {
      inspectPlugin: (folder, request) => call<InstallPreview>("app.inspectPlugin", { folder, ...(request ? { request } : {}) }),
      installPlugin: (folder, id, version, fingerprint, also) =>
        call<PluginVersionParams>("app.installPlugin", { folder, id, version, fingerprint, ...(also?.publicKey ? { publicKey: also.publicKey } : {}), ...(also?.request ? { request: also.request } : {}), ...(also?.acceptRoot ? { acceptRoot: also.acceptRoot } : {}) }),
      removePlugin: async (plugin, version) => void (await call("app.removePlugin", { plugin, version })),
      mcpInfo: () => call<McpInfo>("app.mcpInfo", {}),
    },
    secrets: {
      list: () => call<SecretInfo[]>("secrets.list"),
      set: async (name, value) => void (await call("secrets.set", { name, value })),
      delete: async (name) => void (await call("secrets.delete", { name })),
    },
    search: { query: (text, limit) => call<SearchHit[]>("search.query", compact({ text, limit })) },
    mcp: { status: () => call<McpStatus>("mcp.status", {}) },
    retention: {
      usage: () => call<WorkspaceUsage>("workspace.usage", {}),
      tidy: (p) => call<HistoryTidyResult>("history.tidy", compact(p)),
      revealArchive: () => call<void>("audit.revealArchive", {}),
    },
    sync: {
      loosenPending: () => call<LoosenItem[]>("sync.loosenPending", {}),
      confirmLoosen: (p) => call<void>("sync.confirmLoosen", p),
      status: () => call<SyncStatus>("sync.status", {}),
      setup: async (boxId) => void (await call("sync.setup", { boxId })),
      join: (kind) => call<SyncJoinResult>("sync.join", { kind }),
      now: async () => void (await call("sync.now", {})),
      handOff: async (name, device) => void (await call("sync.handOff", { name, device })),
      takeHandOff: async (file, accept) => void (await call("sync.takeHandOff", { file, accept })),
      pairStart: (kind, deviceName) => call<{ check: string; device: string }>("sync.pairStart", { kind, deviceName }),
      pairPoll: (kind) => call<{ joined: boolean }>("sync.pairPoll", { kind }),
      pairRecover: async (kind, code, deviceName) => void (await call("sync.pairRecover", { kind, code, deviceName })),
    },
    originals: {
      list: (resource) => call<OriginalInfo[]>("original.list", resource ? { resource } : {}),
      check: (digest) => call<OriginalCheck>("original.check", { digest }),
    },
    post: {
      status: () => call<PostStatus>("post.status", {}),
      setup: async (id, receiveOn) => void (await call("post.setup", receiveOn ? { id, receiveOn } : { id })),
      now: async (id) => void (await call("post.now", { id })),
      cards: (id) => call<PostCard[]>("post.cards", { id }),
      addCard: async (id, fingerprint, checked) => void (await call("post.addCard", { id, fingerprint, checked })),
    },
    identity: {
      get: () => call<AppIdentity>("app.identity", {}),
      workspace: () => call<WorkspaceIdentity>("identity.get", {}),
      create: (p) => call<AppIdentity>("app.identityCreate", p),
      upgradePlan: () => call<UpgradePlan>("app.identityUpgradePlan", {}),
      upgradePrepare: (root) => call<RecoveryCard>("app.identityUpgradePrepare", { root }),
      upgrade: (p) => call<AppIdentity>("app.identityUpgrade", p),
      recoveryCode: (root) => call<RecoveryCard>("app.recoveryCode", root ? { root } : {}),
      recoveryConfirm: (answers) => call<{ ok: boolean }>("app.recoveryConfirm", { answers }),
      recoveryExport: async (path, head, root) => void (await call("app.recoveryExport", { path, reason: head, ...(root ? { root } : {}) })),
      rename: (p) => call<AppIdentity>("app.identityRename", p),
      exportCard: async (path, root) => void (await call("app.identityExportCard", { path, ...(root ? { root } : {}) })),
      lookup: (number) => call("app.identityLookup", { number }),
      loginStart: (number, deviceName) => call("app.loginStart", { number, deviceName }),
      loginPoll: () => call<AppIdentity>("app.loginPoll", {}),
      loginCancel: async () => void (await call("app.loginCancel", {})),
      // Stage 5 §27 (D560): requests come through the identity registry or the sync box; both are listed, and an
      // agreement goes back the way the request came. No registry reachable is no error here: the box may have some.
      loginRequests: async () => {
        const [viaRegistry, viaBox] = await Promise.all([
          call<LoginRequest[]>("app.loginRequests", {}).catch(() => [] as LoginRequest[]),
          call<LoginRequest[]>("sync.pairRequests", {}).catch(() => [] as LoginRequest[]),
        ]);
        const seen = new Set(viaBox.map((r) => r.device.replace(/\s+/g, "").toLowerCase()));
        return [...viaBox, ...viaRegistry.filter((r) => !seen.has(r.device.replace(/\s+/g, "").toLowerCase()))];
      },
      loginApprove: async (device, check) => {
        const viaBox = await call<LoginRequest[]>("sync.pairRequests", {}).catch(() => [] as LoginRequest[]);
        const key = device.replace(/\s+/g, "").toLowerCase();
        if (viaBox.some((r) => r.device.replace(/\s+/g, "").toLowerCase() === key)) {
          await call("sync.pairApprove", { device, check });
          return call<AppIdentity>("app.identity", {});
        }
        return call<AppIdentity>("app.loginApprove", { device, check });
      },
      loginReject: async (device) => void (await call("app.loginReject", { device })),
      recoveryJoin: (p) => call<AppIdentity>("app.recoveryJoin", p),
      revoke: (device, at, reason, code) => call<AppIdentity>("app.deviceRevoke", { device, at, reason, ...(code ? { code } : {}) }),
      renameDevice: (device, name) => call<AppIdentity>("app.deviceRename", { device, name }),
      custodianJoin: (code) => call<AppIdentity>("app.custodianJoin", { code }),
      custodianLeave: () => call<AppIdentity>("app.custodianLeave", {}),
      rotatePrepare: () => call<RecoveryCard>("app.identityRotatePrepare", {}),
      rotate: (reason, answers, code) => call<AppIdentity>("app.identityRotate", { reason, answers, ...(code ? { code } : {}) }),
      delete: async () => void (await call("app.identityDelete", {})),
      orgCreate: (name) => call<AppIdentity>("app.orgCreate", { name }),
      orgJoin: (code, card) => call<AppIdentity>("app.orgJoin", { code, card }),
      orgMembers: (org) => call<OrgMember[]>("app.orgMembers", { org }),
      orgMemberIssue: (params) => call<{ id: string }>("app.orgMemberIssue", params),
      orgMemberRevoke: (org, id, reason) => call<OrgMember[]>("app.orgMemberRevoke", { org, id, reason }),
      orgMemberExport: async (org, id, path) => void (await call("app.orgMemberExport", { org, id, path })),
      membershipAccept: (path) => call<AppIdentity>("app.membershipAccept", { path }),
      algorithms: () => call<AlgorithmsView>("app.algorithms", {}),
      algorithmsTighten: (name, status, since) => call<AlgorithmsView>("app.algorithmsTighten", { name, status, ...(since === undefined ? {} : { since }) }),
      algorithmsAccept: () => call<AlgorithmsView>("app.algorithmsAccept", {}),
    },
    letter: {
      inspect: (path) => call("letter.inspect", { path }),
      receive: (path, parent) => call<{ resource: string }>("letter.receive", compact({ path, parent })),
      readablePdf: async (id, pdf, error) => void (await call("letter.readablePdf", pdf !== null ? { id, pdf } : { id, error: error ?? "failed" })),
      checkFile: (path) => call<ReadableCheck>("letter.checkFile", { path }),
    },
    contact: {
      importCard: (path) => call<ContactImportResult>("contact.importCard", { path }),
      addCard: (card, number) => call<ContactImportResult>("contact.addCard", { card, ...(number ? { number } : {}) }),
      confirmRotation: (old, next) => call<ContactImportResult>("contact.confirmRotation", { old, new: next }),
      setChecked: async (id, checked) => void (await call("contact.setChecked", { id, checked })),
      exportCard: async (id, path) => void (await call("contact.exportCard", { id, path })),
      clearRootKeys: async (id) => void (await call("contact.clearRootKeys", { id })),
      acceptRootKeys: async (id) => void (await call("contact.acceptRootKeys", { id })),
      block: async (id, blocked) => void (await call("contact.block", { id, blocked })),
    },
    proposal: {
      get: (id) => call<ProposalView>("proposal.get", { id }),
      review: (params) => call<ProposalView>("proposal.review", params),
      withdraw: (id) => call<ProposalView>("proposal.withdraw", { id }),
      count: (resourceId) => call<ProposalCount>("proposal.count", compact({ resourceId })),
      create: (params) => call<ProposalCreateResult>("proposal.create", params),
      start: (resourceId) => call<ProposalDraftResult>("proposal.start", { resourceId }),
      draftEdit: (resourceId, changes) => call<ProposalDraftResult>("proposal.draftEdit", { resourceId, changes }),
      send: (id, route, comment) => call<ProposalSendResult>("proposal.send", compact({ id, route, comment })),
      discard: async (id) => void (await call("proposal.discard", { id })),
      reply: (id, route) => call<ProposalSendResult>("proposal.reply", compact({ id, route })),
    },
    audit: {
      list: (filter: AuditFilter) => call<AuditRow[]>("audit.list", compact(filter)),
      facets: () => call<AuditFacets>("audit.facets"),
    },
    tree: {
      list: () => call<TreeInfo[]>("tree.list"),
      children: (tree, parent, offset, locale) => call<TreePage>("tree.children", compact({ tree, parent, offset, locale })),
      path: (tree, key) => call<string[]>("tree.path", { tree, key }),
      move: async (tree, key, target, position, locale) => {
        const out = await call<TreeMoveResult | null | undefined>("tree.move", compact({ tree, key, target, position, locale }));
        return out ?? undefined;
      },
      createGroup: (tree, parent, name) => call<TreeNode>("tree.createGroup", compact({ tree, parent, name })),
      rename: async (tree, key, name) => void (await call("tree.rename", { tree, key, name })),
    },
    resource: {
      get: (id) => call<Resource | null>("resource.get", { id }),
      delete: async (id) => void (await call("resource.delete", { id })),
      history: (id) => call<HistoryEntry[]>("resource.history", { id }),
      at: (id, rev) => call<ResourceAt>("resource.at", { id, rev }),
      restore: async (id, entryId) => void (await call("resource.restore", { id, entryId })),
      listDeleted: () => call<Resource[]>("resource.listDeleted"),
      undelete: async (id) => void (await call("resource.undelete", { id })),
      purge: async (id) => void (await call("resource.purge", { id })),
      setFavorite: async (id, favorite) => void (await call("resource.setFavorite", { id, favorite })),
      setAiVisible: (id, visible, withChildren) => call("resource.setAiVisible", compact({ id, visible, withChildren })),
    },
    page: {
      resolve: (target, context) => call<PageDescriptor>("page.resolve", compact({ target, context: pageContext(context, locale?.()) })),
      save: (target, changes, basis, context, overwrite, overwriteRev) =>
        call<PageSaveResult>("page.save", compact({ target, changes, basis, overwrite: overwrite && overwrite.length > 0 ? overwrite : undefined, overwriteRev: overwrite && overwrite.length > 0 ? overwriteRev : undefined, context: pageContext(context, locale?.()) })),
      event: async (target, event, context) => call<PageEventResult>("page.event", compact({ target, event, context: pageContext(context, locale?.()) })),
    },
    result: {
      actions: async (runId) => (await call<ResultAction[] | null>("result.actions", { runId })) ?? [],
    },
    assist: {
      provider: () => call<AssistProvider>("assist.provider"),
    },
    blob: {
      put: (p) => call<BlobInfo>("blob.put", compact({ data: p.data, path: p.path })),
      read: (blob, resource) => call<{ type: string; data: string }>("blob.read", compact({ blob, resource })),
      save: (blob, resource, path) => call<null>("blob.save", { blob, resource, path }).then(() => undefined),
    },
    run: {
      start: (request) => call<string>("run.start", compact({ locale: locale?.(), action: request.action, resourceId: request.resourceId, target: request.target, tabId: request.tabId, envId: request.envId, input: request.input, params: request.params, resultRun: request.resultRun })),
      get: async (id) => ((await call<Run | null>("run.get", { id })) ?? null),
      cancel: async (id) => void (await call("run.cancel", { id })),
      listFor: (resourceId) => call<Run[]>("run.listFor", { id: resourceId }),
      tasks: () => call<Run[]>("run.tasks"),
      clearFinished: async () => void (await call("run.clearFinished")),
      answer: async (ask, values) => void (await call("run.answer", compact({ ask, values }))),
      render: (id, tabId) => call<ViewNode[]>("run.render", compact({ id, tabId, locale: locale?.() })),
      setKept: async (id, kept, name) => void (await call("run.setKept", compact({ id, kept, name }))),
      rows: (id, offset, limit) => call<{ rows: Array<Array<string | number | null>>; total: number }>("run.rows", { id, offset, limit }),
      export: (id, path, format) => call<RunExportResult>("run.export", { run: id, path, format: format ?? "csv" }),
    },
    command: {
      palette: () => call<PaletteCommand[]>("command.palette"),
      newItems: () => call<NewItem[]>("command.newItems"),
      execute: (id, context: CommandContext) => call<CommandEffect[]>("command.execute", { id, context: compact({ locale: locale?.(), ...context }) }),
    },
    plugin: {
      grants: (plugin) => call<PluginGrants>("plugin.grants", { plugin }),
      grantFolder: (plugin, path) => call<PluginGrants>("plugin.grantFolder", { plugin, path }),
      revokeFolder: (plugin, path) => call<PluginGrants>("plugin.revokeFolder", { plugin, path }),
      replaceFolder: (plugin, path, newPath) => call<PluginGrants>("plugin.replaceFolder", { plugin, path, newPath }),
      get: async (id) => ((await call<PluginDetail | null>("plugin.get", { plugin: id })) ?? null),
      setEnabled: async (id, enabled) => void (await call("plugin.setEnabled", { plugin: id, enabled })),
      setSetting: async (id, name, value) => void (await call("plugin.setSetting", { plugin: id, name, value })),
      reload: async (id) => void (await call("plugin.reload", { plugin: id })),
      activateVersion: (id, version) => call<UpgradeResult>("plugin.activateVersion", { plugin: id, version }),
      setPinned: async (id, version, pinned) => void (await call("plugin.setPinned", { plugin: id, version, pinned })),
      undoUpgrade: (batch, also) => call<UndoUpgradeResult>("plugin.undoUpgrade", { batch, also: also ?? [] }),
      confirmPermissions: async (id, version, fingerprint) => void (await call("plugin.confirmPermissions", { plugin: id, version, fingerprint })),
      installRequests: () => call<InstallRequest[]>("plugin.installRequests"),
      answerInstallRequest: async (answer) => void (await call("plugin.answerInstallRequest", compact({ ...answer }))),
    },
    ui: {
      get: async <T,>(key: string) => ((await call<T | null>("ui.get", { key })) ?? null) as T | null,
      set: async (key, value) => void (await call("ui.set", { key, value: value ?? null })),
    },
    i18n: {
      languages: () => call<LanguageInfo[]>("i18n.languages"),
      shell: (locale) => call<ShellTexts>("i18n.shell", { locale }),
    },
    events: { subscribe: (topic, handler) => bus.subscribe(topic, handler) },
    connection: () => connection,
  };
}
