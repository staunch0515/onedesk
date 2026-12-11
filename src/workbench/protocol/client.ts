import type { AlgorithmsView, AppIdentity, ContactImportResult, LoginRequest, RecoveryCard, SignedBy, UpgradePlan, WorkspaceIdentity, PackageImportResult, PackageInfo, ProposalCount, ProposalCreateParams, ProposalCreateResult, ProposalDraftResult, ProposalRoute, ProposalSendResult, ProposalReviewParams, ProposalView, ResourceAt, WorkspaceUsage, HistoryTidyParams, HistoryTidyResult, LoosenItem, ConfirmLoosenParams, SyncStatus, SyncJoinResult, PostStatus, PostCard, OriginalInfo, OriginalCheck, ReadableCheck } from "./generated";
import type {
  AssistProvider,
  EmbedActResult,
  EmbedResult,
  RefSuggestion,
  BlobInfo,
  ProtocolError,
  InstallAnswer,
  InstallPreview,
  InstallRequest,
  PluginVersionParams,
  SecretInfo,
  UndoUpgradeResult,
  UpgradeResult,
  TreeNode,
  TreeMoveResult,
  PageSaveResult,
  AuditFacets,
  AuditFilter,
  AuditRow,
  McpInfo,
  McpStatus,
  SetAiVisibleResult,
  CommandContext,
  CommandEffect,
  DropPosition,
  EnvOption,
  EnvView,
  EventHandler,
  ExportResult,
  ImportPreview,
  ImportResult,
  KnownParam,
  ParamType,
  RefInfo,
  RunExportResult,
  HistoryEntry,
  NewItem,
  PageContext,
  PageDescriptor,
  PageEventResult,

  PaletteCommand,
  PluginDetail,
  PluginGrants,
  ResolvedParam,
  ResultAction,
  Resource,
  Run,
  RunRequest,
  SearchHit,
  TreeInfo,
  TreePage,
  ViewNode,
  WorkspaceEntry,
  WorkspaceInfo,
  LanguageInfo,
  ShellTexts,
} from "./types";

/**
 * The only door between the workbench UI and the kernel (kernel-design §2.3, §12).
 * Methods are grouped like the protocol: workspace.*, tree.*, resource.*, params.*, plugin.*,
 * run.*, page.*, search.*, audit.*, command.*, ui.*, events.
 *
 * UI code receives a ProtocolClient through React context and must not import an implementation.
 * Stage 0 ships `createMockClient()`; the real one will forward to the worker process.
 */
/** D487 §35 (K19): what a letter or reply file is, and whether (and where) it can be taken. */
export interface LetterInfo {
  kind: "letter" | "reply";
  subject: string;
  comment: string;
  due?: string | null;
  tasks: number;
  pages: number;
  from?: SignedBy | null;
  fromName: string;
  sentAt: number;
  /** A reply: the subject of the letter it answers. */
  inReplyTo?: string | null;
  refused?: string | null;
  /** Stage 6 (D571): the file was encrypted (only its recipients can open it). Not for this device: nothing else is said. */
  sealed?: boolean;
  /** 8-0 §8.4: the lock this computer's copy was sealed with; `weakSuite`: opened after that lock was retired. */
  suite?: string;
  weakSuite?: boolean;
  places: Array<{ id: string; name: string }>;
}

export interface ProtocolClient {
  /** Protocol version; both ends compare it when connecting (§12). */
  readonly version: string;

  /**
   * Present on the mixed client (D265): says which trees and targets are still demo data, so the
   * shell can mark them. Absent: all kernel (never in week 1) or all mock (the badge is global).
   */
  /** Things only the window around the interface can do. Absent in a plain browser. */
  /** Installing and removing plugin packages (main process). Absent in pure demo mode. */
  readonly app?: {
    /** `request`: the install request this is for, when another plugin asked (stage 1: its package must be signed). */
    inspectPlugin(folder: string, request?: string): Promise<InstallPreview>;
    /** `id`, `version` and `fingerprint` are what the user saw in the confirmation; the main process refuses if the package is no longer that (D312), and records the confirmation itself.
     * Stage 1 (D-5): `publicKey` is the signer the confirmation showed (none: unsigned), checked against the copy; `request` as for `inspectPlugin`.
     * The files are installed when this resolves; `warning` says the automatic switch to the new version failed. */
    installPlugin(folder: string, id: string, version: string, fingerprint: string, also?: { publicKey?: string; request?: string; acceptRoot?: string }): Promise<PluginVersionParams & { warning?: ProtocolError }>;
    removePlugin(plugin: string, version: string): Promise<void>;
    /** Round 19 (D449): where the `onedesk-mcp` program is and the configuration text to paste into Claude Desktop. Answered by the main process. */
    mcpInfo?(): Promise<McpInfo>;
  };

  /** Secrets live in the system keychain; the interface can only list names and write values. Absent in pure demo mode. */
  readonly secrets?: {
    list(): Promise<SecretInfo[]>;
    set(name: string, value: string): Promise<void>;
    delete(name: string): Promise<void>;
  };

  /** Languages from language plugins (D379). Absent: only the built-in English (and the demo's own). */
  readonly i18n?: {
    languages(): Promise<LanguageInfo[]>;
    shell(locale: string): Promise<ShellTexts>;
  };

  readonly platform?: { /** Opens an address in the system browser; the main process checks the protocol again (D380). Absent in a plain browser. */ openExternal?: (url: string) => Promise<void>; pickFolder?: () => Promise<string | null>; /** D456: a plugin package file (.odplugin). */ pickPackageFile?: () => Promise<string | null>; /** D487 §21: a resource package (.odpack). */ pickResourcePackage?: () => Promise<string | null>; /** D487 §33: an identity card (.odid). */ pickIdentityCard?: () => Promise<string | null>; /** D484: an image file. */ pickImageFile?: () => Promise<string | null>; /** Stage 6 (D574): an image or a document (PDF, spreadsheet, JSON, XML, CSV, text). */ pickDocumentFile?: () => Promise<string | null>; pickSaveFile?: (name?: string) => Promise<string | null>; /** Stage 6 (D578): a notification of the system's (desktop). */ notifySystem?: (title: string, body: string) => Promise<void>; /** Stage 6 (D582): the system's print dialog for this window (desktop; a browser uses its own). */ print?: () => Promise<void>; /** Readable letters (D595): the PDF of an area of this window, in CSS pixels (desktop only). */ pdfOfView?: (rect: { x: number; y: number; width: number; height: number }) => Promise<Uint8Array> };

  readonly demo?: { tree(id: string): boolean; target(target: string): boolean };

  workspace: {
    info(): Promise<WorkspaceInfo>;
    /** The workspaces, newest first (`app.workspaces`, D400); refresh on the `app.workspacesChanged` event. */
    list(): Promise<WorkspaceEntry[]>;
    /** A new empty workspace with this one's settings; does not switch. `invalidParams` for a name that is empty or over 100 characters. */
    create(name: string): Promise<WorkspaceEntry>;
    /** Stage 5 §11.2: a new empty workspace waiting to join one through its sync box; does not switch. */
    createJoining?(name: string): Promise<WorkspaceEntry>;
    /** Stage 5 §11.2: opens the workspace in use again (after a joining copy took the box's workspace id). */
    reopen?(): Promise<WorkspaceEntry>;
    /** Binds this connection to the workspace. The caller reloads the interface afterwards. */
    switchTo(id: string): Promise<WorkspaceEntry>;
    rename(id: string, name: string): Promise<void>;
    /** A new window (desktop) or browser tab that belongs to this workspace; several windows may share one (D403). */
    openWindow(id: string): Promise<void>;
    /** Moves the workspace to the data directory's `trash/`. `conflict/inUse` for one a connection uses. */
    remove(id: string): Promise<void>;
    /** Targets to open the first time this client connects (the welcome set, D196). */
    startTargets(): Promise<string[]>;
    /** Workspace-level configuration parameter by name (§6.2), e.g. `ui.language`. */
    getConfig(name: string): Promise<string | null>;
    setConfig(name: string, value: string): Promise<void>;
    /** Writes the workspace as readable JSON into an empty folder (§3.5). `denied/noExport` when protection forbids it. */
    export(folder: string): Promise<ExportResult>;
    /** Reads an export folder and says what an import would do; changes nothing. */
    importPreview(folder: string): Promise<ImportPreview>;
    /** `fingerprint` is the one the preview gave; the kernel refuses if the export changed since. */
    import(folder: string, fingerprint: string, parent?: string): Promise<ImportResult>;
    /** D487 §21: what a resource package (`.odpack`) holds and whether it can be imported; changes nothing. */
    packageInspect?(path: string): Promise<PackageInfo>;
    /** D487 §21: imports a package as a read-only copy (or brings the copy up to date). */
    packageImport?(path: string, acceptRoot?: string, guess?: boolean): Promise<PackageImportResult>;
    /** D824: whether an import's references that cannot be found are looked up by name anywhere (off by default). */
    packageSetGuess?(root: string, guess: boolean): Promise<void>;
  };

  refs: {
    /** What this resource refers to, in field order (§10). */
    outgoing(id: string): Promise<RefInfo[]>;
    /** Who refers to this resource (deleted sources are not listed). */
    incoming(id: string): Promise<RefInfo[]>;
    /** D481: what a resource shows where another embeds it (`![[name#section]]`), in the tab's environment. Absent in the demo. */
    /** `within`: the resource the reference is shown in (a stamped one gives what it showed when stamped, D487 §23). */
    embed?(params: { id: string; section?: string; envId?: string | null; args?: unknown; params?: string; inline?: boolean; within?: string }): Promise<EmbedResult>;
    /** D487 §19 (K11): a button inside an embedded view was clicked (absent in the demo). */
    embedAct?(params: { id: string; section?: string; envId?: string | null; args?: unknown; params?: string; action: string; values: Record<string, string> }): Promise<EmbedActResult>;
    /** D482: candidates while typing `[[…` (absent in the demo). */
    suggest?(text: string, limit?: number): Promise<RefSuggestion[]>;
    /** D482: writes one reference again so that it means only its target (an ordinary, undoable write). */
    rewrite?(source: string, field: string, seq: number): Promise<{ text: string }>;
  };

  tree: {
    list(): Promise<TreeInfo[]>;
    /** One batch of children (≤ 200); `parentKey` null = top level; `offset` from the previous `next` (§5). Use `loadChildren` to get them all. */
    children(tree: string, parentKey: string | null, offset?: number, locale?: string): Promise<TreePage>;
    /** Keys from the root down to the node (for "reveal in tree"). */
    path(tree: string, key: string): Promise<string[]>;
    /** Moves a node; a plugin that handled the drop itself (D390) answers with an optional `message` to show instead. */
    move(tree: string, key: string, targetKey: string | null, position: DropPosition, locale?: string): Promise<TreeMoveResult | void>;
    createGroup(tree: string, parentKey: string | null, name: string): Promise<TreeNode>;
    rename(tree: string, key: string, name: string): Promise<void>;
  };

  resource: {
    get(id: string): Promise<Resource | null>;
    /** Favorite flag (local data, no history). */
    setFavorite(id: string, favorite: boolean): Promise<void>;
    /** Round 19: lets AI clients (MCP) see the resource; for a group `withChildren` covers everything below it. Says how many changed. */
    setAiVisible(id: string, visible: boolean, withChildren?: boolean): Promise<SetAiVisibleResult>;
    /** Marks the resource (a group with its descendants) deleted (§3.4). */
    delete(id: string): Promise<void>;
    history(id: string): Promise<HistoryEntry[]>;
    /** D487 §29 (K17): the resource as one revision holds it (absent in the demo). */
    at?(id: string, rev: number): Promise<ResourceAt>;
    /** Puts the field back to the value before this entry; recorded as a new entry (I.4). */
    restore(id: string, entryId: string): Promise<void>;
    listDeleted(): Promise<Resource[]>;
    undelete(id: string): Promise<void>;
    purge(id: string): Promise<void>;
  };

  params: {
    /** The environment page: every parameter with its source layer (I.4). */
    env(envId: string): Promise<EnvView | null>;
    envOptions(): Promise<EnvOption[]>;
    resolve(envId: string | null, name: string): Promise<ResolvedParam>;
    /** Set (or override) a value in this environment. */
    /** `basis` = `EnvView.rev` the page was drawn from; a newer change to the same parameter is a `conflict`. */
    /** `type` (only when creating): `ref` makes the value a resource id (G3); absent keeps the existing type, or `text` for a new parameter. */
    set(envId: string, name: string, value: string, basis?: string, type?: ParamType): Promise<void>;
    /** Remove this environment's own value so the inherited one applies again. */
    unset(envId: string, name: string, basis?: string): Promise<void>;
    /** Accept the parent's new value as the basis of this override (clears "changed upstream"). */
    acknowledge(envId: string, name: string, basis?: string): Promise<void>;
    /** D472: this environment's own parameter gets another name; value and type stay. */
    rename(envId: string, name: string, newName: string, basis?: string): Promise<void>;
    /** Parameters the kernel itself interprets: the pages offer these by name (§6.3). */
    known(): Promise<KnownParam[]>;
  };

  plugin: {
    /** Folders the plugin's `files` capability may use (D184). */
    grants(plugin: string): Promise<PluginGrants>;
    grantFolder(plugin: string, path: string): Promise<PluginGrants>;
    revokeFolder(plugin: string, path: string): Promise<PluginGrants>;
    /** Round 17 (X18): the granted folder `path` becomes `newPath`. */
    replaceFolder(plugin: string, path: string, newPath: string): Promise<PluginGrants>;
    get(id: string): Promise<PluginDetail | null>;
    setEnabled(id: string, enabled: boolean): Promise<void>;
    activateVersion(id: string, version: string): Promise<UpgradeResult>;
    setPinned(id: string, version: string, pinned: boolean): Promise<void>;
    setSetting(id: string, name: string, value: string): Promise<void>;
    setPermission(id: string, permission: string, granted: boolean): Promise<void>;
    /** Reverts an upgrade batch; resources changed since are listed in `modified` and reverted only when named in `also`. */
    undoUpgrade(batch: string, also?: string[]): Promise<UndoUpgradeResult>;
    /** The user confirmed this version's permissions. */
    confirmPermissions(id: string, version: string, fingerprint: string): Promise<void>;
    reload(id: string): Promise<void>;
    /** Plugins' requests to install a package, oldest first (round 7). Absent in demo mode. */
    installRequests?(): Promise<InstallRequest[]>;
    /** Tells the kernel how a request ended; it hands the result back to the waiting plugin. */
    answerInstallRequest?(answer: InstallAnswer): Promise<void>;
  };

  page: {
    /** Target → title, icon, breadcrumb, page, actions, result tabs (§9.1). */
    resolve(target: string, context?: PageContext): Promise<PageDescriptor>;
    /**
     * The only way bound fields are written (D259). `resource:<id>` and `new:<kind>` targets go to the
     * kernel; `changes` keys are bind paths. For `new:` the result's `target` is the new resource.
     * When `basis` is behind, the kernel saves if what changed elsewhere does not touch `changes`, else answers
     * `conflict` / `stale` with `params.fields` (comma separated bind paths) and `params.rev`; the bind paths in
     * `overwrite` (the user chose "keep mine", D374) are not counted as conflicts.
     */
    save(target: string, changes: Record<string, unknown>, basis?: string, context?: PageContext, overwrite?: string[], overwriteRev?: string): Promise<PageSaveResult>;
    /** A page event with the current unsaved content (§9.3). */
    event(target: string, event: string, context: PageContext): Promise<PageEventResult>;
  };

  run: {
    /** Returns at once with the run id; progress and the end arrive as events (§8). */
    start(request: RunRequest): Promise<string>;
    get(id: string): Promise<Run | null>;
    cancel(id: string): Promise<void>;
    /** Runs of one resource, newest first (history tab). */
    listFor(resourceId: string): Promise<Run[]>;
    /** Running and just-finished runs for the task panel. */
    tasks(): Promise<Run[]>;
    clearFinished(): Promise<void>;
    /** A plugin-declared result tab drawn for a run (§9.5). */
    render(id: string, tabId: string): Promise<ViewNode[]>;
    /** Keeps a run's result (or stops keeping it); `name` is the readable name a kept result is listed under (kept runs only; keeping again with a new name renames it). */
    setKept(id: string, kept: boolean, name?: string): Promise<void>;
    /** Stage 4.5b (D562): the person's answer to a running action's question (`run.ask`); no values = cancelled. */
    answer?(ask: string, values?: Record<string, string>): Promise<void>;
    /** Writes a finished run's table to a new file as CSV (§9.5). */
    /** `format`: `csv` (a table, the default) or `file` (D567: a file output, written as it is). */
    export(id: string, path: string, format?: "csv" | "file"): Promise<RunExportResult>;
    /** A page of a `paged` table result (D414): `limit` 1–1000. Absent in the demo, whose tables are whole. */
    rows?(id: string, offset: number, limit: number): Promise<{ rows: Array<Array<string | number | null>>; total: number }>;
  };

  /** Round 18 (X5): buttons a plugin adds to a run's result; clicking one is `run.start` with `action` = `ResultAction.action` and `resultRun` = the run. */
  /** Round 21 (D462), D479: writing help. Absent in the demo; `provider().available` says whether a plugin offers it and
   *  `command` is its "AI chat" command (run with the page as context). */
  assist?: {
    provider(): Promise<AssistProvider>;
  };

  /** D484 §16: files kept by their content (images; stage 6, D574: documents too). Absent in the demo. */
  blob?: {
    /** Stores pasted or dropped content (base64), or a file the user chose (`path`); `name` tells CSV and text. */
    put(params: { data?: string; path?: string; name?: string }): Promise<BlobInfo>;
    /** A stored file, for a resource that uses it (or one this client just put). */
    read(blob: string, resource?: string): Promise<{ type: string; data: string }>;
    /** Stage 6 §8.2 (D574): a file the resource uses, written where the user chose (an existing file is refused). */
    save(blob: string, resource: string, path: string): Promise<void>;
  };

  result: {
    /** What can be done with this run's result now (`result.actions`); the list is empty for runs without a result. */
    actions(runId: string): Promise<ResultAction[]>;
  };

  search: {
    query(text: string, limit?: number): Promise<SearchHit[]>;
  };

  /** Round 19: the workspace's `mcp.policy` as the kernel reads it (the settings are `workspace.getConfig` / `setConfig`). */
  mcp: {
    status(): Promise<McpStatus>;
  };

  /** Stage 2 (第六章): the person's identity on this device (the main process and the identity registry); absent in the
   * demo. Keys are made and kept on this computer; the registry only records the public card. */
  identity?: {
    get(): Promise<AppIdentity>;
    /** What the worker reads for this workspace: the person, the owner, the identity from before stage 2. */
    workspace(): Promise<WorkspaceIdentity>;
    create(params: { name: string; org?: string; deviceName?: string }): Promise<AppIdentity>;
    upgradePlan(): Promise<UpgradePlan>;
    /** The recovery card of the key chosen to become the root (nothing is written yet). */
    upgradePrepare(root: string): Promise<RecoveryCard>;
    upgrade(params: { root: string; name: string; org?: string; deviceName?: string; answers: Array<[number, string]> }): Promise<AppIdentity>;
    recoveryCode(root?: string): Promise<RecoveryCard>;
    recoveryConfirm(answers: Array<[number, string]>): Promise<{ ok: boolean }>;
    /** Writes the recovery card as a text file; `head` is its first line (in the interface's language). */
    recoveryExport(path: string, head: string, root?: string): Promise<void>;
    rename(params: { name?: string; org?: string }): Promise<AppIdentity>;
    /** Writes the person's (or an organisation's) card (`.odid`) to `path`. */
    exportCard(path: string, root?: string): Promise<void>;
    lookup(number: string): Promise<{ number: string; card: string; name: string; fingerprint: string }>;
    loginStart(number: string, deviceName: string): Promise<{ check: string; name: string; fingerprint: string }>;
    loginPoll(): Promise<AppIdentity>;
    loginCancel(): Promise<void>;
    loginRequests(): Promise<LoginRequest[]>;
    loginApprove(device: string, check: string): Promise<AppIdentity>;
    loginReject(device: string): Promise<void>;
    recoveryJoin(params: { code: string; custodian: boolean; deviceName: string; number?: string }): Promise<AppIdentity>;
    revoke(device: string, at: number, reason: string, code?: string): Promise<AppIdentity>;
    renameDevice(device: string, name: string): Promise<AppIdentity>;
    custodianJoin(code: string): Promise<AppIdentity>;
    custodianLeave(): Promise<AppIdentity>;
    /** A new root's recovery card (the root is used once it is copied: `rotate`). */
    rotatePrepare(): Promise<RecoveryCard>;
    rotate(reason: string, answers: Array<[number, string]>, code?: string): Promise<AppIdentity>;
    delete(): Promise<void>;
    orgCreate(name: string): Promise<AppIdentity>;
    /** An organisation's seal brought to this computer with its recovery code (`card`: its card's text). */
    orgJoin(code: string, card: string): Promise<AppIdentity>;
    /** Stage 7 §13 (D740, D849): memberships an organisation whose seal is here gave to others; give, revoke, hand
     * over as a file; and, for the member, take one from such a file. */
    orgMembers?(org: string): Promise<OrgMember[]>;
    orgMemberIssue?(params: { org: string; contact: string; title: string; may: string[]; until?: number }): Promise<{ id: string }>;
    orgMemberRevoke?(org: string, id: string, reason: string): Promise<OrgMember[]>;
    orgMemberExport?(org: string, id: string, path: string): Promise<void>;
    membershipAccept?(path: string): Promise<AppIdentity>;
    /** 7-5 §8.5: the algorithm status table in force here; stopping a lock early; accepting a loosening. */
    algorithms?(): Promise<AlgorithmsView>;
    algorithmsTighten?(name: string, status: "verifyOnly" | "retired", since?: number): Promise<AlgorithmsView>;
    algorithmsAccept?(): Promise<AlgorithmsView>;
  };

  /** D487 §35 (K19): letter and reply files; absent in the demo. */
  letter?: {
    inspect(path: string): Promise<LetterInfo>;
    /** A letter goes under `parent` (a resource that takes letters; the only one when absent); a reply to its letter. */
    receive(path: string, parent?: string): Promise<{ resource: string }>;
    /** Readable letters (D595): the PDF of a `letter.layoutReadable` (base64), or why none was made (`notHere`, `failed`). */
    readablePdf?(id: string, pdf: string | null, error?: string): Promise<void>;
    /** A readable letter (`.pdf`) or a letter file checked as the public specification §25.4 says; nothing kept. */
    checkFile?(path: string): Promise<ReadableCheck>;
  };

  /** D487 §33 (K18): the contacts — others' identity cards; absent in the demo. */
  contact?: {
    importCard(path: string): Promise<ContactImportResult>;
    /** Stage 2: a card found by identity number (its text). */
    addCard(card: string, number?: string): Promise<ContactImportResult>;
    /** Stage 2 (身-14): the contact `old` changed keys to the contact `new`; the user confirms. */
    confirmRotation(old: string, next: string): Promise<ContactImportResult>;
    setChecked(id: string, checked: boolean): Promise<void>;
    exportCard(id: string, path: string): Promise<void>;
    /** 7-5 §7: forgets the later root keys pinned for a contact (the user's only). */
    clearRootKeys?(id: string): Promise<void>;
    /** D808 (7-5 §7): accepts the later root keys waiting on a contact, once the user checked them with the contact. */
    acceptRootKeys?(id: string): Promise<void>;
    /** Stage 6.5 §8.3 (D700): blocks a contact (nothing of theirs is taken) or unblocks them. */
    block?(id: string, blocked: boolean): Promise<void>;
  };

  /** Stage 4 §18: how big the workspace is, tidying the history, the yearly audit archive; absent in the demo. */
  retention?: {
    usage(): Promise<WorkspaceUsage>;
    /** Without `apply` only counts what would go. */
    tidy(params: HistoryTidyParams): Promise<HistoryTidyResult>;
    /** Shows `archive/` in the system's file manager; `notFound` when there is none. */
    revealArchive(): Promise<void>;
  };

  /** Stage 4 §12.10: rules another copy lifted, waiting for this user (topic `sync:loosen`); absent in the demo. */
  sync?: {
    loosenPending(): Promise<LoosenItem[]>;
    confirmLoosen(params: ConfirmLoosenParams): Promise<void>;
    /** Stage 5 §17: the sync box, its last round, each unit, the other devices (topic `sync:status`). */
    status?(): Promise<SyncStatus>;
    /** Puts the workspace into the box the resource stands for (or uses it). */
    setup?(boxId: string): Promise<void>;
    /** A joining workspace with a box of this kind. */
    join?(kind: string): Promise<SyncJoinResult>;
    /** A round with the box now. */
    now?(): Promise<void>;
    /** Hands a secret to another device of the person (stage 5 §16). */
    handOff?(name: string, device: string): Promise<void>;
    takeHandOff?(file: string, accept: boolean): Promise<void>;
    /** Stage 5 §27 (D560): a new computer without an identity asks through the box; the check code to compare. */
    pairStart?(kind: string, deviceName: string): Promise<{ check: string; device: string }>;
    /** Whether the other computer agreed (this one is logged in then). */
    pairPoll?(kind: string): Promise<{ joined: boolean }>;
    /** Logs in with the recovery code and puts the person's card into the box. */
    pairRecover?(kind: string, code: string, deviceName: string): Promise<void>;
  };

  /** 7-0 §6 (D600): the signed originals of what was received or sent, kept unchanged; absent in the demo. */
  originals?: {
    /** Those about one resource (none: all), newest first. */
    list(resource?: string): Promise<OriginalInfo[]>;
    /** One checked again, as it is now. */
    check(digest: string): Promise<OriginalCheck>;
  };

  /** Stage 6 §6.3–§6.5: mailboxes shared with other people (topic `post:status`); absent in the demo. */
  post?: {
    status(): Promise<PostStatus>;
    /** Starts using the mailbox; `receiveOn` moves taking the letters to that device of the person. */
    setup(id: string, receiveOn?: string): Promise<void>;
    /** A look at the mailbox now. */
    now(id: string): Promise<void>;
    /** Cards in the mailbox of people not yet among the contacts. */
    cards(id: string): Promise<PostCard[]>;
    /** Adds that person to the contacts; `checked` when the user compared the fingerprint with them. */
    addCard(id: string, fingerprint: string, checked: boolean): Promise<void>;
  };

  /** D487 §29 (K16): proposals of changes (from AI clients, plugins, the user); absent in the demo. */
  proposal?: {
    get(id: string): Promise<ProposalView>;
    /** The user's: items accepted (written in one transaction as the user) or rejected. */
    review(params: ProposalReviewParams): Promise<ProposalView>;
    withdraw(id: string): Promise<ProposalView>;
    /** Proposals still to be decided: all, or those about one resource. */
    count(resourceId?: string): Promise<ProposalCount>;
    create(params: ProposalCreateParams): Promise<ProposalCreateResult>;
    /** Stage 6 §9 (D577): starts proposing changes to the copy the resource is in (its unsent proposal). */
    start(resourceId: string): Promise<ProposalDraftResult>;
    /** Saving a copy's page while proposing: into the proposal, never the copy. */
    draftEdit(resourceId: string, changes: Record<string, unknown>): Promise<ProposalDraftResult>;
    /** The proposal to the copy's publisher, through a mailbox or into a file. */
    send(id: string, route: ProposalRoute, comment?: string): Promise<ProposalSendResult>;
    discard(id: string): Promise<void>;
    /** The answer to a reader's decided proposal (absent route: back through its mailbox). */
    reply(id: string, route?: ProposalRoute): Promise<ProposalSendResult>;
  };

  audit: {
    list(filter: AuditFilter): Promise<AuditRow[]>;
    facets(): Promise<AuditFacets>;
  };

  command: {
    /** Kernel and plugin commands for the palette (the shell adds its own). */
    palette(): Promise<PaletteCommand[]>;
    /** Entries of the top bar's "New" menu. */
    newItems(): Promise<NewItem[]>;
    execute(id: string, context: CommandContext): Promise<CommandEffect[]>;
  };

  /** Per-client interface state (tabs, layout); never versioned (§9.2, D159). */
  ui: {
    get<T>(key: string): Promise<T | null>;
    set(key: string, value: unknown): Promise<void>;
  };

  events: {
    subscribe(topic: string, handler: EventHandler): () => void;
  };
}

/** Stage 7 §13 (D740): a membership an organisation issued, as `app.orgMembers` lists it. */
export interface OrgMember {
  id: string;
  member: string;
  memberName: string;
  title: string;
  may: string[];
  since: number;
  until: number | null;
  issued: number;
  revokedAt: number | null;
}
