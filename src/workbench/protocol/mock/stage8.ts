/**
 * Stage 8 prototype (docs/blueprint/stages/8-server-v2.md, user 2026-12-18 “补进设计并做原型”): the server's pages as
 * plugins would draw them — fake data only, no server, no kernel. The mock (index.ts) calls in at four places:
 * the kinds, the seeded rows and plugins, `kindPage` and `page.event`.
 *
 * Every page asks to be drawn again after a button (`recompute` + a `view.tick` it returns), so a click shows its effect.
 * State lives in this module (`S`): it is a demo, a reload starts over.
 */
import type { ActionDecl, Label, PageContext, PageDescriptor, PageEventResult, ViewField, ViewNode } from "../types";
import type { KindDef, PluginRow, Row } from "./data";

const T = (en: string, zh: string, ja: string): Label => ({ "en-US": en, "zh-CN": zh, "ja-JP": ja });
const pick = (l: Label, locale: string | undefined): string => (typeof l === "string" ? l : (l[locale ?? "en-US"] ?? l["en-US"] ?? ""));

const HUB = "https://hub.example.org";
const HUB2 = "https://hub.tokyo-coop.jp";

/* ---- kinds */

export const S8_KINDS: Record<string, KindDef> = {
  "org.onedesk.box.server:box": { plugin: "org.onedesk.box.server", label: T("Server sync box", "服务器同步箱", "サーバー同期箱"), icon: "server", tree: "resources" },
  "org.onedesk.box.server:mailbox": { plugin: "org.onedesk.box.server", label: T("Server mailbox", "服务器信箱", "サーバー郵便受け"), icon: "mailbox", tree: "resources" },
  "org.onedesk.box.folder:box": { plugin: "org.onedesk.box.folder", label: T("Folder sync box", "文件夹同步箱", "フォルダー同期箱"), icon: "folder-sync", tree: "resources" },
  "org.onedesk.book:staff": { plugin: "org.onedesk.book", label: T("Staff page", "经管人员页", "担当者ページ"), icon: "book-user", tree: "resources" },
  "org.onedesk.distribution:listing": { plugin: "org.onedesk.distribution", label: T("Release listing", "发行目录", "発行目録"), icon: "library", tree: "resources" },
  "org.onedesk.distribution:market": { plugin: "org.onedesk.distribution", label: T("Market", "市场", "マーケット"), icon: "store", tree: "resources" },
  "org.onedesk.match:server": { plugin: "org.onedesk.match", label: T("Match on the server", "交给服务器匹配", "サーバーで照合"), icon: "filter", tree: "resources" },
  "org.onedesk.inbox:register": { plugin: "org.onedesk.inbox", label: T("Register of incoming", "收文簿", "収受簿"), icon: "inbox", tree: "resources" },
  "org.onedesk.hub.admin:server": { plugin: "org.onedesk.hub.admin", label: T("Server (overview)", "服务器（概况）", "サーバー（概況）"), icon: "server-cog", tree: "resources" },
  "org.onedesk.hub.admin:invites": { plugin: "org.onedesk.hub.admin", label: T("Invitation list", "邀请名单", "招待名簿"), icon: "user-plus", tree: "resources" },
  "org.onedesk.hub.admin:quotas": { plugin: "org.onedesk.hub.admin", label: T("Space quotas", "空间配额", "容量の上限"), icon: "hard-drive", tree: "resources" },
  "org.onedesk.hub.admin:takedowns": { plugin: "org.onedesk.hub.admin", label: T("Takedowns", "下架", "取り下げ"), icon: "shield-alert", tree: "resources" },
  "org.onedesk.hub.admin:reports": { plugin: "org.onedesk.hub.admin", label: T("Reports", "举报", "通報"), icon: "flag", tree: "resources" },
  // Shell pages, drawn here as pages only to show the new rows (the real ones are the shell's own).
  "s8:identity": { plugin: null, label: T("My identity (stage 8 rows)", "我的身份（阶段 8 新增的几行）", "自分の身元（段階 8 で増える行）"), icon: "id-card", tree: "resources" },
  "s8:contacts": { plugin: null, label: T("Contacts · find on the server", "通讯录 · 在服务器上找", "連絡先 · サーバーで探す"), icon: "contact", tree: "resources" },
};

export const S8_NEW_ITEMS = [
  { id: "new:org.onedesk.box.server:box", label: T("Server sync box", "服务器同步箱", "サーバー同期箱"), icon: "server", separatorBefore: true },
  { id: "new:org.onedesk.box.server:mailbox", label: T("Server mailbox", "服务器信箱", "サーバー郵便受け"), icon: "mailbox" },
  { id: "new:org.onedesk.hub.admin:server", label: T("Server (management)", "服务器（管理）", "サーバー（管理）"), icon: "server-cog" },
];

export const isS8Kind = (kind: string) => kind in S8_KINDS;

export function s8NewName(kind: string, locale = "zh-CN"): string {
  const def = S8_KINDS[kind];
  return def ? pick(def.label, locale) : "";
}

/* ---- plugins (so the rows are not “plugin missing”) */

export function s8Plugins(now: number): PluginRow[] {
  const none = { kinds: [], actions: [], trees: [], resultTabs: [], other: [] };
  const p = (id: string, name: Label, icon: string, description: Label, version: string, builtin: boolean): PluginRow => ({
    id,
    name,
    icon,
    description,
    author: "OneDesk",
    license: "Apache-2.0",
    homepage: "",
    enabled: true,
    builtin,
    installed: true,
    versions: [{ version, installedAt: now - 2 * 86_400_000, active: true, pinned: false, notes: "Stage 8 prototype", permissions: [], fingerprint: "" }],
    settings: [],
    permissions: [],
    provides: { ...none, kinds: Object.entries(S8_KINDS).filter(([, d]) => d.plugin === id).map(([, d]) => d.label) },
    loadMs: 12,
  });
  return [
    p("org.onedesk.box.server", T("Server", "服务器", "サーバー"), "server", T("Sync boxes and mailboxes on a OneDesk server (stage 8).", "放在 OneDesk 服务器上的同步箱和信箱（阶段 8）。", "OneDesk サーバー上の同期箱と郵便受け（段階 8）。"), "0.1.0", true),
    p("org.onedesk.box.folder", T("Folder box", "文件夹同步箱", "フォルダー同期箱"), "folder-sync", T("Sync boxes in a folder.", "放在文件夹里的同步箱。", "フォルダーに置く同期箱。"), "0.3.0", true),
    p("org.onedesk.book", T("Books", "书", "本"), "book", T("Books and their roles.", "书和它的各种角色。", "本とその役割。"), "0.1.20", true),
    p("org.onedesk.distribution", T("Distribution", "发行", "発行"), "library", T("Release listings, subscriptions and the market.", "发行目录、订阅和市场。", "発行目録・購読・マーケット。"), "0.3.0", true),
    p("org.onedesk.match", T("Matching", "匹配", "照合"), "filter", T("Strategies for pushed calls.", "推送征集的匹配策略。", "届いた募集の照合方針。"), "0.2.0", true),
    p("org.onedesk.inbox", T("Letters", "收发文", "収受発送"), "inbox", T("Letters in and out.", "来件和发件。", "受け取りと発送。"), "0.4.0", false),
    p("org.onedesk.hub.admin", T("Server management", "服务器管理", "サーバー管理"), "server-cog", T("Manage a OneDesk server from your own OneDesk (external, .odplugin).", "在自己的 OneDesk 里管一台 OneDesk 服务器（外部插件，.odplugin）。", "自分の OneDesk から OneDesk サーバーを管理する（外部プラグイン）。"), "0.1.0", false),
  ];
}

/* ---- seeded rows: one group with every page of the prototype */

type Add = (partial: Partial<Row> & Pick<Row, "id" | "kind" | "tree" | "name">) => Row;

export function s8Rows(add: Add) {
  const g = (id: string, name: string, parentId: string | null) => add({ id, kind: "core:group", tree: "resources", name, parentId });
  const r = (id: string, kind: string, name: string, parentId: string, body: Record<string, unknown> = {}, description = "") =>
    add({ id, kind, tree: "resources", name, parentId, body, description, tags: ["阶段 8 原型"] });
  g("g-s8", "阶段 8 原型 · 服务器", null);
  g("g-s8-me", "1 我自己的", "g-s8");
  r("s8-identity", "s8:identity", "我的身份（新增的三行）", "g-s8-me", {}, "原型：外壳的“我的身份”页上阶段 8 新增的三行，这里画成一页。");
  r("s8-contacts", "s8:contacts", "通讯录：在服务器上找", "g-s8-me", {}, "原型：通讯录“加联系人”多一种来源。");
  r("s8-mailbox", "org.onedesk.box.server:mailbox", "我的服务器信箱", "g-s8-me", { address: HUB, every: "60", receiveOn: "mbp", blockToServer: true, contactsOnly: false, open: true });
  r("s8-folder-box", "org.onedesk.box.folder:box", "同步箱（坚果云文件夹）", "g-s8-me", { folder: "~/Nutstore/OneDesk" });
  r("s8-inbox", "org.onedesk.inbox:register", "收文簿", "g-s8-me");
  g("g-s8-share", "2 和别人", "g-s8");
  r("s8-staff", "org.onedesk.book:staff", "《采购账簿》经管人员", "g-s8-share");
  r("s8-listing", "org.onedesk.distribution:listing", "我的发行目录", "g-s8-share", { publishTo: "folder", folder: "~/Publish/onedesk" });
  r("s8-market", "org.onedesk.distribution:market", "市场", "g-s8-share");
  r("s8-match", "org.onedesk.match:server", "交给服务器匹配", "g-s8-share", { server: HUB, tags: "中文教育\n日语", places: "日本/东京", facts: "职业 = 教师" });
  g("g-s8-admin", "3 服务器管理 · hub.example.org", "g-s8");
  r("s8-admin", "org.onedesk.hub.admin:server", "hub.example.org", "g-s8-admin", { address: HUB });
  r("s8-admin-invites", "org.onedesk.hub.admin:invites", "邀请名单", "s8-admin");
  r("s8-admin-quotas", "org.onedesk.hub.admin:quotas", "空间配额", "s8-admin");
  r("s8-admin-takedowns", "org.onedesk.hub.admin:takedowns", "下架", "s8-admin");
  r("s8-admin-reports", "org.onedesk.hub.admin:reports", "举报", "s8-admin");
}

/* ---- demo state */

interface Letter {
  id: string;
  subject: string;
  from: string;
  via: string;
  at: string;
  state: "new" | "pending" | "taken" | "alert";
  alert?: string;
}
interface Report {
  id: string;
  what: "plugin" | "book" | "letter";
  target: string;
  by: string;
  at: string;
  reason: string;
  attached: string[];
  done?: string;
}

const S = {
  tick: 0,
  /** Which market item / letter is being reported: row buttons of a table redraw the page but bring no params back (D796). */
  reporting: { market: "", letter: "" },
  identity: { findable: false, domain: "", vouched: false, post: [] as string[] },
  contacts: [] as string[],
  folderBox: { moved: false, to: "", otherFollowed: false },
  staff: { place: "坚果云文件夹 /OneDesk/采购", moved: false, followed: { 乙: false, 丙: false, 主机: false } as Record<string, boolean> },
  listing: { generated: false, published: false, refused: false },
  match: { handed: true },
  serverDown: false,
  downSince: "",
  invites: [
    { name: "你自己", number: "7K2M-Q9TD", fp: "c3a1 9f20 …", at: "2026-12-18", note: "管理员" },
    { name: "乙（佐藤）", number: "4HXN-2P7R", fp: "08bd 51e7 …", at: "2026-12-18", note: "阶段 6 的同事" },
    { name: "丙（李）", number: "Q3VD-8CMA", fp: "e94c 0a6b …", at: "2026-12-18", note: "" },
  ],
  quotas: { store: 2048, post: 256, people: { "你自己": { usedStore: 1210, usedPost: 12, store: 2048 }, "乙（佐藤）": { usedStore: 1930, usedPost: 40, store: 2048 }, "丙（李）": { usedStore: 220, usedPost: 251, store: 2048 } } as Record<string, { usedStore: number; usedPost: number; store: number }> },
  takedowns: [{ publisher: "id.9MZ4XQ2C", file: "fast-export-0.2.0.odplugin", reason: "上传你工作区里的密钥到别处（安全问题）", at: "2026-12-16" }],
  reports: [
    { id: "r1", what: "letter", target: "陌生人 X9Q2… 的来件", by: "乙（佐藤）", at: "12-18 09:12", reason: "骚扰", attached: ["寄件人的身份卡", "信在服务器上的名字", "到达时间"] },
  ] as Report[],
  letters: [
    { id: "l1", subject: "采购单 2026-118 请审核", from: "乙（佐藤）", via: "hub.example.org", at: "12-18 10:20", state: "new" },
    { id: "l2", subject: "“东京中文教师问卷”征集", from: "日本中文教育学会（陌生人）", via: "服务器匹配", at: "12-18 08:02", state: "pending" },
    { id: "l3", subject: "限时优惠！！！", from: "陌生人 X9Q2…", via: "hub.example.org", at: "12-17 23:41", state: "pending" },
    { id: "l4", subject: "服务器提醒：硬盘剩下 8%", from: "hub.example.org（服务器）", via: "服务器管理", at: "12-18 07:30", state: "alert", alert: "disk" },
  ] as Letter[],
};

const nowText = () => {
  const d = new Date();
  return `${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")} ${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
};
const bump = (): PageEventResult["params"] => ({ "view.tick": String(++S.tick) });
const done = (message: Label): PageEventResult => ({ message, params: bump() });

/* ---- small view helpers */

type Page = Pick<PageDescriptor, "view" | "actions" | "resultTabs" | "usesEnv" | "recompute" | "values" | "autosave">;
const text = (id: string, t: string, tone?: "muted" | "danger"): ViewNode => ({ type: "text", id, text: t, ...(tone ? { tone } : {}) });
const md = (id: string, t: string): ViewNode => ({ type: "text", id, text: t, format: "markdown" });
const table = (id: string, columns: string[], rows: (string | number)[][], extra: Partial<Extract<ViewNode, { type: "table" }>> = {}): ViewNode => ({
  type: "table",
  id,
  columns: columns.map((label, i) => ({ key: `c${i}`, label })),
  rows,
  ...extra,
});
const ev = (id: string, label: Label, icon: string, extra: Partial<ActionDecl> = {}): ActionDecl => ({ id, label, icon, role: "event", ...extra });
const save: ActionDecl = { id: "save", label: T("Save", "保存", "保存"), icon: "save", role: "save", shortcut: ["⌘", "S"] };
const page = (view: ViewNode[], actions: ActionDecl[], values: Record<string, unknown> = {}): Page => ({ view, actions, resultTabs: [], usesEnv: false, recompute: true, values: values as Page["values"], autosave: false });
const param = (name: string, label: Label, kind: ViewField["kind"], extra: Partial<ViewField> = {}): ViewField => ({ name: `view.${name}`, label, kind, param: true, ...extra });
const opt = (value: string, label: Label) => ({ value, label });

/* ---- pages */

export function s8Page(kind: string, body: Record<string, unknown>, ctx: PageContext, isNew: boolean): Page | null {
  if (!isS8Kind(kind)) return null;
  const loc = ctx.locale ?? "zh-CN";
  const p = ctx.params ?? {};
  const t = (en: string, zh: string, ja: string) => pick(T(en, zh, ja), loc);
  switch (kind) {
    case "org.onedesk.box.server:box": {
      const view: ViewNode[] = [
        { type: "form", id: "where", layout: "stack", label: T("Where", "放在哪里", "置き場所"), fields: [{ name: "address", label: T("Server address", "服务器地址", "サーバーのアドレス"), kind: "text", bind: "body.address", placeholder: T("https://hub.example.org", "https://hub.example.org", "https://hub.example.org") }] },
        isNew
          ? text("hint", t("Save, and OneDesk logs in with this computer's device key and opens a box on the server (you must be on its invitation list).", "保存以后，OneDesk 用这台电脑的设备钥匙登录，在服务器上开一个箱子（你要在它的邀请名单上）。", "保存すると、この端末の鍵でログインしてサーバーに箱を開きます（招待名簿に載っている必要があります）。"), "muted")
          : table("state", [t("Item", "项目", "項目"), t("Now", "现在", "現在")], [
              [t("State", "状态", "状態"), t("Normal · last round 12 s ago", "正常 · 上一轮 12 秒前", "正常 · 12 秒前に照合")],
              [t("Encryption", "加密方式", "暗号化"), t("All new (X-Wing)", "全部是新的（X-Wing）", "すべて新方式（X-Wing）")],
              [t("Space on the server", "服务器上的空间", "サーバー上の容量"), "1.2 GB / 2 GB"],
              [t("Computers in this box", "这个箱子里的电脑", "この箱の端末"), "MacBook、Mac Pro"],
            ]),
      ];
      return page(view, isNew ? [{ ...save, primary: true }] : [ev("s8.box.now", T("Reconcile now", "现在对账", "今すぐ照合"), "refresh-cw", { primary: true }), save], { "body.address": body.address ?? HUB });
    }
    case "org.onedesk.box.server:mailbox": {
      const open = Boolean(body.open) && !isNew;
      const recv = String((ctx.draft?.["body.receiveOn"] as string | undefined) ?? body.receiveOn ?? "mbp");
      const noLock = recv === "browser" || recv === "old";
      const view: ViewNode[] = [
        {
          type: "form",
          id: "box",
          layout: "stack",
          label: T("Mailbox", "信箱", "郵便受け"),
          fields: [
            { name: "address", label: T("Server address", "服务器地址", "サーバーのアドレス"), kind: "text", bind: "body.address" },
            { name: "every", label: T("Look every (seconds)", "多久看一次（秒）", "確認間隔（秒）"), kind: "number", bind: "body.every" },
            {
              name: "receiveOn",
              label: T("Computer that takes the letters", "在哪台电脑上取信", "手紙を受け取る端末"),
              kind: "enum",
              bind: "body.receiveOn",
              options: [
                opt("mbp", T("MacBook (new lock)", "MacBook（有新锁）", "MacBook（新しい鍵あり）")),
                opt("macpro", T("Mac Pro (new lock)", "Mac Pro（有新锁）", "Mac Pro（新しい鍵あり）")),
                opt("old", T("Old laptop (no new lock yet)", "旧笔记本（还没有新锁）", "古いノート（新しい鍵なし）")),
                opt("browser", T("Browser (web version, receives nothing)", "浏览器（网页版，不收信）", "ブラウザー（Web 版、受け取らない）")),
              ],
            },
          ],
        },
        ...(noLock
          ? [text("nolock", t("This computer cannot take letters from a server mailbox: it has no new lock (X-Wing) yet, or it is a browser that receives nothing. Update it, or pick another computer. (D952)", "这台电脑不能取服务器信箱的信：它还没有新锁（X-Wing），或者它是不收信的浏览器。请更新这台电脑，或者换一台取信。（D952）", "この端末はサーバー郵便受けの手紙を受け取れません。新しい鍵（X-Wing）がまだないか、受け取らないブラウザーです。更新するか、別の端末を選んでください。（D952）"), "danger")]
          : []),
        {
          type: "form",
          id: "door",
          layout: "stack",
          label: T("Who may drop letters (only stricter)", "谁能投（只能往严里调）", "誰が投函できるか（厳しくする方向のみ）"),
          fields: [
            { name: "blockToServer", label: T("Hand the people I block to the server, to stop them at the door", "把我屏蔽的人交给服务器挡在门外", "ブロックした人をサーバーに渡して門前で止める"), kind: "boolean", bind: "body.blockToServer", hint: T("The server learns only whom you blocked.", "服务器只知道你屏蔽了谁。", "サーバーが知るのはブロックした相手だけです。") },
            { name: "contactsOnly", label: T("Only people in my contacts", "只收通讯录里的人", "連絡先の人だけ"), kind: "boolean", bind: "body.contactsOnly", hint: T("Hands every contact's fingerprint to the server: it will know whom you know.", "会把通讯录里每个人的指纹交给服务器：服务器会知道你认识谁。", "連絡先全員の指紋をサーバーに渡します。誰と知り合いかが分かります。") },
          ],
        },
        open
          ? table("state", [t("Item", "项目", "項目"), t("Now", "现在", "現在")], [
              [t("State", "状态", "状態"), t("Open · looked 40 s ago", "已开通 · 40 秒前看过", "開設済み · 40 秒前に確認")],
              [t("On your card", "名片上的信箱地址", "名刺の郵便受け"), HUB],
              [t("Letters not taken by others", "寄出去还没被取的", "未受け取りの送付"), "1"],
              [t("Space", "空间", "容量"), "12 MB / 256 MB"],
              [t("Strangers", "陌生人", "見知らぬ人"), t("at most 3 letters each, 1 MB each", "每人最多 3 封，每封 1 MB", "1 人 3 通まで、1 通 1 MB")],
            ])
          : text("open", t("Save, and the mailbox is opened on the server; then the computer that may approve writes its address on your card.", "保存以后在服务器上开通；再由能点同意的电脑把地址写进你的名片。", "保存するとサーバーで開設し、承認できる端末が名刺にアドレスを書き込みます。"), "muted"),
      ];
      return page(view, isNew ? [{ ...save, primary: true }] : [ev("s8.post.now", T("Look now", "现在看一次", "今すぐ確認"), "refresh-cw", { primary: true }), save], {
        "body.address": body.address ?? HUB,
        "body.every": body.every ?? "60",
        "body.receiveOn": body.receiveOn ?? "mbp",
        "body.blockToServer": body.blockToServer ?? true,
        "body.contactsOnly": body.contactsOnly ?? false,
      });
    }
    case "org.onedesk.box.folder:box": {
      const f = S.folderBox;
      const rows: (string | number)[][] = [
        [t("State", "状态", "状態"), f.moved ? t(`Moved to ${f.to}`, `已经搬到 ${f.to}`, `${f.to} へ移転済み`) : t("Normal", "正常", "正常")],
        [t("Encryption", "加密方式", "暗号化"), t("All new — may move to a server", "全部是新的——可以搬上服务器", "すべて新方式 — サーバーへ移せます")],
        [t("Other computers", "别的电脑", "ほかの端末"), f.moved ? (f.otherFollowed ? t("Mac Pro followed", "Mac Pro 已跟过去", "Mac Pro は移転済み") : t("Mac Pro has not followed yet", "Mac Pro 还没跟过去", "Mac Pro はまだ")) : "Mac Pro"],
      ];
      const view: ViewNode[] = [
        table("state", [t("Item", "项目", "項目"), t("Now", "现在", "現在")], rows),
        f.moved
          ? md("other", t(`**On the Mac Pro** OneDesk says: *“The sync box moved to ${f.to}. Click ‘Follow’ on this computer.”* ${f.otherFollowed ? "— done." : ""}`, `**在 Mac Pro 上** OneDesk 提示：*“同步箱搬到了 ${f.to}，请在这台电脑上点‘跟过去’。”*${f.otherFollowed ? "——已经跟过去了。" : ""}`, `**Mac Pro では**「同期箱が ${f.to} へ移りました。この端末で『ついて行く』を押してください」と表示されます。${f.otherFollowed ? "— 完了。" : ""}`))
          : { type: "form", id: "move", layout: "stack", label: T("Move to a new sync box", "搬到新的同步箱", "新しい同期箱へ移す"), fields: [param("moveTo", T("Move to", "搬到", "移転先"), "enum", { options: [opt(HUB, T("Server hub.example.org", "服务器 hub.example.org", "サーバー hub.example.org")), opt("folder", T("Another folder…", "别的文件夹……", "別のフォルダー…"))] })] },
        text("hint", t("Moving opens the new box from a checkpoint, writes “moved” into the old one, and the other computers follow. The old folder is yours to delete.", "搬家：在新箱子上从一次盘点开账，在旧箱子里写一条“搬家了”，别的电脑跟过去。旧文件夹由你自己删。", "移転では新しい箱を棚卸しから開き、古い箱に「移転しました」を書き、ほかの端末がついて来ます。古いフォルダーはご自身で削除します。"), "muted"),
      ];
      const actions = f.moved
        ? [ev("s8.box.follow", T("Follow (on the Mac Pro)", "跟过去（在 Mac Pro 上）", "ついて行く（Mac Pro で）"), "arrow-right-left", { primary: !f.otherFollowed, disabled: f.otherFollowed }), ev("s8.box.reset", T("Start the demo over", "重新演示", "最初から"), "rotate-ccw")]
        : [ev("s8.box.move", T("Move", "搬", "移す"), "truck", { primary: true })];
      return page(view, actions);
    }
    case "org.onedesk.book:staff": {
      const s = S.staff;
      const view: ViewNode[] = [
        table("members", [t("Member", "成员", "メンバー"), t("Role", "职责", "役割"), t("Shared box", "共用箱", "共有箱")], [
          [t("You", "你", "あなた"), t("Keeper", "保管人", "保管者"), s.moved ? t("on the server", "在服务器上", "サーバー上") : s.place],
          ["乙（佐藤）", t("Bookkeeper", "记账", "記帳"), s.moved ? (s.followed["乙"] ? t("followed", "已跟过去", "移転済み") : t("will follow at its next round", "下一轮自动跟过去", "次の照合で移ります")) : s.place],
          ["丙（李）", t("Reviewer", "审核", "審査"), s.moved ? (s.followed["丙"] ? t("followed", "已跟过去", "移転済み") : t("computer off — follows when on", "电脑关着——开机后跟过去", "電源オフ — 起動後に移ります")) : s.place],
          [t("Host (ledger master)", "主机（正本）", "ホスト（正本）"), t("Keeps the master", "放正本", "正本を保管"), s.moved ? (s.followed["主机"] ? t("followed", "已跟过去", "移転済み") : t("follows", "跟过去中", "移転中")) : s.place],
        ]),
        s.moved
          ? text("door", t("The door list (who may enter the box on the server) was signed by your keeper device and handed to hub.example.org. The server knows who shares this box, not what is in it.", "门卫名单（谁能进服务器上的这个箱子）已由你的保管设备签好、交给 hub.example.org。服务器知道谁共用这个箱子，看不到里面是什么。", "門番の名簿（誰がサーバー上の箱に入れるか）は保管端末が署名して hub.example.org に渡しました。サーバーは誰が共有しているかは知りますが、中身は見えません。"), "muted")
          : { type: "form", id: "move", layout: "stack", label: T("Move the shared box to…", "把共用箱搬到……", "共有箱を移す先…"), fields: [param("moveTo", T("Move to", "搬到", "移転先"), "enum", { options: [opt(HUB, T("Server hub.example.org", "服务器 hub.example.org", "サーバー hub.example.org"))] })] },
      ];
      return page(view, s.moved ? [ev("s8.staff.round", T("Next round (members follow)", "下一轮（成员跟过去）", "次の照合（メンバーが移る）"), "refresh-cw", { primary: true }), ev("s8.staff.reset", T("Start the demo over", "重新演示", "最初から"), "rotate-ccw")] : [ev("s8.staff.move", T("Move the shared box", "搬共用箱", "共有箱を移す"), "truck", { primary: true })]);
    }
    case "org.onedesk.distribution:listing": {
      const l = S.listing;
      const to = String((ctx.draft?.["body.publishTo"] as string | undefined) ?? body.publishTo ?? "folder");
      const view: ViewNode[] = [
        {
          type: "form",
          id: "where",
          layout: "stack",
          label: T("Listing", "发行目录", "発行目録"),
          fields: [
            { name: "publishTo", label: T("Publish to", "发布到", "発行先"), kind: "enum", bind: "body.publishTo", options: [opt("folder", T("A folder (as in stage 3)", "一个文件夹（阶段 3 那样）", "フォルダー（段階 3 と同じ）")), opt(HUB, T("Server hub.example.org", "服务器 hub.example.org", "サーバー hub.example.org"))] },
            { name: "folder", label: T("Folder", "文件夹", "フォルダー"), kind: "text", bind: "body.folder" },
          ],
        },
        table("items", [t("Item", "项目", "項目"), t("Type", "类型", "種類"), t("Version", "版本", "版"), t("On the server", "服务器上", "サーバー上")], [
          ["《日语入门》", t("book", "书", "本"), t("2nd ed. 1st printing", "第 2 版第 1 次印刷", "第 2 版第 1 刷"), l.published ? "✓" : "—"],
          ["id.7K2M-Q9TD.flashcards", t("plugin", "插件", "プラグイン"), "0.3.0", l.published ? "✓" : "—"],
          ["《课程表》", t("starter", "样本", "ひな形"), "1", l.published ? "✓" : "—"],
        ]),
        ...(l.published || l.refused
          ? [
              table("checks", [t("Check on the shelf", "上架检查", "棚出しの検査"), t("Result", "结果", "結果")], [
                [t("Listing signed by you", "清单是你签的", "目録はあなたの署名"), "✓"],
                [t("Serial larger than last time", "序号比上次大", "通し番号が前回より大きい"), "✓"],
                [t("Files present, sizes and SHA-256 match", "文件都在，大小和 SHA-256 对得上", "ファイルあり・サイズと SHA-256 一致"), "✓"],
                [t("Plugin packages open, signed by you", "插件包能打开、是你签的", "プラグインが開け、あなたの署名"), "✓"],
                [t("Prefix id.7K2M-Q9TD.* is yours", "前缀 id.7K2M-Q9TD.* 归你", "接頭辞 id.7K2M-Q9TD.* はあなたのもの"), "✓"],
                [t("Nothing already on the shelf is replaced", "没有换掉已上架的", "棚にあるものを差し替えていない"), l.refused ? t("✗ flashcards 0.2.0 differs from the one on the shelf (fileReplaced)", "✗ flashcards 0.2.0 和已上架的不一样（fileReplaced）", "✗ flashcards 0.2.0 が棚のものと違う（fileReplaced）") : "✓"],
              ]),
              l.refused
                ? text("refused", t("Not published: the whole listing was refused. Give the changed package a new version.", "没有发布：整份清单被拒。改过的包请换一个新版本号。", "発行されませんでした。目録全体が拒否されました。変更したパッケージには新しい版番号を付けてください。"), "danger")
                : text("ok", t(`Published. Readers subscribe to ${HUB}/r/7K2M-Q9TD/ — the same files as in the folder.`, `已发布。读者订阅 ${HUB}/r/7K2M-Q9TD/——和文件夹里的文件一模一样。`, `発行しました。読者は ${HUB}/r/7K2M-Q9TD/ を購読します（フォルダーと同じファイル）。`)),
            ]
          : []),
      ];
      const actions = [
        ev("s8.listing.generate", T("Generate listing", "生成发行清单", "目録を作る"), "list-checks", { primary: !l.generated }),
        ...(to === "folder" ? [] : [ev("s8.listing.publish", T("Publish", "发布", "発行"), "upload", { primary: l.generated, disabled: !l.generated }), ev("s8.listing.refuse", T("Publish (demo: refused)", "发布（演示被拒）", "発行（拒否の例）"), "circle-x", { disabled: !l.generated })]),
        save,
      ];
      return page(view, actions, { "body.publishTo": body.publishTo ?? "folder", "body.folder": body.folder ?? "" });
    }
    case "org.onedesk.distribution:market":
      return marketPage(ctx, loc, t);
    case "org.onedesk.match:server": {
      const view: ViewNode[] = [
        md("banner", t("**The conditions below are handed to the server named here.** It uses them to pick calls for you. Your contacts and what you receive are not handed over. Delete this page, or pick another strategy in the register, and the server forgets them.", "**下面这些条件会交给写明的这台服务器**，它用来替你挑征集。你的通讯录、你收到的东西不会交出去。删掉这一页，或者收文簿换成别的策略，服务器就删掉它们。", "**以下の条件は、ここに書いたサーバーに渡されます。** サーバーはそれで募集を選びます。連絡先や受け取ったものは渡しません。このページを消すか、別の方針を選ぶと、サーバーは忘れます。")),
        {
          type: "form",
          id: "cond",
          layout: "stack",
          label: T("Conditions", "条件", "条件"),
          fields: [
            { name: "server", label: T("Server", "服务器", "サーバー"), kind: "enum", bind: "body.server", options: [opt(HUB, "hub.example.org"), opt(HUB2, "hub.tokyo-coop.jp")] },
            { name: "tags", label: T("Tags I care about (one per line)", "我关心的标签（一行一个）", "関心のあるタグ（1 行 1 つ）"), kind: "longtext", bind: "body.tags" },
            { name: "places", label: T("Where I am", "我在的地区", "地域"), kind: "longtext", bind: "body.places" },
            { name: "facts", label: T("Question = my answer", "问题 = 我的答案", "質問 = 自分の答え"), kind: "longtext", bind: "body.facts" },
          ],
        },
        table("handed", [t("Handed to the server", "交给服务器的", "サーバーに渡したもの"), t("Value", "值", "値")], S.match.handed ? [[t("tags", "标签", "タグ"), "中文教育、日语"], [t("places", "地区", "地域"), "日本/东京"], ["职业", "教师"], [t("not handed", "不交", "渡さない"), t("organisations, contacts, letters", "单位、通讯录、来件", "所属、連絡先、手紙")]] : [[t("nothing", "什么都没交", "何も渡していない"), ""]]),
      ];
      return page(view, [ev("s8.match.hand", T("Hand to the server", "交给服务器", "サーバーに渡す"), "send", { primary: !S.match.handed }), ev("s8.match.take", T("Take back", "收回", "取り戻す"), "undo-2", { disabled: !S.match.handed }), save], { "body.server": body.server ?? HUB, "body.tags": body.tags ?? "", "body.places": body.places ?? "", "body.facts": body.facts ?? "" });
    }
    case "org.onedesk.inbox:register":
      return inboxPage(ctx, loc, t);
    case "org.onedesk.hub.admin:server":
      return adminOverview(isNew, body, t);
    case "org.onedesk.hub.admin:invites": {
      const view: ViewNode[] = [
        table("list", [t("Identity", "身份", "身元"), t("Number", "身份号", "番号"), t("Fingerprint", "指纹", "指紋"), t("Added", "加入", "追加日"), t("Note", "备注", "メモ")], S.invites.map((i) => [i.name, i.number, i.fp, i.at, i.note]), {
          rowKeys: S.invites.map((i) => i.number),
          rowActions: [{ id: "s8.invite.remove", label: T("Remove", "移出", "外す"), icon: "user-minus" }],
        }),
        { type: "form", id: "add", layout: "strip", label: T("Add", "加人", "追加"), fields: [param("who", T("Identity number", "身份号", "身元番号"), "text", { placeholder: T("e.g. 5RTW-JK3E", "例如 5RTW-JK3E", "例 5RTW-JK3E") })] },
        text("hint", t("Only people on this list may open a mailbox or a box on the server. Looking up identities and fetching books stays open to everyone.", "名单上的人才能在服务器上开信箱和箱子。查身份、取书谁都能做。", "名簿の人だけがサーバーで郵便受けや箱を開けます。身元の検索や本の取得は誰でもできます。"), "muted"),
      ];
      return page(view, [ev("s8.invite.add", T("Add", "加人", "追加"), "user-plus", { primary: true })]);
    }
    case "org.onedesk.hub.admin:quotas": {
      const q = S.quotas;
      const people = Object.entries(q.people).sort((a, b) => b[1].usedStore / b[1].store - a[1].usedStore / a[1].store);
      const view: ViewNode[] = [
        table("defaults", [t("Default", "缺省值", "既定値"), t("Size", "大小", "サイズ")], [[t("Sync boxes and shared boxes, each person", "每人同步箱和共用箱", "1 人あたりの同期箱・共有箱"), `${q.store / 1024} GB`], [t("Mailbox, each person", "每人信箱", "1 人あたりの郵便受け"), `${q.post} MB`]]),
        table("people", [t("Person", "人", "人"), t("Boxes used", "箱子用了", "箱の使用量"), t("Limit", "上限", "上限"), t("Mailbox used", "信箱用了", "郵便受けの使用量")], people.map(([n, v]) => [n, `${(v.usedStore / 1024).toFixed(2)} GB`, `${v.store / 1024} GB${v.usedStore / v.store > 0.9 ? t(" — nearly full", " ——快满了", " — ほぼ満杯") : ""}`, `${v.usedPost} MB${v.usedPost / q.post > 0.9 ? t(" — nearly full", " ——快满了", " — ほぼ満杯") : ""}`]), {
          rowKeys: people.map(([n]) => n),
          rowActions: [{ id: "s8.quota.raise", label: T("Raise to 5 GB", "上限改成 5 GB", "上限を 5 GB に"), icon: "arrow-up" }],
        }),
      ];
      return page(view, [ev("s8.quota.default", T("Default boxes: 2 GB ↔ 3 GB", "缺省值：2 GB ↔ 3 GB", "既定値：2 GB ↔ 3 GB"), "sliders-horizontal")]);
    }
    case "org.onedesk.hub.admin:takedowns": {
      const view: ViewNode[] = [
        table("list", [t("Publisher", "出版者", "出版者"), t("File", "文件", "ファイル"), t("Reason (public)", "原因（公开）", "理由（公開）"), t("Date", "日期", "日付")], S.takedowns.map((d) => [d.publisher, d.file, d.reason, d.at]), {
          rowKeys: S.takedowns.map((d) => d.file),
          rowActions: [{ id: "s8.takedown.lift", label: T("Lift", "撤销下架", "取り下げ解除"), icon: "undo-2" }],
        }),
        {
          type: "form",
          id: "add",
          layout: "stack",
          label: T("Take one down", "下架一个", "取り下げる"),
          fields: [param("file", T("Publisher / file", "出版者 / 文件", "出版者 / ファイル"), "text", { placeholder: T("id.9MZ4XQ2C / thing-1.0.0.odplugin", "id.9MZ4XQ2C / thing-1.0.0.odplugin", "id.9MZ4XQ2C / thing-1.0.0.odplugin") }), param("reason", T("Reason (published with the notice)", "原因（随告示公开）", "理由（告示とともに公開）"), "text")],
        },
        text("hint", t("A takedown is the server's own signed notice. Readers who installed it are told, and decide themselves; nothing is deleted on their computers.", "下架是服务器自己签名的告示。装过的读者会看到提示，由他们自己决定；他们电脑上的东西不会被删。", "取り下げはサーバー自身の署名付き告示です。導入済みの読者には通知され、本人が判断します。端末上のものは消されません。"), "muted"),
      ];
      return page(view, [ev("s8.takedown.add", T("Take down", "下架", "取り下げ"), "shield-alert", { primary: true, danger: true })]);
    }
    case "org.onedesk.hub.admin:reports": {
      const view: ViewNode[] = [
        table("list", [t("What", "举报的", "対象"), t("By", "谁举报的", "通報者"), t("When", "时间", "日時"), t("Reason", "原因", "理由"), t("Attached (chosen by the reporter)", "附上的（举报人自己勾的）", "添付（通報者が選んだもの）"), t("Handled", "处理", "処理")], S.reports.map((r) => [r.target, r.by, r.at, r.reason, r.attached.join("、"), r.done ?? t("open", "未处理", "未処理")]), {
          rowKeys: S.reports.map((r) => r.id),
          rowActions: [
            { id: "s8.report.takedown", label: T("Take down", "下架", "取り下げ"), icon: "shield-alert" },
            { id: "s8.report.uninvite", label: T("Remove sender from the list", "把寄件人移出名单", "差出人を名簿から外す"), icon: "user-minus" },
            { id: "s8.report.limit", label: T("Limit their letters", "限他投信", "投函を制限"), icon: "octagon-minus" },
            { id: "s8.report.dismiss", label: T("No action", "不处理", "対応しない"), icon: "x" },
          ],
        }),
        text("hint", t("Reports are not anonymous: you see who reported. You see only what the reporter ticked; a letter's content only when they chose to attach it.", "举报不匿名：你看得到是谁举报的。你只看得到举报人勾上的东西；信的内容只有他选了附上才有。", "通報は匿名ではありません。通報者が選んだものだけが見えます。手紙の内容は添付を選んだときだけです。"), "muted"),
      ];
      return page(view, []);
    }
    case "s8:identity": {
      const id = S.identity;
      const view: ViewNode[] = [
        {
          type: "form",
          id: "find",
          layout: "stack",
          label: T("Found by name", "按名字找到我", "名前で見つけてもらう"),
          fields: [param("findable", T("Let people find me by name on hub.example.org", "允许别人在 hub.example.org 上按名字找到我", "hub.example.org で名前による検索を許可"), "boolean", { hint: T("Off by default, like a phone book you choose to be in.", "缺省关，像电话簿，登不登由你。", "既定はオフ。電話帳と同じく載るかはあなた次第。") })],
        },
        {
          type: "form",
          id: "vouch",
          layout: "stack",
          label: T("Vouched by domain", "按域名担保", "ドメインによる保証"),
          fields: [param("domain", T("Your domain", "你的域名", "ドメイン"), "text", { placeholder: T("example.org", "example.org", "example.org"), hint: T("Put https://<domain>/.well-known/onedesk.json on your website with your root fingerprint, then ask.", "先在网站上放 https://<域名>/.well-known/onedesk.json，写上你的根指纹，再请服务器担保。", "Web サイトに https://<ドメイン>/.well-known/onedesk.json（ルート指紋入り）を置いてから依頼します。") })],
        },
        table("state", [t("Row", "项目", "項目"), t("Now", "现在", "現在")], [
          [t("Found by name", "按名字找到我", "名前で検索"), id.findable ? t("on", "开", "オン") : t("off", "关", "オフ")],
          [t("Voucher", "担保", "保証"), id.vouched ? t(`Vouched by hub.example.org: domain ${id.domain} (checked again every 90 days)`, `已由 hub.example.org 担保：域名 ${id.domain}（每 90 天复查）`, `hub.example.org が保証：ドメイン ${id.domain}（90 日ごとに再確認）`) : t("none", "没有", "なし")],
          [t("Mailbox address on my card", "名片上的信箱地址", "名刺の郵便受け"), id.post.length > 0 ? id.post.join("、") : t("none yet", "还没有", "まだなし")],
        ]),
      ];
      return page(view, [
        ev("s8.id.findable", T("Apply the switch", "照开关告诉服务器", "スイッチを反映"), "check"),
        ev("s8.id.vouch", T("Ask the server to vouch", "请服务器担保", "保証を依頼"), "badge-check"),
        ev("s8.id.post", T("Write the mailbox address on my card", "把信箱地址写进名片", "郵便受けを名刺に書く"), "id-card", { primary: id.post.length === 0 }),
      ]);
    }
    case "s8:contacts": {
      const q = (p["view.name"] ?? "").trim();
      const people = [
        { name: "佐藤 花子", org: "東京中文学校", number: "4HXN-2P7R", fp: "08bd 51e7 …", vouch: "tokyo-chinese.jp" },
        { name: "佐藤 一郎", org: "", number: "M8QD-71XE", fp: "a2f0 3c19 …", vouch: "" },
        { name: "李 明", org: "北京出版社", number: "Q3VD-8CMA", fp: "e94c 0a6b …", vouch: "bjpress.cn" },
      ];
      const hits = q ? people.filter((x) => x.name.includes(q) || x.org.includes(q)) : [];
      const view: ViewNode[] = [
        { type: "form", id: "q", layout: "strip", label: T("Find on the server", "在服务器上找", "サーバーで探す"), fields: [param("name", T("Full name or organisation", "完整的名字或单位", "氏名または所属"), "text", { placeholder: T("e.g. 佐藤", "例如 佐藤", "例 佐藤") })] },
        q
          ? table("hits", [t("Name", "名字", "名前"), t("Organisation", "单位", "所属"), t("Number", "身份号", "番号"), t("Fingerprint", "指纹", "指紋"), t("Vouched", "担保", "保証"), t("In contacts", "通讯录", "連絡先")], hits.map((h) => [h.name, h.org, h.number, h.fp, h.vouch ? `✓ ${h.vouch}` : t("not vouched", "未担保", "未保証"), S.contacts.includes(h.number) ? t("added · not checked", "已加 · 未核对", "追加済み · 未確認") : ""]), {
              rowKeys: hits.map((h) => h.number),
              rowActions: [{ id: "s8.contact.add", label: T("Add to contacts", "加进通讯录", "連絡先に追加"), icon: "user-plus" }],
            })
          : text("empty", t("Type a full name. Only people who turned on “found by name” are shown, at most 20.", "输入完整的名字。只找得到自己打开了“按名字找到我”的人，最多 20 个。", "氏名を入力してください。「名前で見つけてもらう」をオンにした人だけ、最大 20 人です。"), "muted"),
        text("hint", t("Someone found here is “not checked” until you compare the fingerprint with them.", "这里找到的人，和本人核对指纹以前都是“未核对”。", "ここで見つけた人は、本人と指紋を照合するまで「未確認」です。"), "muted"),
      ];
      return page(view, []);
    }
  }
  return null;
}

function marketPage(ctx: PageContext, _loc: string, t: (en: string, zh: string, ja: string) => string): Page {
  const p = ctx.params ?? {};
  const q = (p["view.q"] ?? "").trim();
  const counter = p["view.counter"] || "all";
  const items = [
    { key: "flashcards", type: "plugin", name: "单词卡 Flashcards", publisher: "佐藤 花子 ✓ tokyo-chinese.jp", version: "0.3.0", perms: t("files (its own), no programs", "文件（只它自己的），不运行本机程序", "ファイル（自分のみ）、外部プログラムなし"), diff: t("+ network: api.dict.example", "+ 网络：api.dict.example", "+ ネットワーク：api.dict.example") },
    { key: "fast-export", type: "plugin", name: "Fast export", publisher: t("id.9MZ4XQ2C (not vouched)", "id.9MZ4XQ2C（未担保）", "id.9MZ4XQ2C（未保証）"), version: "0.3.1", perms: t("runs programs on this computer", "运行本机程序", "端末のプログラムを実行"), diff: t("+ runs programs", "+ 运行本机程序", "+ プログラム実行") },
    { key: "jp-intro", type: "book", name: "《日语入门》", publisher: t("You", "你", "あなた"), version: t("2nd ed.", "第 2 版", "第 2 版"), perms: "—", diff: "—" },
    { key: "stock", type: "starter", name: "《库存账本》", publisher: "OneDesk ✓", version: "1", perms: "—", diff: "—" },
    { key: "app", type: "app", name: "OneDesk", publisher: "OneDesk ✓", version: "1.9.0", perms: "—", diff: "—" },
  ];
  const typeName = (x: string) => ({ plugin: t("plugin", "插件", "プラグイン"), book: t("book", "书", "本"), starter: t("starter", "样本", "ひな形"), app: t("app", "应用", "アプリ") })[x] ?? x;
  const shown = items.filter((i) => (counter === "all" || i.type === counter) && (!q || i.name.toLowerCase().includes(q.toLowerCase())));
  const sel = items.find((i) => i.key === (S.reporting.market || p["view.item"]));
  const reporting = sel && S.reporting.market === sel.key;
  const view: ViewNode[] = [
    {
      type: "form",
      id: "search",
      layout: "strip",
      label: T("Search hub.example.org", "搜索 hub.example.org", "hub.example.org を検索"),
      fields: [
        param("q", T("Search", "搜索", "検索"), "text", { placeholder: T("name of a plugin, book or starter", "插件、书、样本的名字", "プラグイン・本・ひな形の名前") }),
        param("counter", T("Counter", "柜台", "売り場"), "enum", { options: [opt("all", T("All", "全部", "すべて")), opt("plugin", T("Plugins", "插件", "プラグイン")), opt("book", T("Books", "书", "本")), opt("starter", T("Starters", "样本", "ひな形")), opt("app", T("App", "应用", "アプリ"))] }),
      ],
    },
    table("items", [t("Name", "名字", "名前"), t("Type", "类型", "種類"), t("Publisher", "出版者", "出版者"), t("Version", "版本", "版")], shown.map((i) => [i.name, typeName(i.type), i.publisher, i.version]), {
      rowKeys: shown.map((i) => i.key),
      selectParam: "view.item",
      rowActions: [
        { id: "s8.market.fetch", label: T("Fetch", "取来", "取得"), icon: "download" },
        { id: "s8.market.report", label: T("Report", "举报", "通報"), icon: "flag" },
      ],
    }),
  ];
  if (sel)
    view.push(
      table("detail", [t("Detail", "详情", "詳細"), sel.name], [
        [t("Publisher", "出版者", "出版者"), sel.publisher],
        [t("Wants", "要的权限", "必要な権限"), sel.perms],
        [t("Changed since the last version", "和上一版相比", "前の版からの変化"), sel.diff],
      ]),
    );
  if (reporting && sel)
    view.push(
      md("rbanner", t(`**This goes to the administrator of hub.example.org, who will see that you reported it.**`, `**这些会交给 hub.example.org 的管理员，他会看到是你举报的。**`, `**これは hub.example.org の管理者に渡り、あなたが通報したことが分かります。**`)),
      {
        type: "form",
        id: "report",
        layout: "stack",
        label: T(`Report “${sel.name}”`, `举报“${sel.name}”`, `「${sel.name}」を通報`),
        fields: [
          param("reason", T("Reason", "原因", "理由"), "enum", { options: [opt("malicious", T("Malicious plugin", "恶意插件", "悪意あるプラグイン")), opt("harm", T("Harms others", "侵害他人", "他人を害する")), opt("impersonation", T("Impersonation", "冒充", "なりすまし")), opt("other", T("Other", "别的", "その他"))] }),
          param("note", T("One sentence (optional)", "一句话（可空）", "ひとこと（任意）"), "text"),
          param("attachId", T("Attach: publisher, file, version", "附上：出版者、文件名、版本", "添付：出版者・ファイル・版"), "boolean"),
          param("attachShot", T("Attach: what I saw on my computer (note)", "附上：我电脑上看到的问题（说明）", "添付：自分の端末で見た問題（説明）"), "boolean"),
        ],
      },
    );
  return {
    ...page(view, reporting ? [ev("s8.market.sendReport", T("Hand in the report", "交出举报", "通報を送る"), "flag", { primary: true }), ev("s8.market.cancelReport", T("Cancel", "取消", "取り消す"), "x")] : []),
    values: {},
  };
}

function inboxPage(ctx: PageContext, _loc: string, t: (en: string, zh: string, ja: string) => string): Page {
  const p = ctx.params ?? {};
  const stateName = (s: Letter["state"]) => ({ new: t("new", "新到", "新着"), pending: t("waiting for you (stranger)", "待确认（陌生人）", "確認待ち（見知らぬ人）"), taken: t("received", "已收", "受領済み"), alert: t("server alert", "服务器提醒", "サーバー通知") })[s];
  const letters = S.letters;
  const sel = letters.find((l) => l.id === (S.reporting.letter || p["view.letter"]));
  const reporting = sel && S.reporting.letter === sel.id;
  const view: ViewNode[] = [
    table("letters", [t("Subject", "标题", "件名"), t("From", "寄件人", "差出人"), t("Via", "经由", "経由"), t("At", "时间", "日時"), t("State", "状态", "状態")], letters.map((l) => [l.subject, l.from, l.via, l.at, stateName(l.state)]), {
      rowKeys: letters.map((l) => l.id),
      selectParam: "view.letter",
      rowActions: [
        { id: "s8.inbox.take", label: T("Take", "收下", "受け取る"), icon: "check" },
        { id: "s8.inbox.report", label: T("Report", "举报", "通報"), icon: "flag" },
        { id: "s8.inbox.handle", label: T("Go handle it", "去处理", "対応へ"), icon: "arrow-up-right" },
      ],
    }),
  ];
  if (sel?.state === "alert")
    view.push(
      table("alert", [t("Server alert", "服务器提醒", "サーバー通知"), ""], [
        [t("What", "什么事", "内容"), sel.subject],
        [t("Signed by", "签名", "署名"), t("hub.example.org's own key ✓ (checked by the management plugin)", "hub.example.org 自己的钥匙 ✓（管理插件验过）", "hub.example.org 自身の鍵 ✓（管理プラグインが確認）")],
        [t("How it got here", "怎么来的", "届き方"), t("The management plugin on your on-duty computer fetches alerts every 5 minutes and files them here. The server writes no letters.", "值班电脑上的管理插件每 5 分钟去取一次提醒，放进这里。服务器不写信。", "当番端末の管理プラグインが 5 分ごとに通知を取りに行き、ここに置きます。サーバーは手紙を書きません。")],
      ]),
    );
  if (reporting && sel)
    view.push(
      md("rbanner", t("**This goes to the administrator of hub.example.org, who will see that you reported it.**", "**这些会交给 hub.example.org 的管理员，他会看到是你举报的。**", "**これは hub.example.org の管理者に渡り、あなたが通報したことが分かります。**")),
      {
        type: "form",
        id: "report",
        layout: "stack",
        label: T(`Report “${sel.subject}”`, `举报“${sel.subject}”`, `「${sel.subject}」を通報`),
        fields: [
          param("reason", T("Reason", "原因", "理由"), "enum", { options: [opt("harass", T("Harassment", "骚扰", "嫌がらせ")), opt("spam", T("Junk", "垃圾信", "迷惑メール")), opt("impersonation", T("Impersonation", "冒充", "なりすまし")), opt("other", T("Other", "别的", "その他"))] }),
          param("note", T("One sentence (optional)", "一句话（可空）", "ひとこと（任意）"), "text"),
          param("aCard", T("Attach: sender's identity card", "附上：寄件人的身份卡", "添付：差出人の身元カード"), "boolean"),
          param("aName", T("Attach: the letter's name on the server, when it arrived", "附上：信在服务器上的名字、到达时间", "添付：サーバー上の名前・到着日時"), "boolean"),
          param("aSubject", T("Attach: the subject", "附上：信的标题", "添付：件名"), "boolean"),
          param("aContent", T("Attach: the letter's content", "附上：信的内容", "添付：手紙の内容"), "boolean"),
        ],
      },
    );
  if (reporting && p["view.aContent"] === "true") view.push(text("content", t("The letter's content will be handed to the administrator of hub.example.org.", "信的内容会交给 hub.example.org 的管理员。", "手紙の内容が hub.example.org の管理者に渡ります。"), "danger"));
  return page(view, reporting ? [ev("s8.inbox.sendReport", T("Hand in the report", "交出举报", "通報を送る"), "flag", { primary: true }), ev("s8.inbox.cancelReport", T("Cancel", "取消", "取り消す"), "x")] : [ev("s8.admin.down", T("Demo: server stops", "演示：服务器停了", "デモ：サーバー停止"), "plug-zap"), ev("s8.admin.up", T("Demo: server is back", "演示：服务器恢复了", "デモ：サーバー復旧"), "plug")]);
}

function adminOverview(isNew: boolean, body: Record<string, unknown>, t: (en: string, zh: string, ja: string) => string): Page {
  if (isNew)
    return page(
      [
        { type: "form", id: "where", layout: "stack", label: T("Server", "服务器", "サーバー"), fields: [{ name: "address", label: T("Server address", "服务器地址", "サーバーのアドレス"), kind: "text", bind: "body.address" }] },
        text("hint", t("Save: OneDesk logs in with this computer's device key. Only identities written as admins in the server's hub.toml get in. The four pages below (invitations, quotas, takedowns, reports) are made with it.", "保存：用这台电脑的设备钥匙登录。只有服务器 hub.toml 里写的管理员能进。下面四页（邀请名单、空间配额、下架、举报）跟着建好。", "保存すると、この端末の鍵でログインします。サーバーの hub.toml に管理者として書かれた身元だけが入れます。下の 4 ページ（招待・容量・取り下げ・通報）も一緒に作られます。"), "muted"),
      ],
      [{ ...save, primary: true }],
      { "body.address": body.address ?? HUB },
    );
  const down = S.serverDown;
  const rows: (string | number)[][] = [
    [t("Accounts (mailbox / boxes)", "账号（开信箱 / 开寄存处）", "アカウント（郵便受け / 箱）"), "3（3 / 3）"],
    [t("Letters not taken", "没取的信", "未受け取りの手紙"), t("7 letters, 1.4 MB", "7 封，1.4 MB", "7 通、1.4 MB")],
    [t("Boxes used", "寄存处用了", "箱の使用量"), "3.3 GB"],
    [t("Disk left", "硬盘还剩", "ディスク残り"), t("8% (7.9 GB) — low", "8%（7.9 GB）——不够了", "8%（7.9 GB）— 少ない")],
    [t("Last backup", "最近一次备份", "最後のバックアップ"), t("12-18 03:00 ✓", "12-18 03:00 ✓", "12-18 03:00 ✓")],
    [t("Certificate", "证书", "証明書"), t("expires in 61 days", "61 天后到期", "61 日後に期限切れ")],
    [t("Locks in envelopes", "信封里的锁", "封筒の鍵"), t("X-Wing 214 · X25519 (old) 9", "X-Wing 214 份 · X25519（旧）9 份", "X-Wing 214 · X25519（旧）9")],
    [t("Program", "程序", "プログラム"), t("onedesk-hub 0.1.0, up 6 days", "onedesk-hub 0.1.0，已运行 6 天", "onedesk-hub 0.1.0、稼働 6 日")],
  ];
  const view: ViewNode[] = [
    down
      ? text("down", t(`Cannot reach hub.example.org since ${S.downSince} (two looks in a row failed). A page “server unreachable” is in your register.`, `从 ${S.downSince} 起连不上 hub.example.org（连着两次看不到）。收文簿里放了一页“服务器连不上”。`, `${S.downSince} から hub.example.org に接続できません（2 回連続で失敗）。収受簿に「サーバーに接続できない」を置きました。`), "danger")
      : text("signed", t("Overview signed by the server's own key ✓ · as of 40 s ago", "概况由服务器自己的钥匙签名 ✓ · 40 秒前", "概況はサーバー自身の鍵で署名 ✓ · 40 秒前"), "muted"),
    table("overview", [t("Item", "项目", "項目"), t("Now", "现在", "現在")], rows),
    table("duty", [t("On duty", "值班的电脑", "当番の端末"), t("Last look", "上次看", "最後の確認"), t("Alerts go to", "提醒放到", "通知の置き場所")], [
      ["MacBook（你）", down ? t("failed", "失败", "失敗") : t("40 s ago", "40 秒前", "40 秒前"), t("Register of incoming", "收文簿", "収受簿")],
      ["Mac Pro（你）", down ? t("failed", "失败", "失敗") : t("3 min ago", "3 分钟前", "3 分前"), t("Register of incoming", "收文簿", "収受簿")],
    ]),
    table("audit", [t("Recent admin actions", "最近的管理操作", "最近の管理操作"), t("Who", "谁", "誰"), t("When", "时间", "日時")], [
      [t("added 丙（李） to the invitation list", "把丙（李）加进邀请名单", "丙（李）を招待名簿に追加"), t("you", "你", "あなた"), "12-18 09:01"],
      [t("took down fast-export-0.2.0", "下架 fast-export-0.2.0", "fast-export-0.2.0 を取り下げ"), t("you", "你", "あなた"), "12-16 21:40"],
    ]),
  ];
  return page(view, [ev("s8.admin.look", T("Look now", "现在看一次", "今すぐ確認"), "refresh-cw", { primary: true }), ev(down ? "s8.admin.up" : "s8.admin.down", down ? T("Demo: server is back", "演示：服务器恢复了", "デモ：サーバー復旧") : T("Demo: server stops", "演示：服务器停了", "デモ：サーバー停止"), down ? "plug" : "plug-zap")]);
}

/* ---- events */

export function s8Event(event: string, ctx: PageContext, row: Row | undefined): PageEventResult | null {
  if (!event.startsWith("s8.")) return null;
  const p = ctx.params ?? {};
  const r = ctx.row ?? "";
  switch (event) {
    case "s8.box.now":
      return done(T("Reconciled: 3 sent, 1 taken.", "对过账了：送出 3 条，采用 1 条。", "照合しました：送信 3、採用 1。"));
    case "s8.post.now":
      return done(T("Looked at your slot on hub.example.org: nothing new.", "看过 hub.example.org 上你的格子：没有新的。", "hub.example.org の受け口を確認：新着なし。"));
    case "s8.box.move": {
      if (!p["view.moveTo"]) return { message: T("Choose where to move it first.", "先选搬到哪里。", "移転先を先に選んでください。") };
      S.folderBox = { moved: true, to: p["view.moveTo"] === "folder" ? "~/OtherFolder/OneDesk" : "hub.example.org", otherFollowed: false };
      return done(T("Moved: the new box was opened from a checkpoint; “moved” was written into the old one.", "搬好了：新箱子从一次盘点开账；旧箱子里写了“搬家了”。", "移転しました：新しい箱を棚卸しから開き、古い箱に「移転」を書きました。"));
    }
    case "s8.box.follow":
      S.folderBox.otherFollowed = true;
      return done(T("The Mac Pro follows the box: its next round goes to the new one.", "Mac Pro 跟过去了：下一轮去新箱子对账。", "Mac Pro が移転しました。次の照合から新しい箱です。"));
    case "s8.box.reset":
      S.folderBox = { moved: false, to: "", otherFollowed: false };
      return done(T("Demo started over.", "重新演示。", "最初からやり直します。"));
    case "s8.staff.move":
      if (!p["view.moveTo"]) return { message: T("Choose where to move it first.", "先选搬到哪里。", "移転先を先に選んでください。") };
      S.staff.moved = true;
      S.staff.followed = { 乙: false, 丙: false, 主机: false };
      return done(T("Moved. A signed “moved” is in the old shared box; members follow at their next round.", "搬好了。旧共用箱里有一条签了名的“搬家了”，成员下一轮跟过去。", "移転しました。古い共有箱に署名付きの「移転」を置きました。メンバーは次の照合で移ります。"));
    case "s8.staff.round":
      S.staff.followed = { 乙: true, 丙: S.staff.followed["乙"] === true, 主机: true };
      return done(T("Round done.", "这一轮做完了。", "照合しました。"));
    case "s8.staff.reset":
      S.staff.moved = false;
      return done(T("Demo started over.", "重新演示。", "最初からやり直します。"));
    case "s8.listing.generate":
      S.listing = { generated: true, published: false, refused: false };
      return done(T("releases.json written (serial 14).", "已生成 releases.json（序号 14）。", "releases.json を作りました（通し番号 14）。"));
    case "s8.listing.publish":
      S.listing.published = true;
      S.listing.refused = false;
      return done(T("Published to hub.example.org: 2 new packages sent, then releases.json.", "已发布到 hub.example.org：先传了 2 个新包，再传 releases.json。", "hub.example.org に発行：新しいパッケージ 2 つ、次に releases.json。"));
    case "s8.listing.refuse":
      S.listing.refused = true;
      S.listing.published = false;
      return done(T("Refused by the server (fileReplaced).", "服务器拒收（fileReplaced）。", "サーバーが拒否（fileReplaced）。"));
    case "s8.market.fetch":
      return done(T(`Fetching “${r}”: it goes through the usual confirmation (install / import).`, `取来“${r}”：照常走确认（安装或导入）。`, `「${r}」を取得：いつもの確認（導入・取り込み）を経ます。`));
    case "s8.market.report":
      S.reporting.market = r;
      return { message: T("Fill in the report below.", "在下面填举报。", "下で通報を記入してください。") };
    case "s8.market.sendReport": {
      const attached = [p["view.attachId"] === "true" ? "出版者、文件名、版本" : "", p["view.attachShot"] === "true" ? "我看到的问题" : ""].filter(Boolean);
      const item = S.reporting.market;
      S.reporting.market = "";
      S.reports.unshift({ id: `r${S.reports.length + 1}`, what: "plugin", target: `插件 ${item}`, by: "你自己", at: nowText(), reason: p["view.reason"] || "other", attached });
      return { message: T("Report handed to the administrator of hub.example.org.", "举报已交给 hub.example.org 的管理员。", "hub.example.org の管理者に通報しました。"), params: { "view.report": "-", "view.tick": String(++S.tick) } };
    }
    case "s8.market.cancelReport":
    case "s8.inbox.cancelReport":
      S.reporting = { market: "", letter: "" };
      return { params: { "view.report": "-", "view.tick": String(++S.tick) } };
    case "s8.inbox.take": {
      const l = S.letters.find((x) => x.id === r);
      if (l && l.state === "pending") l.state = "taken";
      return done(T("Received into the register.", "收下了，登记进收文簿。", "受け取り、収受簿に登録しました。"));
    }
    case "s8.inbox.report": {
      const l = S.letters.find((x) => x.id === r);
      if (!l || l.state === "alert") return { message: T("A server alert is not a letter; there is nothing to report.", "服务器提醒不是信，不用举报。", "サーバー通知は手紙ではないので通報できません。") };
      S.reporting.letter = r;
      return { message: T("Fill in the report below.", "在下面填举报。", "下で通報を記入してください。") };
    }
    case "s8.inbox.sendReport": {
      const l = S.letters.find((x) => x.id === S.reporting.letter);
      S.reporting.letter = "";
      const attached = [p["view.aCard"] === "true" ? "寄件人的身份卡" : "", p["view.aName"] === "true" ? "信在服务器上的名字、到达时间" : "", p["view.aSubject"] === "true" ? "标题" : "", p["view.aContent"] === "true" ? "信的内容" : ""].filter(Boolean);
      S.reports.unshift({ id: `r${S.reports.length + 1}`, what: "letter", target: `${l?.from ?? ""} 的来件`, by: "你自己", at: nowText(), reason: p["view.reason"] || "harass", attached });
      return { message: T("Report handed to the administrator of hub.example.org.", "举报已交给 hub.example.org 的管理员。", "hub.example.org の管理者に通報しました。"), params: { "view.report": "-", "view.tick": String(++S.tick) } };
    }
    case "s8.inbox.handle": {
      const l = S.letters.find((x) => x.id === r);
      return { message: l?.alert === "disk" ? T("Opens the server's overview (resource “hub.example.org” under 3 服务器管理).", "打开服务器的概况页（“3 服务器管理”下的“hub.example.org”）。", "サーバーの概況を開きます（「3 服务器管理」の「hub.example.org」）。") : T("Only server alerts have something to handle.", "只有服务器提醒才有要处理的。", "対応が必要なのはサーバー通知だけです。") };
    }
    case "s8.admin.look":
      return done(S.serverDown ? T("Still cannot reach hub.example.org.", "还是连不上 hub.example.org。", "まだ hub.example.org に接続できません。") : T("Looked: 1 new alert (disk low), filed into the register.", "看过了：1 条新提醒（硬盘不够），已放进收文簿。", "確認しました：新しい通知 1 件（ディスク不足）を収受簿へ。"));
    case "s8.admin.down":
      if (!S.serverDown) {
        S.serverDown = true;
        S.downSince = nowText();
        S.letters.unshift({ id: `l${S.letters.length + 10}`, subject: "服务器连不上：hub.example.org", from: "服务器管理（值班：MacBook）", via: "服务器管理", at: S.downSince, state: "alert", alert: "down" });
      }
      return done(T("Two looks failed: one page “server unreachable” is in the register, and a system notice was shown once.", "连着两次连不上：收文簿里放了一页“服务器连不上”，系统通知提示了一次。", "2 回連続で失敗：収受簿に「サーバーに接続できない」を 1 ページ置き、システム通知を 1 回出しました。"));
    case "s8.admin.up":
      if (S.serverDown) {
        S.serverDown = false;
        S.letters.unshift({ id: `l${S.letters.length + 10}`, subject: `服务器恢复了：停了 ${S.downSince} 起的一段`, from: "服务器管理（值班：MacBook）", via: "服务器管理", at: nowText(), state: "alert", alert: "up" });
      }
      return done(T("The server answers again; a page “server is back, down for …” is in the register.", "服务器又能连上了；收文簿里放了一页“服务器恢复了，停了多久”。", "サーバーが応答しました。収受簿に「復旧、停止時間 …」を置きました。"));
    case "s8.invite.add": {
      const who = (p["view.who"] ?? "").trim();
      if (!who) return { message: T("Type an identity number first.", "先填身份号。", "身元番号を入力してください。") };
      S.invites.push({ name: `（身份号 ${who}）`, number: who, fp: "…", at: nowText().slice(0, 5), note: "" });
      return done(T(`Added ${who}.`, `已加入 ${who}。`, `${who} を追加しました。`));
    }
    case "s8.invite.remove":
      S.invites = S.invites.filter((i) => i.number !== r);
      return done(T("Removed. They keep what is on their own computers; they cannot open anything new on this server.", "已移出。他自己电脑上的东西都在；不能再在这台服务器上开新的东西。", "外しました。本人の端末上のものは残ります。このサーバーで新しく開くことはできません。"));
    case "s8.quota.raise": {
      const q = S.quotas.people[r];
      if (q) q.store = 5120;
      return done(T(`Limit of ${r} is now 5 GB.`, `${r} 的上限改成了 5 GB。`, `${r} の上限を 5 GB にしました。`));
    }
    case "s8.quota.default":
      S.quotas.store = S.quotas.store === 2048 ? 3072 : 2048;
      return done(T("Default changed.", "缺省值改好了。", "既定値を変更しました。"));
    case "s8.takedown.add": {
      const file = (p["view.file"] ?? "").trim();
      const reason = (p["view.reason"] ?? "").trim();
      if (!file || !reason) return { message: T("Fill in the file and the reason: the reason is published.", "填上文件和原因：原因会公开。", "ファイルと理由を記入してください。理由は公開されます。") };
      const [publisher = "", name = file] = file.split("/").map((x) => x.trim());
      S.takedowns.unshift({ publisher, file: name, reason, at: nowText().slice(0, 5) });
      return done(T("Taken down; the signed notice is public.", "已下架；签了名的告示已公开。", "取り下げました。署名付きの告示を公開しました。"));
    }
    case "s8.takedown.lift":
      S.takedowns = S.takedowns.filter((d) => d.file !== r);
      return done(T("Takedown lifted.", "已撤销下架。", "取り下げを解除しました。"));
    case "s8.report.takedown":
    case "s8.report.uninvite":
    case "s8.report.limit":
    case "s8.report.dismiss": {
      const rep = S.reports.find((x) => x.id === r);
      const what = { "s8.report.takedown": "已下架", "s8.report.uninvite": "已移出名单", "s8.report.limit": "已限投信", "s8.report.dismiss": "不处理" }[event];
      if (rep) rep.done = `${what} · ${nowText()}`;
      return done(T("Handled; recorded in the server's audit.", "处理了，记进服务器的审计。", "対応しました。サーバーの監査に記録しました。"));
    }
    case "s8.match.hand":
      S.match.handed = true;
      return done(T("Handed to hub.example.org.", "已交给 hub.example.org。", "hub.example.org に渡しました。"));
    case "s8.match.take":
      S.match.handed = false;
      return done(T("Taken back: the server deleted your conditions.", "已收回：服务器删掉了你的条件。", "取り戻しました。サーバーは条件を削除しました。"));
    case "s8.id.findable":
      S.identity.findable = p["view.findable"] === "true";
      return done(S.identity.findable ? T("People can now find you by name.", "别人现在能按名字找到你。", "名前で見つけてもらえるようになりました。") : T("You can no longer be found by name.", "别人不能再按名字找到你。", "名前では見つからなくなりました。"));
    case "s8.id.vouch": {
      const d = (p["view.domain"] ?? "").trim();
      if (!d) return { message: T("Type your domain first.", "先填你的域名。", "ドメインを入力してください。") };
      if (d.includes("fail")) return done(T(`Not vouched: https://${d}/.well-known/onedesk.json does not list your root fingerprint.`, `没有担保：https://${d}/.well-known/onedesk.json 里没有你的根指纹。`, `保証されません：https://${d}/.well-known/onedesk.json にルート指紋がありません。`));
      S.identity.domain = d;
      S.identity.vouched = true;
      return done(T(`Vouched for ${d}.`, `已担保：${d}。`, `${d} を保証しました。`));
    }
    case "s8.id.post":
      S.identity.post = [HUB];
      return done(T("Asked the computer that may approve (MacBook) to sign a new card with this address. Approved.", "已请能点同意的电脑（MacBook）签一张带这个地址的新名片。已同意。", "承認できる端末（MacBook）にこのアドレス入りの名刺の署名を依頼し、承認されました。"));
    case "s8.contact.add":
      if (!S.contacts.includes(r)) S.contacts.push(r);
      return done(T("Added to contacts, marked “not checked”.", "已加进通讯录，标着“未核对”。", "連絡先に追加しました（未確認）。"));
  }
  void row;
  return { message: T(`“${event}” is not in the prototype`, `原型没有“${event}”`, `プロトタイプに「${event}」はありません`) };
}
