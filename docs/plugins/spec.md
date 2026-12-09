# 插件开发规范（spec）

本文是 OneDesk 插件的**开发标准**：包的结构、清单的每个字段、宿主接口、视图树、权限、多语言、错误、沙箱限制、版本与升级、命名。照本文写的插件应能一次通过 `pnpm plugin:check` 和验收（见 [acceptance.md](acceptance.md)）。

本文与代码不一致时**以代码为准**，并请记到 `docs/handoff/todo.md`。依据的代码：

| 内容 | 代码 |
|---|---|
| 清单字段与拒收原因 | `crates/kernel/src/manifest.rs`（`parse_package`） |
| 视图树、运行输出、错误码 | `crates/protocol/src/lib.rs`（TS 生成在 `src/workbench/protocol/generated/`） |
| 宿主接口 | `crates/kernel/src/sandbox.rs`（`BOOTSTRAP` 里的 `makeHost`）、`crates/kernel/src/host.rs` 及 `network.rs`、`process.rs`、`carry.rs`、`result_actions.rs`、`artifacts.rs`、`interfaces.rs`、`assist.rs`、`calls.rs`、`secrets.rs`、`install_requests.rs`、`reach.rs` |
| 动作返回值的校验 | `crates/kernel/src/runs.rs`（`ActionOut`、`check_output`） |
| 页面返回值的校验 | `crates/kernel/src/pages.rs`（`RenderOut`） |
| 测试辅助 | `plugins/_testing/view-check.ts` |
| 自动规则 | `scripts/check-arch.mjs`、`scripts/check-ui.mjs`、`pnpm plugin:check` |

清单格式、宿主接口、协议的变更由协调会话决定并记入 `docs/decisions.md`（项目规则 10）。**插件作者不能扩展它们**：需要新能力时写到 `docs/handoff/todo.md`，不要绕。

---

## 0. 产品要求（用户定的，每个插件都必须做到）

> 用户 2026-11-24 重申（D466）。这些是 OneDesk 的核心设计，**不是可选项**；写插件、改插件、验收插件都先对照这一节。做不到的，先问用户，不要自己降级。

1. **一切皆资源。** 插件提供的内容都是资源，都有名称、描述、标签、位置、创建/修改时间等基本信息，统一显示在框架的**信息面板**里。插件不得自己再画一份名称/描述字段，也不得让自己的资源页没有信息面板。
2. **每个标签页都能选环境。** 页面默认使用环境（清单不写 `usesEnv` 即为 `true`，内核的默认值）。不用环境的页面要在清单里写 `"usesEnv": false`，这是例外，必须写明理由并经用户同意。用户已同意的例外（2026-11-24）：欢迎页、插件市场的“浏览”页、文件插件的“已授权文件夹”页（后两个是工具页，不是内容）。
3. **插件天生是模板。** 页面内容可以用占位符（如 `{{名字}}`，语法由插件定义）从当前环境取值（`ctx.host.params.get(name)`，项目规则 5）；换一个环境，同一个资源得到不同的结果。这是 OneDesk 的独特之处，每个插件都要想清楚“选了环境之后，我的内容会怎样变”。内置插件共用一份 `template.js`（每个插件包里各放一份相同的副本，`plugins/_testing/template-copies.test.ts` 检查它们一致）：`{{名字}}` 先取本标签页填的值，再取环境的值；`{{secret:名字}}` 不是占位符，永远不显示；页面上用一条“占位符 + 环境值”的字段条（`holeStrip`）告诉用户每个值从哪个环境来。授予网络的字段（如连接地址）不能用占位符，内核按写下的原文授权。
4. **环境参数随便加。** 环境里的参数由用户自由添加：任意名字、任意值，不是从少数几个预设参数里挑。插件只按名字取值，不规定环境里必须有哪些参数。
5. **一个功能只有一个入口。** 操作栏（工具栏）已有的功能，页面内容里不要再放一个同样作用的控件（例如操作栏有“阅读/编辑”切换，页面里就不再放“模式”选择框）。同理，信息面板里已有的名称、说明（描述）、标签，页面内容里不要再放一份。
6. **AI 生成按资源的说明来写。** 不弹对话框收集指令：资源信息面板里的**说明（描述）**是给 AI 的长期背景；“AI 对话”里什么都不写直接发送，就按说明生成。要求每次不同时，在对话框里直接说（D479）。（用户 2026-11-24 重申，“说过多少次了”；2026-11-25 补充：说明只能用一次不够，要能多次对话。）
7. **不要乱加东西，不要加用户看不懂的东西。** 只做用户要的；能在原地直接做的事不要再开一个对话框（例如环境参数直接在参数表里加）；系统内部名字（如 `network.allow`）不要摆到普通界面上让用户挑。

各插件按这些要求逐个审查的结论记在 [`docs/handoff/plugin-review.md`](../handoff/plugin-review.md)。

---

## 1. 总则（硬性规则）

1. 插件只通过 `ctx.host` 与外界打交道。沙箱里没有 `fetch`、`console`、`setTimeout`/`setInterval`、`require`、`process`、`window`、`document`、`localStorage`，也没有 Node 模块；只能 `import "./x.js"` 引入**包内**文件。
2. 插件**不含 CSS、TSX/JSX、HTML**，只返回视图树（§6）。代码里不写颜色、像素、时长，不用 `style`、`className`、`innerHTML`。
3. 所有给人看的文字都是**语言文件里的键**，不在代码或清单里写死（§8）。
4. 密钥只在钥匙串：用密钥字段（`type: "secret"`）和 `{{secret:name}}` 占位符，插件拿不到原值（§7.3）。数据库、清单、存储、输出、错误文字里都不得出现明文密钥。
5. 不声明就没有权限（§7）。只申请真正用到的。
6. 测试只用假宿主、内存数据或临时目录，**绝不访问真实服务**、真实数据目录或真钥匙串（D440）。
7. 不直接调用 AI 服务商插件，不自己画 AI 界面（§11）。
8. 内核、主进程里不得出现任何具体插件的名字；插件之间只通过 `depends`/`exports` 或 `implements`/`uses` 打交道。

---

## 2. 包的结构

### 2.1 源码目录

```
<插件目录>/                 文件夹名 = 清单的 id（官方插件放在仓库的 plugins-external/<id>/）
  manifest.json            必需
  main.js                  必需：ES 模块，default export { activate(host) }
  locales/en-US.json       必需（兜底语言）
  locales/zh-CN.json       官方插件必需；其他语言可选（ja-JP.json …）
  *.js                     可选：被 main.js import 的包内模块
  main.test.ts             必需：vitest 测试，与源码同目录（打包时剔除）
  README.md                可选
  CHANGELOG.md             官方插件必需：每个版本改了什么
  bin/…                    可选：`requires.programs` 里 `source: "plugin"` 的自带程序
```

- 位置：`plugins/` 只放**随应用打包**的最小一组内置插件；其他官方插件放仓库根的 `plugins-external/<id>/`，在本仓库开发、测试，但不随应用打包，以包文件发布。第三方作者在自己的文件夹里用同样的布局。
- 内置插件（`plugins/`）还必须带 `ja-JP`，且三种语言键完全一致（`plugins/_testing/locale-check.test.ts`）。

### 2.2 发布包（`.odplugin`）

| 规则 | 内容 |
|---|---|
| 格式 | zip 文件 |
| 文件名 | `<id>-<version>.odplugin`，如 `org.example.notes-0.2.0.odplugin`；文件名里的 id 和版本必须等于清单里的 |
| 结构 | `manifest.json` 在压缩包**根目录**（没有外层文件夹） |
| 不得包含 | 测试文件（`*.test.*`）、`._*`、`.DS_Store`、符号链接 |
| 大小 | ≤ 200 MB（主进程 `MAX_PACKAGE_BYTES`，按解开后的文件总和） |
| 生成 | 只用 `pnpm plugin:pack <插件目录>` 生成（先跑 `plugin:check`），产物在 `dist/plugins/<id>-<version>.odplugin` |

安装后包被放到数据目录 `~/Library/Application Support/onedesk/plugins/<id>/<version>/`。内核加载时要求文件夹名等于 `id`、版本文件夹名等于 `version`（否则 `idMismatch` / `versionMismatch`）。同一 id 的多个版本可以并存（§9）。

---

## 3. 清单 `manifest.json`

校验严格：**任何未知字段、缺少必填字段、类型不对、引用不存在的东西，整个包都不加载**（插件页上列为“被拒”，带一个稳定的原因码）。写完立即 `python3 -m json.tool manifest.json` 校验 JSON。

### 3.1 顶层字段

| 字段 | 类型 | 必填 | 规则 | 违反时的原因码 |
|---|---|---|---|---|
| `id` | string | 是 | 只能是小写字母、数字、`.`、`-`、`_`；1–128 字符；不以 `.` 开头或结尾；不能是 `core`。约定用反向域名（`org.example.notes`）；官方插件用 `org.onedesk.<名>` | `badId`；与文件夹名不同 `idMismatch` |
| `version` | string | 是 | semver（`0.1.0`、`1.2.0-beta.1`） | `badVersion`；与版本文件夹不同 `versionMismatch` |
| `apiVersion` | string | 是 | 必须是 `"2"`（字符串） | `apiVersion` |
| `name` | string | 是 | 语言键（不是文字） | — |
| `description` | string | 否 | 语言键 | — |
| `icon` | string | 是 | lucide 图标名（kebab-case，如 `sticky-note`） | — |
| `main` | string | 是 | 包内相对路径，以 `.js` 结尾，文件必须存在，不得含 `..` 或绝对路径 | `mainMissing` |
| `author` | string | 否 | 纯文字 | — |
| `license` | string | 否 | 纯文字（官方插件写 `MIT`） | — |
| `homepage` | string | 否 | 纯文字 | — |
| `upgradesFrom` | string | 否 | semver 范围（如 `>=0.1.0, <0.3.0`（两个条件之间要有逗号）），见 §9 | `badUpgradesFrom` |
| `requires` | object | 否 | 权限，见 §7 | 见 §7 |
| `depends` | array | 否 | 依赖的其他插件，见 §3.4 | `badDepends`、`undeclaredDepend` |
| `exports` | object | 否 | 给依赖方的能力，见 §3.4 | `badExports` |
| `implements` | object | 否 | 实现的插件接口，见 §3.5 | `badImplements` |
| `uses` | array | 否 | 使用的插件接口，见 §3.5 | `badImplements` |
| `activation` | string[] | 否 | 除“被用到”以外的激活时机；目前只能是 `"workspace.opened"`，不得重复 | `badActivation` |
| `contributes` | object | 否 | 插件提供的东西，见 §4 | 见 §4 |

其他拒收原因：文件不是合法 JSON `badJson`；字段未知、类型不对、缺必填 `schema`；没有 `manifest.json` `noManifest`。

### 3.2 名字的写法

- **短名**（kind、page、tree、command、action、setting 的 `id`/`name`，结果标签页 id、结果区动作 id）：`[A-Za-z0-9._-]`，1–64 字符，**不能含 `:`**。同类里不得重复。违反：`badName` / `duplicate`。
- **全名**：`<插件 id>:<短名>`，如 `org.onedesk.note:note`。清单里写自己的东西用短名，写别人的用全名，写内核的用内核名：命令 `plugin.grantFolder`、`node.newGroup`；树 `resources`（通用资源树）。
- 代码里 `host.resources.create({ kind })` 等既可写短名也可写全名。
- 接口名：`<名字>/<主版本>`，名字 `[a-z0-9._-]+`，版本 1–6 位数字，总长 ≤ 128，如 `onedesk.ai.chat/1`。

### 3.3 文字都是语言键

`name`、`description`、所有 `label`、`newName`、`hint`、`confirm`、`ai.description` 等都是 `locales/*.json` 里的键。内核把它换成多语言标签；找不到翻译时显示键本身（这算缺陷，`plugin:check` 会查出缺键）。

### 3.4 `depends` / `exports`（插件之间的依赖）

```jsonc
"depends": [ { "id": "org.onedesk.datasource", "version": "^0.1" } ],
"exports": {
  "kinds":   [ { "id": "note", "actions": true, "read": true } ],
  "trees":   [ { "id": "library" } ],
  "pages":   [ { "id": "editor" } ],
  "actions": [ "query" ]
}
```

| 字段 | 规则 |
|---|---|
| `depends[]` | 每项只有 `id`、`version`（semver 范围）；不得依赖自己、不得重复；最多 32 项。依赖未安装、未启用或版本不在范围内时，本插件保持关闭（资源仍可见，灰显） |
| `exports.kinds[]` | 每项 `{ id, actions?, read? }`，`id` 是自己的 kind；`read: true` 允许依赖方读这种资源（读不到密钥字段）；`actions: true` 允许依赖方给它加动作 |
| `exports.trees[]` | `{ id }`，只能是自己的 `source: "stored"` 树；依赖方的 kind 可以放进去（`tree: "<你的 id>:<树>"`） |
| `exports.pages[]` | `{ id }`，自己的页面；依赖方的 kind 可以借用（`page: "<你的 id>:<页>"`） |
| `exports.actions[]` | 自己的动作 id（字符串）；依赖方可以 `host.actions.call` 调用。带 `confirm` 的动作不能导出 |

`exports` 只允许 `kinds`、`trees`、`pages`、`actions` 四个键。违反：`badExports`。kind 的 `tree`/`page` 写了别的插件的全名，而那个插件不在 `depends` 里：`undeclaredDepend`。

### 3.5 `implements` / `uses`（插件接口）

内核把接口名当不透明字符串，只比较名字。

```jsonc
// 实现方
"implements": { "onedesk.ai.chat/1": { "actions": ["chat", "models", "test"], "kind": "connection" } },
"exports": { "actions": ["chat", "models", "test"] },
// 使用方
"uses": ["onedesk.ai.chat/1"]
```

- `implements.<接口>.actions`：非空，每个都必须在自己的 `exports.actions` 里，不得重复。
- `implements.<接口>.kind`：可选，自己的 kind 短名，作为调用时的“锚点资源”（如服务商连接）。不写则 `interfaces.call` 不需要资源（D445）。
- `implements.<接口>.kinds`（D487）：可选，更多自己的 kind 短名，这些资源也能把调用带到这个实现者（`interfaces.call(…, { resource })` 按资源的类型找实现者）。不得与 `kind` 重复。
- `uses`：接口名列表，不得重复；它是一项权限（`uses:<接口>`），允许列出实现者、读取实现者的锚点资源（不含密钥）并调用。
- 违反：`badImplements`。
- 已有的接口（阶段 7）：`onedesk.witness/1`——请一个证明人见证一卷。动作 `witness({ hash, root })` → `{ data: { witness } }`（加进卷的证明人，§27 的写法）或 `{ data: { error: { code } } }`（`notSet`：没设登记处；`offline`：没有回答；`refused`：答的不是；`badRoot`）；`check()` → `{ data: { state: "ok" | "changed", size, at, since? } }`：对照它记下的公开日志（`changed` 一旦出现就一直是）。参考实现：登记处的邮戳 `org.onedesk.postmark`，存证簿 `org.onedesk.evidence` 使用它。

---

## 4. `contributes`

全部可选。各子项都是严格校验（未知字段 → `schema`）。

### 4.1 `kinds`（资源类型）

```jsonc
{
  "id": "memo", "label": "kind.memo", "icon": "file-text",
  "tree": "resources", "page": "editor", "newName": "kind.memo.new",
  "defaults": { "text": "" },
  "fields": { "text": { "type": "longtext" } },
  "draggable": true, "accepts": [], "menu": ["duplicate"],
  "children": false, "drop": false
}
```

| 字段 | 类型 | 必填 | 说明与规则 |
|---|---|---|---|
| `id` | string | 是 | 短名 |
| `label` | string | 是 | 语言键 |
| `icon` | string | 是 | lucide 图标名 |
| `tree` | string | 否 | 出现在哪棵树：`resources`（通用资源树）、自己的 `stored` 树短名、或依赖方导出的树全名。不写则不出现在任何树。未知树 `unknownTree` |
| `page` | string | 否 | 打开时用的页面：自己的页面短名，或依赖插件导出的页面全名。未知 `unknownPage` |
| `newName` | string | 否 | 新建时的默认名（语言键） |
| `defaults` | object | 否 | 新建资源的初始 `body` |
| `fields` | object | 否 | body 字段的声明，键是 body 的键，见下表 |
| `draggable` | bool | 否 | 节点可拖动。放在资源树（`tree: "resources"`）里的类型必须写 `true`：资源由用户放到想放的分组里（D476，`plugins/_testing/kinds-movable.test.ts` 检查） |
| `accepts` | string[] | 否 | 可以放进来的子类型：自己的短名、全名或 `*`。未知 `unknownKind` |
| `menu` | string[] | 否 | 右键菜单命令：自己的命令短名或内核命令。未知 `unknownCommand` |
| `children` | bool | 否 | 代码在存储的子节点之后再补子节点（`host.kinds.handle(kind, { children })`）。必须有 `tree`，否则 `childrenWithoutTree` |
| `drop` | bool | 否 | 拖到它节点上的东西交给代码处理（`host.kinds.handle(kind, { drop })`）。必须有 `tree`，否则 `dropWithoutTree` |
| `embed` | bool | 否 | D481：别的资源用 `![[名称]]` / `![[名称#标题]]` 嵌入它时，显示什么由代码给出（`host.kinds.handle(kind, { embed })`）。不声明时显示成卡片（图标、名称、说明） |
| `place` | bool | 否 | D487：用户把节点拖进、移到这种资源下面，或在它下面新建时，落在哪里由代码决定（`host.kinds.handle(kind, { place })`）。必须有 `tree`，否则 `placeWithoutTree` |
| `unit` | bool | 否 | 阶段 4（D529）：这种资源是一个同步单元的根，例如一本书：它连同下面的全部资源在几台设备之间作为一个整体对账，它放在哪里归工作区。是不是根在资源新建时按当时的清单定下来，以后不变（改清单不影响已有的资源）；书里的书不单独成为单元，归最外面那一本。必须能装别的资源（`accepts` 不空），否则 `unitWithoutChildren` |
| `readerLayer` | bool | 否 | 阶段 5（D549，书-21）：读者自己的东西（书签、批注）。可以建在订阅来的只读副本里、在那里改和删；副本换新版时不删它们；它们照常同步。书插件的“我的标注”“书签”用它 |
| `filed` | string | 否 | 阶段 6（D574，§8.3）：别的插件经 `letters.file` 登记进收文簿的东西用哪两种类型：`"letter"` 是那份登记（一种没有签名的来件），`"page"` 是它下面的页（外来单据，副本）。每种各至多一个，而且同一个插件要有 `letters: true` 的类型；否则 `badFiled`。`page` 那种若有 `accept` 含 `"file"` 的附件字段，登记带的文件放进去 |
| `wakes` | bool | 否 | 阶段 6（D578，补-28）：这种资源可以定闹钟（每个资源最多一个），到点由内核以来源 `scheduled` 运行本插件的动作 `wake`（必须有，`kinds` 含这种类型，否则 `wakesWithoutAction`）。装插件时告诉用户“这种页可以到点叫醒、运行”。见 §7.2 **wake** |
| `acts` | array | 否 | 阶段 7（D721）：这种页“可以分开授权的事”，经管人员页上按它列勾选项，成员表里写成 `act:<name>`。每项 `{ name, label, event?, action? }`：`name` 小写字母开头、字母数字、最长 32；`label` 是语言键；`event` 是这件事对应的页面事件，`action` 是本插件的动作（两个都不写就是“填写”，即保存）；最多 32 项，名字不重复，否则 `badAct`。没有声明的类型只有通用的几件事（新建、修改、移动、删除、盖章、提修订提案） |
| `order` | bool | 否 | 阶段 7（D721，共-28）：这种页要在一处排定先后（单据、账页）。书里有这种页、又不止一个人用时，要先指定一台主机放正本 |

声明了 `refs: true` 的文本字段（D482）：内核在页面视图里给它标上 `refs`，外壳在里面输入 `[[`、`![[` 或 `[[=` 时弹出候选列表。引用的写法是 `[=]路径/名称[#节][|参数]`：`路径` 是上级的名字，从后往前匹配，用来区分同名资源；名字里的 `/`、`#`、`|` 写成 `\/`、`\#`、`\|`。插件不用为此做任何事。

`fields.<键>`：

| 字段 | 说明 |
|---|---|
| `type`（必填） | `text`、`longtext`、`code`、`number`、`boolean`、`date`、`datetime`、`enum`、`secret`、`ref`、`attachment`（D484）、`rows`（阶段 7，D629：一组对象，页面上是一张可以增删改的表；导入时只查它是数组） |
| `grants` | 只能是 `"network"`，只用于 `type: "text"` 和 `type: "rows"`（阶段 7，D629：一行一个，取每行的 `url`）：这个字段里网址的主机会放行给插件。要求 `requires.network.fromResources: true`，否则 `grantsUndeclared`；别的值 `badGrants` |
| `secrets` | 只用于 `text`/`longtext`/`code`，不能与 `grants` 同时用：文字里可以写 `{{secret:名字}}`，保存的文字里出现的名字就是用户允许这个资源使用的密钥。违反 `badSecretsField` |
| `refs` | 只用于 `text`/`longtext`/`code`，不能与 `grants` 同时用：文字里的 `[[名字]]` 是对其他资源的引用。`type: "ref"` 的字段不能再带 `refs`/`grants`。违反 `badRefsField` |
| `label` | 字段名（语言键），显示在引用面板等处 |
| `accept` | 只用于 `type: "attachment"`，必填：`["image"]`（一张图片），或含 `"file"`（阶段 6，D574：任何存得下的文件——图片和文档：PDF、xlsx、docx、zip、JSON、XML、CSV、文本，值是一组附件）。附件字段不能带 `refs`/`secrets`/`grants`。违反 `badAttachmentField` |
| `withheld` | `true`：保留字段（D487 §21）。资源发布成学生版时不带它，除非这次 `reveal` 了它，或类型的 `seal` 给出了它的写法（那时带指纹和原文，原文导入后只进钥匙串，见 §5.7、§7 `sealed`） |
| `aiWritable` | 阶段 7（D632）：`false` 时这个字段只有用户自己能改：AI 的修改提案里改它的那一处不成立（像受保护字段一样被拒）。缺省 `true`。用于“替别人见证”这种只该由本人打开的开关 |

- `type: "secret"` 的字段由框架直接写进钥匙串；资源里只存 `{ "secret": "<名字>" }`，插件永远拿不到值，也不能写它。
- `type: "ref"` 的字段存成 `{ "ref": "<资源编号>" }`（没选时 `{ "ref": null }`），内核据此记成引用：改名、删除目标时会提示，导出导入时跟着换编号。页面表单里绑定它的 `kind: "ref"` 字段拿到和交回的都是编号的文字，由内核换成这个形状（D498）；插件自己 `resources.update` 时要写 `{ "ref": id }`。
- 带 `grants`、`secrets` 或 `type: "secret"` 的字段是**受保护字段**：插件不能改（只有用户能改），升级迁移也不能改（§9）。

### 4.2 `pages`（页面）

```jsonc
{
  "id": "editor",
  "actions": [
    { "id": "count", "role": "run", "action": "count", "label": "action.count", "icon": "hash", "primary": true, "shortcut": ["Mod", "Enter"] },
    { "id": "save", "role": "save", "label": "action.save", "icon": "save", "shortcut": ["Mod", "S"] }
  ],
  "resultTabs": [ { "id": "out", "type": "output", "label": "tab.output" } ],
  "recompute": false, "usesEnv": true, "startup": false
}
```

| 字段 | 说明 |
|---|---|
| `id`（必填） | 短名 |
| `actions` | 页面的按钮，见下表；同页内 id 不得重复（`duplicate`） |
| `resultTabs` | 结果区标签页 `{ id, type, label, icon? }`，`type` 是 `output`、`history`、`view`；id 是短名且不重复 |
| `recompute` | 绑定内容停止变化约 300 ms 后带草稿重新 `render`（实时预览） |
| `usesEnv` | 页面使用环境（显示环境选择）。**默认 `true`**（D466）；只有经用户同意的例外才写 `false` |
| `startup` | 启动且没有标签页时打开的独立页面。每个插件最多一个；这个页面不能被任何 kind 或 tree 使用。违反 `badStartup` |

页面按钮 `pages[].actions[]`：

| 字段 | 说明 |
|---|---|
| `id`（必填） | 页内唯一；`role: "event"` 时它就是发给 `onEvent` 的事件名 |
| `role`（必填） | `run`：运行 `action` 指定的动作；`save`：保存资源（**保存内容的唯一方式**）；`save-run`：先保存再运行；`event`：发页面事件给 `onEvent`；`command`：执行命令 |
| `label`（必填） | 语言键 |
| `icon`、`primary`、`danger`、`shortcut` | 可选；`shortcut` 如 `["Mod", "S"]` |
| `action` | `run` / `save-run` 必须有（否则 `missingAction`），必须是自己的 `contributes.actions` 里的 id（否则 `unknownAction`） |
| `command` | 代替 `action`：自己的命令短名；只能配 `role: "run"` 或 `"save-run"`；不能与 `action` 同时写（`actionAndCommand`）；未知 `unknownCommand` |
| `ignoreRequired` | `true` 时外壳在这个按钮前不检查必填字段 |

外壳把前 4 个按钮显示出来，其余放进“更多”。必填字段（视图字段 `required: true`）在 `run`、`save-run` 前由外壳检查，`save` 前不检查。

### 4.3 `actions`（动作：会“运行”的东西）

```jsonc
{ "id": "count", "label": "action.count", "icon": "hash", "kinds": ["memo"], "output": "text",
  "confirm": null, "ai": null }
```

| 字段 | 说明 |
|---|---|
| `id`、`label`（必填） | 短名、语言键 |
| `output`（必填） | `table`、`text`、`link`、`file`（D567）、`none`；动作返回的 `output.type` 必须与之相同（否则运行失败 `badOutput`） |
| `kinds` | 适用的资源类型（自己的短名，或依赖插件导出的 kind 全名）。不写 = 不绑定资源（可在命令面板运行）。未知 `unknownKind` |
| `icon` | 可选 |
| `shortcut`、`saveFirst` | **不起作用，不要再写**（D491）。内核仍然接受这两个键，只是为了不让已有的清单被拒；下一个清单版本会去掉。快捷键写在页面按钮上（§4.2 的 `shortcut`）；“先保存再运行”用页面按钮的 `role: "save-run"` |
| `confirm` | 可选，语言键：外壳运行前先请用户确认。带 `confirm` 的动作不能导出、不能给 AI 用 |
| `ai` | 可选：允许外部 AI 客户端（MCP）运行，见 §4.9 |

一次运行会被记录（历史、审计），可以报告进度和部分输出。

### 4.4 `trees`（插件的树）

```jsonc
{ "id": "files", "label": "tree.files", "icon": "folder", "source": "provided", "page": "node", "toolbar": ["refresh"] }
```

| 字段 | 说明 |
|---|---|
| `id`、`label`、`icon`、`source`（必填） | `source`：`stored`（节点是资源，移动/改名/删除是内核命令）或 `provided`（节点由插件的 `children`/`path` 处理函数按需提供） |
| `page` | 节点打开时的页面（自己的页面短名；未知 `unknownPage`） |
| `toolbar` | 树工具栏上的命令（自己的命令短名或内核命令；未知 `unknownCommand`） |

### 4.5 `commands`（命令）

`{ "id": "duplicate", "label": "command.duplicate", "icon": "copy", "palette": false }`。显示在菜单里；`palette: true` 时也进命令面板。由 `host.commands.handle` 处理（§5.4）。

约定（D430）：provided 树节点菜单里，短名为 `move`、`copy`、`rename` 的命令（全名以 `:move`、`:copy`、`:rename` 结尾）由外壳接到拖放、“移动到/复制到”和就地改名上。参考 `org.onedesk.files`。

### 4.6 `settings`（插件设置，显示在插件页）

```jsonc
{ "name": "limit", "label": "setting.limit", "type": "number", "default": "100", "hint": "setting.limit.hint" }
```

| 字段 | 说明 |
|---|---|
| `name`、`label`、`type`、`default`（必填） | `type`：`text`、`number`、`boolean`、`enum`、`resource`。`default` **一律是字符串**，且必须是合法值：`number` 能解析成有限数；`boolean` 是 `"true"`/`"false"`；`enum` 是某个选项的 `value`；`resource` 必须是 `""` |
| `options` | 只有 `enum` 有且必须非空：`[{ "value", "label" }]`；其他类型不得写 |
| `kinds` | 只有 `resource` 有且必须非空：自己的 kind 短名、别的插件 kind 全名，或 `@implements:<接口>`（该接口必须在自己的 `uses` 里）；其他类型不得写 |
| `hint` | 可选语言键 |

违反任一条：`badSetting`。代码用 `ctx.host.settings.get(name)` 读，得到字符串。

### 4.7 `menus`

`{ "new": ["memo"] }`：“新建”菜单里的条目，必须是自己的 kind（否则 `unknownKind`）。

### 4.8 `locales`、`languages`、`events`、`resultActions`

| 键 | 说明 |
|---|---|
| `locales` | `{ "en-US": "locales/en-US.json", "zh-CN": "locales/zh-CN.json" }`。写了就必须有 `en-US`（`localeMissing`）；每个文件必须存在于包内且是 `{ "键": "文字" }` 的平面 JSON（`badLocale`）。见 §8 |
| `languages` | 语言包插件专用：`[{ "locale", "name", "shell": "shell/<locale>.json" }]`，翻译外壳自己的文字。最多 64 个；`locale` 是 BCP 47（字母数字和 `-`，≤ 35）；`name` 非空 ≤ 100 字；`shell` 是包内 `.json` 文件；不得重复。违反 `badLanguages`。参考 `org.onedesk.lang.zh-cn` |
| `events` | 订阅的事件，只能是 `resource.changed`、`run.ended`、`letter.received`、`letter.replied`、`letter.reply`（D487 §35）、`letter.ballot`（阶段 6.5，D711），不得重复（`badEvents`）。用 `host.events.on` 注册处理函数 |
| `resultActions` | 加到别的运行结果区的按钮：`{ id, label, icon?, outputTypes, action }`；`outputTypes` 非空不重复（`table`/`text`/`link`/`file`/`none`）；`action` 必须是自己的**不带 `kinds`** 的动作。违反 `badResultActions`。被点时动作的 `input.runId` 是那次运行，只有这次点击期间能 `runs.read` 它（D439） |

### 4.9 给外部 AI 客户端（MCP）的动作：`actions[].ai` 与 `aiTools`

```jsonc
"ai": { "readOnly": true, "description": "ai.runDesc",
        "params": [ { "name": "since", "type": "text", "required": true, "description": "ai.since" } ],
        "describe": "describeParams" }
```

- `readOnly` 必须为 `true`；带 `ai` 的动作不得有 `confirm`（违反 `badAiAction`）。
- `params` 最多 32 个；`name` 以字母或 `_` 开头、只含字母数字 `_`、≤ 64、不重复；`type` 是 `text`、`number`、`boolean`，或带非空 `options` 的 `enum`；可选 `required`、`description`、`options`、`default`（字符串）。
- `describe`：本插件另一个动作的 id（不能是自己，那个动作的 `ai` 也不能再有 `describe`），用来说明某个资源的参数。
- `contributes.aiTools[]`：`{ name, description, inputSchema, action, freeQuery? }`。`name` 小写字母开头、只含小写字母数字 `_`、≤ 40、不含 `__`、不重复；`inputSchema` 顶层必须是 `type: "object"`，只能用 `type`、`properties`、`items`、`required`、`additionalProperties`（布尔）、`enum`、`minimum`、`maximum`、`minLength`、`maxLength`、`description`、`default`、`title`；`action` 必须是自己的、带 `ai`、不带 `kinds` 的动作。违反 `badAiTools`。
- 内核给 AI 的通用工具是 `search`（可加 `within`：只在一个资源下面找）、`describe`、`run`、`get_run`、`tree`（一个资源下面的子树）、`read`（一个资源页面上的各字段和引用，哪些能提修改）、`propose`（提出修订提案，D487 §29；工作区配置 `mcp.allow_proposals` 打开才行，默认关）。插件的 `aiTools` 排在后面，名字前加插件前缀（如 `org_onedesk_book__book_contents`）。
- 内核在 AI 运行里只允许读：写资源、写文件、改设置、`plugins.*`、`ui.*`、明文密钥、非 GET 请求、传输都被拒（`denied`，`reason: "aiRun"`）；只返回用户标记“AI 可见”的资源。详见 `docs/redesign/ai-interface.md`。

---

## 5. 入口与处理函数

### 5.1 `main.js`

```js
export default {
  activate(host) {
    // host 只用来注册处理函数；activate 里不能调用宿主方法（没有正在进行的调用，会被拒 callEnded）
    host.pages.handle("editor", { render, onEvent, save });
    host.actions.handle("count", async (ctx, input) => ({ output: { type: "text", text: "…" } }));
    host.commands.handle("duplicate", async (ctx, context) => [ /* 效果 */ ]);
    host.trees.handle("files", { children, path });
    host.kinds.handle("memo", { migrate, children, drop });
    host.events.on("resource.changed", async (ctx, event) => {});
  },
};
```

- 只能注册清单里声明过的名字；注册未声明的（页面、动作、命令、树、kind、事件，或没声明 `children`/`drop` 的 kind 的这两个处理函数）会让激活失败（`denied`）。
- 处理函数可以是 async；返回值必须能 JSON 序列化，内核严格校验（未知字段即 `pluginError/badOutput`）。

### 5.2 `ctx`

每次调用都有一个新的 `ctx`，**只在本次调用的异步链上有效**（存起来给别的调用用会被拒 `staleContext`；调用结束或超时后再用会被拒 `callEnded` / `timeout` / `cancelled`）。

| 字段 | 何时有 |
|---|---|
| `target` | 总有：`resource:<id>`、`new:<kind>`、`node:<树>/<key>`、`page:<插件>/<页>`、`run:<id>` 等 |
| `resource` | 资源页、绑定资源的动作：`{ id, kind, name, description, tags, body, parentId, … }`。**只读**（被冻结）；密钥字段只有 `{ secret: "<名字>" }` |
| `draft` | 页面：未保存的绑定值，`{ "body.text": "…" }`（键是 bind 路径；密钥字段被剔除） |
| `params` | 页面与动作：`param: true` 字段的当前值（字符串表） |
| `node` | provided 树节点页：`{ tree, key }` |
| `run` | 运行结果页的 `render`：那次运行（含 `input`、`params`）；这时表单应设为只读 |
| `row` | 表格行按钮触发的 `onEvent`：那一行的 `rowKeys` 值（否则行号） |
| `runId`、`envId` | 动作运行时 |
| `scheduled` | 阶段 6（D578）：到点由闹钟开始的运行里是 `true`（没有人在页面前：`ui.ask` 被拒 `denied/scheduled`，`ui.notify` 可以发系统通知） |
| `actor` | 阶段 7（D742）：谁在做，`{ person, name }`（根指纹、名字）。本人在自己电脑上操作时是本人；主机替成员入账时是交的人；AI 的运行、事件处理函数里是 `null`，没有身份时也是 `null`。只读，插件改不了。账簿用它判断“填制人不能审核自己的单据” |
| `locale` | 界面语言，如 `zh-CN`（可能没有，按 `en-US` 处理） |
| `host` | 宿主接口（§7） |
| `t(key)` | 返回该键的 `Label`：字符串，或 `{ "en-US": "…", "zh-CN": "…" }` |
| `progress(fraction, message)` | 动作里报告进度（0–1，可省略；文字自己翻译）；不是宿主调用，取消后静默丢弃 |
| `cancelled()` | 同步返回本次运行是否已被取消；长循环里要检查 |

### 5.3 页面处理函数 `host.pages.handle(id, { render, onEvent?, save? })`

- `render(ctx)` → `{ view, values?, basis?, title?, icon?, breadcrumb?, readOnly?, actions? }`（只能有这些键，`RENDER_KEYS`）。`actions`（D565；D576 起所有页面都可以）：这一页此刻显示页面动作里的哪几个（清单里页面按钮的 `id`），不写就全显示；只能从清单里已声明的按钮里挑，写了清单里没有的 `id` 也不会多出按钮。一个树页面画几种节点时用；资源页按自己的状态换按钮时也用它，例如收文簿平时只有“登记一张单据…”（`role: "event"`），点了以后展开登记表，工具栏换成“登记”（`save-run`）和“取消”——同一时刻不摆两个作用重叠的按钮（§0.5）。按钮随视图状态变，页面要写 `recompute: true`，视图状态一变外壳就重新 `render`。`view` 是视图节点数组（§6）；`breadcrumb` 每项 `{ label, key? }`。
- `onEvent(ctx, event)` → `{ changes?, params?, message?, refuse? }` 或 `undefined`。`refuse`（阶段 7，附件乙 §4.3）：`{ code, params?, message }`，“这件事不能做”：用户在页面前时当作 `message` 显示；主机替成员入账时，这一件退回，`message` 写进回执。`changes`：bind 路径 → 新值，外壳写进草稿（仍未保存；只接受本页显示的、非受保护的字段）；`params`：新的页面参数（每个值是字符串）；`message`：提示（`Label`，可直接给 `ctx.t(...)`）。
- `save(ctx, changes, basis)`：只有**不编辑资源**的页面（`node:`、`page:` 目标）才会被调用，返回 `{ basis? }`。资源页的保存由内核做：表单字段 `bind: "body.x"` 经写入管线（权限 → 事务 → 修订 → 审计 → 事件）写进资源 body。

### 5.4 动作处理函数 `host.actions.handle(id, async (ctx, input) => …)`

`input` 是运行时的输入快照：页面的绑定值（`{ "body.text": "…" }`，**不含密钥字段**）；结果区动作还有 `input.runId`。取值顺序建议：`input` → `ctx.draft` → `ctx.resource.body`（见 §12 示例的 `textOf`）。

返回值只能有 `output`、`summary`、`failed`、`data`、`refuse`、`ephemeral`（“不留”的输出用户也能在结果区存成自己选的文件，`run.export` 取工作进程内存里那份，D566）：

| 键 | 说明 |
|---|---|
| `output` | 必须有（除非给了 `failed`）。`type` 必须等于清单的 `output`：<br>`{ type: "text", text, format?: "plain"\|"markdown", lineTones?, appearance?: "plain"\|"terminal" }`<br>`{ type: "table", columns: [{ key, label, numeric? }], rows: [[…]], total?, truncated?, appearance?, toneColumn?, lineColumn? }`（行数上限 10 000，多的被截断并标 `truncated`）<br>`{ type: "link", label, target, params? }`（`label` 是纯文字，要自己翻译）<br>`{ type: "file", file, name, mediaType }`（D567：动作做出的一个文件，例如导出的 Excel、出具的 PDF。`file` 写法同表格的数据文件；`name` 是单纯的文件名；`mediaType` 只能是 `text/csv`、`text/plain`、`application/json`、`application/pdf`、xlsx、docx、`application/zip`、`image/png`、`image/jpeg`，名字结尾要对应，内核会看文件内容核对，对不上是 `badOutput`；最大 100 MB。内核把它留在运行旁边，用户在结果区按“保存文件”存到自己选的地方；和 `ephemeral` 一起用时不写盘，只在内存里，≤ 20 MB）<br>`{ type: "none" }` |
| `summary` | 可选 `{ rows?, message? }`（`message` 是纯文字，自己翻译） |
| `failed` | 可选 `{ message }`：标记运行失败但保留 `output`/`summary`（例如程序非零退出但有有用输出）；不给 `output` 时保留最后一次部分输出。`message` 最长 2000 字 |
| `data` | 可选，任意 JSON（≤ 1 MB），只交给 `actions.call` / `interfaces.call` 的调用方，不随运行保存（D441） |
| `refuse` | 阶段 7（D765）：`{ code, params?, message }`，“这件事不能做”，运行算失败、显示 `message`；正本制里主机替成员做这个动作时，这一件退回，`message` 写进回执（和页面事件的 `refuse` 一样，§5.3） |
| `ephemeral` | 阶段 4.5b（D563）：`true` = **不留**。结果区照常显示（标“不留”），历史里只记这一次运行（状态、时间、摘要），输出不写进数据库和结果文件，只在工作进程内存里（最近 50 个），工作进程停了就没了。不能和数据文件（`output.file`）一起用。对方声明不让保存的内容用它；`summary.message` 照样会保存，别把那些内容写进去 |

动作输入、参数、输出各不超过 8 MB。抛出错误即运行失败（§10）。

### 5.5 命令 `host.commands.handle(id, async (ctx, context) => effects)`

`ctx` 只有 `target`、`locale`、`host`、`t`。`context`：`{ tree?, nodeKey?, target?, tabId?, args?, locale? }`。返回效果数组（或 `undefined` = 无）：

| 效果 | 字段 |
|---|---|
| `open` | `{ type: "open", target, params?, envId? }`（`target` 必须是合法目标） |
| `toast` | `{ type: "toast", message: Label, tone?: "success"\|"info"\|"warning"\|"danger" }` |
| `rename` / `reveal` | `{ type, tree, key }` |
| `close-target` | `{ type: "close-target", target }` |
| `confirm` | `{ type: "confirm", message, command, danger?, choices?, choiceArg?, irreversible? }`：确认后带 `args.confirmed = true` 再执行 `command`；`command` 只能是自己的命令全名；`choices` 1–8 个 `{ id, label?, danger? }` |
| `copy` | `{ type: "copy", text }` |
| `reload` | `{ type: "reload" }` |
| `openExternal` | `{ type: "openExternal", url }` |

命令不能返回 `pick-folder`（申请文件夹请用 `host.files.addRoot`）。命令执行后，本插件的 provided 树会被重新询问。

### 5.6 树 `host.trees.handle(id, { children, path })`（provided 树）

- `children(ctx, parentKey, offset)` → `{ nodes, next? }`。`parentKey` 为 `null` 是顶层；`next` 是下一批的 offset，不给表示没有了。每个节点只能有 `key`、`label`、`icon`、`expandable`、`target?`、`badge?`、`menu?`（自己的命令 id 或 `node.*`）、`draggable?`、`accepts?`、`external?`（`TREE_NODE_KEYS`）。`external`（D565）是一个 http/https 地址（≤ 2048 字）：用户点一下这个节点，就在新的浏览器标签页打开它（别的系统的旧管理页）；有它的节点不打开页面、没有菜单。
- `path(ctx, key)` → 从顶层到该节点的 key 数组（用于定位）。

### 5.7 kind 处理函数 `host.kinds.handle(kind, { migrate?, children?, drop?, embed? })`

- `migrate(body, fromVersion, ctx)`：升级接管旧版本资源时调用（§9），返回新 body 或 `null`（不变）。这是纯计算：只能读（`resources.get/list`、`files` 读、`params`、`storage.get/keys/readFrom`、`settings.get`、`process.ready`），写会被拒 `pureCall`。
- `children(ctx, node, own)`：清单 `children: true` 才可注册，补充子节点；参考 `org.onedesk.collection`。
- `drop(ctx, event)`：清单 `drop: true` 才可注册；只能 `resources.update`（随 drop 一起写入），其他写被拒 `inDrop`；参考 `org.onedesk.composite`。
- `place(ctx, { node, before })`（D487）：清单 `place: true` 才可注册。`ctx.resource` 是父资源，`node` 是 `{ id, kind, name }`（新建时 `id` 为 `null`），`before` 是用户想放在它前面的兄弟（`null` = 最后）。返回 `{ before }`（放在哪个兄弟前面，`null` = 最后）或 `{ refuse: Label }`（拒绝，提示用户）。纯计算（只能读，可以 `resources.tree`、`interfaces.call`），1 秒内不返回或返回不对，就按用户拖的位置放。只对用户的操作生效；插件自己 `resources.create/move` 不经过它。参考 `org.onedesk.book` 的 `book.js`。
- `embed(ctx, { section, args, inline })`（D481；`args`、`inline` 是 D487）：清单 `embed: true` 才可注册。`args` 是调用方给的参数（`sequence` 的项、`host.resources.embed`），最多 4 KB；**带参数的引用**（D487 §17）`![[名称 | C=37]]`、`[[=名称 | C=37]]` 的参数由内核读好（`名字=值`，逗号分开，双引号里可以有逗号，`{{环境参数}}` 按标签页的环境填好）放进 `args`（名字 → 文字）。`inline: true` 表示行内调用：返回 `{ text, error? }`（一行，最多 200 字；`error: true` 时 `text` 是出错的说明），不返回 `view`。参数写错时内核不调用插件。参考 `org.onedesk.formula`。
- **可交互的嵌入**（D487 §19，K11）：`embed` 的回答还可以有 `form` 节点（字段**不能**写 `bind`，值属于这一处嵌入）、`values`（表单字段的初始值，名字 → 文字）和 `actions: [{ id, label, icon? }]`（最多 4 个按钮，画在嵌入下面）。读者点了按钮，外壳发 `resource.embedAct`，内核调用 `embedAct(ctx, { section, args, action, values })`（同样只能为声明了 `embed: true` 的类型注册），回答 `{ view?, actions?, values?, message? }`：新的样子（同样检查）、按钮、表单的值、提示。`embedAct` 是用户的操作：插件可以写**自己的**资源、打开目标（`ui.open`），和页面事件一样；不能写别的插件的资源。参考 `org.onedesk.exercise` 的练习页、`org.onedesk.formula` 的试算。别的资源写了 `![[名称]]`（`section` 为 `null`）或 `![[名称#标题]]` 时调用，返回 `{ view, sectionMissing? }`：`view` 只能有 `text`、`table`、`link`、`image`、`sequence` 节点（只读，序列化后最多 512 KB），`ctx.resource` 是被嵌入的资源，`ctx.envId` 是显示它的标签页的环境（`{{名字}}` 照常用 `host.params.get` 取值）；找不到那一节时返回 `{ view: [], sectionMissing: true }`。Markdown 正文的插件按标题取节，参考 `org.onedesk.note` 的 `sectionOf`。

- `seal(ctx)`（D487 §21，K10）：有保留字段（`fields.<键>.withheld: true`）的类型可以注册。发布学生版时，内核对每个这种资源调用它（纯计算，5 秒内），`ctx.resource` 是那一版存档里的资源（带 `parentId`）。返回 `{ checks: { 字段: [可接受的写法…] } }`：列出的字段带上指纹（每个写法加盐取哈希）和原文（导入后原文只进学生的钥匙串）；列表为空的只带原文；没列出的保留字段学生版里没有。写法由插件自己先规范化，判的时候用同样的规范化再调用 `host.sealed.check`。参考 `org.onedesk.exercise` 的 `sealed.js`。

### 5.8 事件 `host.events.on(name, async (ctx, event) => …)`

只能订阅 `contributes.events` 里的（`workspace.opened` 写在 `activation` 里）。`resource.changed` 的 `event` 是 `{ id, kind, change, by }`：`change` 是 `created`、`updated`、`deleted` 等；`by`（阶段 7，D847）是谁改的，`{ person, name }`，和 `ctx.actor` 一样（正本制里主机替成员入账时是那个成员，`name` 可能是 `null`），插件、同步、内核改的是 `null`。事件处理函数不能联网、不能运行程序、不能改文件（`notInRun`）；它写的资源不会再触发本插件的事件。

---

## 6. 视图树（`render` 返回的 `view`）

内核严格校验每个节点：未知节点类型或字段 → `pluginError/badOutput`。共有八种节点：`form`、`text`、`table`、`link`（§6.1–6.4）、`image`（§6.4b）、`sequence`（§6.4c）、`conversation`（§6.4a，只有写作辅助的实现者用）、`flow`（§6.4d）。嵌入视图（§5.7 `embed`）只能用其中的 `text`、`table`、`link`、`image`、`sequence`，可交互的嵌入另外可以有不带 `bind` 的 `form`。节点的定义以 `crates/protocol` 的 `ViewNode` 为准。测试里用 `checkView(view)`（`plugins/_testing/view-check.ts`）检查，空数组 = 合法。

### 6.1 `form`

| 字段 | 必填 | 说明 |
|---|---|---|
| `type: "form"`、`id` | 是 | `id` 在视图内唯一 |
| `layout` | 是 | `"strip"`（一行）或 `"stack"`（竖排） |
| `label` | 否 | `Label` |
| `fields` | 是 | `ViewField[]` |

**表格字段**（D487 §27，K15）：`kind: "rows"` 的字段是一张可以填的表，值是行的数组（每行是 列名 → 值），必须带 `columns: [{ name, label, kind, options?, kinds?, readOnly? }]`（1–20 列；列的种类只能是 `text`、`number`、`date`、`enum`、`ref`、`boolean`；`ref` 列和普通引用字段一样由内核按 `kinds` 填选项）。最多 1000 行（`invalid/tooManyRows`）。外壳负责加行、删行、移动和保存；算出来的值不放进行里，由插件在页面上另外显示。参考 `org.onedesk.ledger` 的单据。

`ViewField`（只能有这些键）：

| 字段 | 说明 |
|---|---|
| `name`（必填） | 字段名 |
| `label`（必填） | `Label`（直接给 `ctx.t("…")`） |
| `kind`（必填） | `text`、`longtext`、`code`、`number`、`boolean`、`date`、`datetime`、`enum`、`secret`、`time`（`HH:MM[:SS]`，UTC）、`ref`（值是资源 id；绑定到清单里声明为 `type: "ref"` 的字段时，内核存成 `{ "ref": id }` 并记成引用，页面拿到的仍是 id，D498）、`multi`（从 `options` 里选多个，值是选中项的 `value` 按 `options` 的顺序用 `,` 连起来，所以 `value` 里不能有逗号；D477）、`attachment`（放图片的区域，§6.4b）、`rows`（可以填的表，见上） |
| `bind` | 编辑的页面值：资源页是 `name`、`description`、`tags`、`body.<键>`；其他页面是 `values` 里的名字。外壳负责未保存标记、⌘S、关闭前询问 |
| `param` | `true`：运行参数，只在标签页状态里，不保存 |
| `options` | `[{ value, label }]`（`enum`、`ref`、`multi`） |
| `presets` | 日期/时间字段的快捷值 `[{ value, label }]` |
| `fill` | `code`/`longtext` 占满剩余高度 |
| `language` | `code` 字段的着色语言 |
| `hint`、`placeholder` | `Label` |
| `envValue`、`envSource` | 来自环境的值和来源名（只显示） |
| `readOnly`、`required`、`maxLength` | 只读；必填（外壳检查，内核不查）；最多字符数 |
| `ephemeral`、`value` | 阶段 4.5b（D563）：**不留**的字段，只在这一次画的时候显示 `value`（文字，≤ 64 KB），不进页面的值、没保存的修改和保存；不能写 `bind`、`param`，内核把它设成只读。用来显示对方系统里不让保存的东西（例如遮蔽字段的明文）。别的字段不能写 `value` |
| `accept` | 阶段 6（D574）：`attachment` 字段收什么：`"image"`（缺省，一张图片）或 `"file"`（一组文件，图片和文档都行，每个可以“另存为…”）。和清单里这个字段的 `accept` 一致 |
| `kinds` | `ref` 字段可指向的 kind（全名，或本插件短名）；`@implements:<接口>`（接口在自己的 `uses` 里）= 实现它的插件在 `implements` 里写的 `kind` 和 `kinds`（`kinds` 是 D581 起才算进来的） |
| `columns` | 只用于 `rows`：表的列（见上） |
| `assist` | `{ off?, hint?, format? }`：`off: true` 时 AI 对话的“应用到”不写这个字段；`hint` 说这个字段该装什么 |
| `refs` | 由内核填，插件不写：这个字段绑定的是声明了 `refs: true` 的文字字段（§4.1），外壳在里面给出引用的候选 |

### 6.2 `text`

| 字段 | 说明 |
|---|---|
| `type: "text"`、`id`、`text`（必填） | `text` 是字符串 |
| `mono`、`language` | 等宽；代码着色语言 |
| `tone` | `default`、`muted`、`danger` |
| `format` | `plain`（默认）或 `markdown`（CommonMark，无 HTML；链接只认 http/https/mailto；支持 `[[名字]]` 引用） |
| `refLabels` | D487 §15：`{ 引用的文字: 显示的文字 }`，Markdown 里这些 `[[…]]` 显示成给的文字，点了仍然打开原来的目标（例：书里把 `[[第三章的名字]]` 显示成“第三章”）。最多 500 项，每项 ≤ 200 字 |
| `lineTones` | 每行一个：`default`、`muted`、`success`、`warning`、`danger`、`stderr` 或 `null` |
| `appearance` | `plain` 或 `terminal`（终端外观） |

### 6.3 `table`

| 字段 | 说明 |
|---|---|
| `type: "table"`、`id`、`columns`、`rows`（必填） | `columns: [{ key, label, numeric? }]`（`label` 是纯字符串）；`rows` 是值的数组的数组 |
| `rowTargets` | 与 `rows` 等长，点行打开的目标；`null` = 不打开。`node:` 目标只能指向自己的树，或自己 `uses` 的接口的实现者的树（D564），别的变成 `null` |
| `rowKeys` | 与 `rows` 等长的字符串（≤ 1000 字），作为 `ctx.row` 交回 |
| `rowActions` | 每行的按钮，最多 4 个 `{ id, label, icon? }`；点击发送名为 `id` 的页面事件 |
| `selectParam` | 让用户在表格里**选一行**（D474）：一个视图状态参数名 `view.<名字>`（必须同时有 `rowKeys`）。点一行（或用方向键移到行上按空格/回车）就把它设为那一行的 `rowKeys` 值，那一行显示为选中；`render` 和 `onEvent` 的 `ctx.params` 里都能读到。操作栏的按钮作用于“选中的那一行”时用它，不要另放一个选择框（§0.5） |
| `queryParam`、`paging`、`sortable`、`sorts`、`filterable`、`filters` | 阶段 4.5b（D563）：**行由别的系统分页、排序、筛选**的大表。`queryParam` 是一个视图状态参数 `view.<名字>`（页面要 `recompute: true`）；`paging: { offset, limit, total? }`（每页 1–500 行，`total` 不知道就不写）；`sortable` 是能点表头排序的列，`sorts: [{ column, asc }]` 是现在的排序；`filterable: [{ column, operators, values? }]` 是能筛选的列和比较（`eq`、`ne`、`in`、`empty`、`notEmpty`、`contains`、`between`；`values` 是可选的值 `[{ value, label }]`），`filters: [{ column, op, value? }]` 是现在的筛选（`empty`/`notEmpty` 不带值，`between` 两个值，`in` 一串）。用户翻页、排序、筛选时外壳把 `queryParam` 设成 JSON 文字 `{ "offset", "sorts", "filters" }`，页面带着它重新画：`render` 里 `JSON.parse(ctx.params["view.q"] \|\| "{}")`，去对方那里取这一页，原样把 `paging`/`sorts`/`filters` 写回来。等的时候外壳保留旧的行。排序、筛选各最多 20 个；写错是 `badOutput` |

### 6.4 `link`

`{ type: "link", id, label: Label, target }`，`target` 是 `resource:<id>` 等目标。

### 6.4b `image`（D484）

`{ type: "image", id, blob, alt?, width? }`：显示一张存在工作区里的图片。`blob` 是文件号（附件字段值里的 `blob`），内核检查它确实存在；界面只为“用到它的资源”读取它，所以插件只能显示自己资源（或正在嵌入的资源）的图片。`width` 是 `small`、`medium`（默认）、`large`、`original`。

**附件字段**（`fields.<键>.type: "attachment"`）：值是 `{ blob, name?, type, size, width?, height? }` 或 `null`。在 `render` 里把它写成 `kind: "attachment"` 的表单字段，外壳会画成放图片的区域：拖入、粘贴，或者用系统对话框选择文件。阶段 6（D574）：声明了 `accept` 含 `"file"` 的字段，表单字段写 `accept: "file"`，值是一组附件 `[{ blob, name, type, size }]`，外壳列出每个文件（名字、类型、大小），可以添加、删掉、“另存为…”（只读时只能另存为）；文档类型由内核按文件内容认（PDF、xlsx、docx、zip、JSON、XML；CSV、文本按文件名），认不出的不收（`invalid/notAnImage`，沿用旧的原因码）。插件读不到文件内容；能把授权文件夹里的文件存进工作区（`host.files.importBlob`，阶段 6，D585），拿到的只是文件号，写进字段里用。声明了 `refs: true` 的文本字段里，`![说明](blob:文件号)` 是正文里的图片，粘贴截图时外壳会自动写进去。参考 `org.onedesk.image`。

### 6.4c `sequence`（D487）

`{ type: "sequence", id, items, toc?, mode?, start?, positionEvent? }`：一串条目一个接一个地读（一本书或其中一章）。
- `items[]`：`{ key, title, level, resource?, args?, book? }`。`key` 不重复（≤ 1000 字）；`title` ≤ 500 字；`level` 1–9（标题大小、目录栏缩进）；有 `resource` 的项，外壳在标题下面显示它的嵌入视图（`resource.embed`，带 `args`，≤ 4 KB），嵌入里的 Markdown 标题下移到这一项之下；`book: true` 表示这一项是一本子书的开头。资源已不在的项只显示标题。最多 20 000 项。
- `toc`：左边显示目录栏，点了跳过去，当前位置高亮。`mode`：`scroll`（默认，连续，只加载看得见的部分）或 `pages`（一屏一项，“上一页/下一页”和左右键）。`start`：先显示的项。
- `positionEvent`：读者在某一项停下 1 秒后，外壳发这个页面事件，`ctx.row` 是那一项的 `key`（不能以 `view.` 开头）。
- `selectParam`（D553，阶段 5 §26）：一个视图状态参数 `view.<名字>`。读者在某一项的正文里选中一段字、松开鼠标或按键以后，外壳把它设成 JSON `{ key, exact, prefix, suffix, start, end }`：那一项的 `key`、选中的字、前后最多 32 个字、从这一项显示出来的文字开头数第几个字到第几个字（照 W3C《网页标注数据模型》的 TextQuoteSelector 和 TextPositionSelector）。跨了几项只算第一项；取消选中就清空；太长的从后面截短（参数最多 1000 字）。工具栏的按钮作用于“选中的那段字”时用它（§0.5）。只在最外层的序列上有。
- `items[].marks`（D553）：画在这一项文字上的读者笔记，每项最多 2000 条 `{ id, exact, prefix?, suffix?, start?, end?, type, color? }`。`type` 是 `highlight`（涂底色，`color` 是 `yellow`、`green`、`blue`、`pink`，默认黄）或 `comment`（批注：字下一道线、页边一个记号；两个词照 W3C 标注模型的 highlighting、commenting）。外壳先按 `start`–`end`（那里的字就是 `exact` 时），再按 `exact` 和前后文，再按唯一一处 `exact` 找；都对不上就不画。点画出来的笔记打开资源 `id`。`exact` 1–1000 字，`prefix`、`suffix` 最多 64 字，`start` 要小于 `end`，否则 `badOutput`。
- `items[].pageBreak`（阶段 6，D582）：`true` 时打印出来这一项从新的一张纸开始（第一项除外）。屏幕上不变。书的目录给每一章（第一级）都设上。
- **打印**（阶段 6，D582）：外壳的“打印…”（⌘P）印眼前这个标签页的内容；序列印的时候一律连着排、所有项都加载完才出打印框，目录栏、页面上的按钮不印，表格、图片、代码尽量不跨页断开。插件不用为打印另做什么。
- 可以出现在嵌入视图里；嵌套最多 3 层，更深的只列标题。参考 `org.onedesk.book` 的 `toc.js`（划线和批注见它的 `marks.js`）。

### 6.4a `conversation`（D479）

`{ type: "conversation", id, turns, input?, targetTab? }`：一段对话，外壳画成一轮一轮的发言，最下面是输入框。
- `turns[]`：`{ role: "user" | "assistant", text, caption?, actions?, steps? }`。`steps` 是回答前查过的东西（最多 20 个）`{ label, detail?, failed? }`，外壳画成可展开的小字行。`text` 是 Markdown（用户的话按原样显示）；`caption` 是下面一行灰色小字（模型、token）；`actions` 最多 4 个按钮 `{ id, label, icon? }`，点了发送以 `id` 为名的页面事件，`ctx.row` 是这一轮的序号（和表格的 `rowActions` 一样）。
- `input`：`{ name, send, placeholder? }`。输入框里的文字是运行参数 `name`（不能以 `view.` 开头），回车运行页面上 `id` 为 `send` 的操作，Shift+回车换行；新的一轮出现时输入框清空。
- `targetTab`：从这个页面开始的运行带上那个标签页的当前值（`input["target.draft"]`，不含密钥）和信息面板里写的说明（`input["target.description"]`）；标签页没开着时不带。
- 同一页面上的表格不再撑满页面，按行数显示。

### 6.4d `flow`（D487 §23，K4）

`{ type: "flow", id, text, fields }`：一段 Markdown，`{{field:<名字>}}` 的地方是字段 `<名字>` 的输入控件（字段和 `form` 的一样，`bind` 或 `param`）。每个字段在文中恰好出现一次（否则 `badOutput`），最多 500 个。外壳把控件排在文字中间；长文字、代码单独成段；没有控件的行照常是 Markdown。像一张印好的、留着空的表。参考 `org.onedesk.document`。

### 6.5 界面状态

**页面的视图状态（D467）**：不由字段显示、只属于这个标签页的状态（例如笔记的“阅读/编辑”），用名为 `view.<名字>` 的页面参数保存。页面事件可以在返回的 `params` 里设置它（不需要对应的字段），之后 `render` 和 `onEvent` 的 `ctx.params` 里都有它；它**不会**交给运行——只有一个例外（D566）：页面里服务器分页的表格的 `queryParam`（翻页、排序、筛选那段 JSON）会交给运行，所以页面动作（例如“导出”）能按用户眼前的筛选和排序做。值是字符串，最长 1000 个字符。操作栏的切换按钮就用它，页面里不要再放同作用的控件（§0.5）。资源页要在视图状态变了以后重画（例如展开一张表单），页面写 `recompute: true`；按状态换工具栏上的按钮用 `render` 返回的 `actions`（D576）。

插件自己负责用这些节点表达**空状态、错误状态、加载/未就绪状态**：例如没有数据时给一条 `tone: "muted"` 的 `text` 说明下一步；出错时给 `tone: "danger"` 的 `text`；需要用户先授权文件夹或配置连接时说明并提供按钮（页面 `event`/`command`）。颜色、间距、明暗主题由外壳和设计 token 负责，插件不管。

---

## 7. 宿主接口 `ctx.host` 与权限 `requires`

### 7.1 权限一览

不声明就不允许。安装或升级时用户看到权限列表；列表变了要重新确认（指纹按权限原子计算）。阶段 1（D-6）起，系统程序的每个搜索目录也算一项权限（`programs:<名字> in <目录>`）：新版本多加一个 `searchPaths` 目录，就要用户重新确认。

| 声明 | 允许 | 权限原子 |
|---|---|---|
| `"files": true` | `host.files.*`，且**只在用户为本插件授权的文件夹里**（路径规范化、解析符号链接，`..` 和相似前缀被拒；数据目录内一律拒绝） | `files` |
| `"network": { "hosts": ["api.example.com"], "fromResources": true, "registry": true, "sessionStorage": "memory" }` | `host.network.request` 和 `transfer.download/upload` 访问这些主机，和/或本插件资源里 `grants: "network"` 字段写的主机。`registry: true`（阶段 7，D630）：还能访问这台电脑用的登记处（身份用的那个设置或 `ONEDESK_REGISTRY`），`host.network.registry()` → `{ url }`（没写 `denied/notRequested`；没设时 `url` 为 `null`）；只写这一项也算声明了联网，但只放行登记处的主机。`sessionStorage`（阶段 4.5b）：外部会话的令牌可以存在哪里，`memory`（缺省）或 `keychain`，见 7.2“连外部系统”。主机写法：`host`、`host:port`、`*.domain`、IPv4；只能小写字母数字 `-` `.`（否则 `badHost`）。本机/链路本地地址默认拒绝，除非资源明确写出该主机和端口（D308）。工作区和环境可以用 `network.allow` 再收窄 | `network:<主机>`、`network:@resources` |
| `"secrets": { "names": ["token"], "plaintext": false }` | 可用的密钥**名字**，以 `{{secret:名字}}` 占位符写在网址、请求头、请求体和程序环境变量里，由宿主代入，插件拿不到原值。名字 `[A-Za-z0-9._-]{1,128}`（否则 `badSecretName`）。`plaintext: true` 是另一项更强的权限：可以 `host.secrets.get` 读原值（官方插件不应申请） | `secrets:<名字>`、`secrets.plaintext` |
| `"programs": [{ "name": "psql", "source": "system", "searchPaths": ["/opt/homebrew/bin"] }]` | `host.process.run` / `transfer.capture` 运行这些程序（按名字）。`name` `[A-Za-z0-9._-]{1,64}` 不重复；`source: "system"` 在固定系统目录（`/usr/bin`、`/bin`、`/usr/sbin`、`/sbin`、`/usr/local/bin`、`/opt/homebrew/bin`）加 `searchPaths`（绝对路径或 `~/…`，≤ 8 个，无 `.`/`..`，最多一个 `*`）里找，不能写 `path`；`source: "plugin"` 必须写 `path`（包内相对路径）。违反 `badPrograms`。`process.allow` 可按工作区/环境收窄 | `programs:<名字>`；每个搜索目录一项 `programs:<名字> in <目录>`（阶段 1） |
| `"resources": true` | `host.resources.search` 读**所有**资源的基本信息（名字、类型、位置，不含 body）；`host.resources.tree` 读一个资源下面的整棵子树（D487） | `resourcesAll` |
| `"contents": true` | `host.resources.embed` 读别的资源被嵌入时显示的内容（D487）；`files.writeBlob` 可以写任何资源用到的图片 | `contents` |
| `"runs": true` | `host.runs.call` 运行别的资源（D487 §25，K14） | `runs` |
| `"code": true` | `host.code.run` 在一个空沙箱里运行一组文件（D487 §37，K21）：纯计算，那里没有任何宿主接口 | `code` |
| `"plugins": { "install": true }` | `host.plugins.list`、请用户安装其他插件。只允许 `install` 一个键（否则 `badPlugins`） | `plugins` |
| `"snapshot": true`（阶段 6，D583） | `host.resources.snapshot` 读出用户在本插件页面上选定的那一棵子树（一本书）的全部原始内容；装插件时告诉用户“能读出你在它页面上选定的一本书的全部原始内容”（不含保留的答案、“不留”的值、别人发来的副本） | `snapshot` |
| `"evidence": true`（阶段 7，D621） | `host.evidence`：列出这里留的原件、把它们装成一卷、由这台电脑签名、导出单件的证明；装插件时告诉用户“给这里签过名的原件做证明：装卷、由这台电脑签名、导出证明” | `evidence` |
| `"letters": true`（阶段 6，D574）；或 `{ "file": true, "receive": true }`（阶段 6.5，D696、D708） | `file`（写 `true` 就是它）：`host.letters.file` 把从别的系统取来的东西（或用户手里的文件）登记进收文簿；装插件时告诉用户“可以把外来单据登记进收文簿”。`receive`：`host.letters.receive` 把经订阅取来的征集（发行处里“谁都可以收”的来件）交给内核收下；装插件时告诉用户“可以把订阅的发行处里的征集放进收文簿”。两项都可以读陌生人的待确认、按用户的操作收下、不收、屏蔽（`letters.pending/accept/decline/block`） | `letters`、`letters.receive` |
| 类型的 `wakes: true`（阶段 6，D578） | 这种资源用 `host.wake.*` 定闹钟，到点运行 | `wakes:<插件>:<类型>` |
| `"packages": { "import": true, "publishAny": true, "listing": true }`（阶段 3） | `import`：`host.packages.requestImport` 请用户导入资源包；`publishAny`：发布任何资源（不只是自己的类型），只在用户点了的地方；`listing`：`host.listing.write` 用用户的身份签发行清单，只在用户点了的地方。只认这三个键 | `packages.import`、`packages.publishAny`、`packages.listing` |
| `uses: [...]`（顶层） | 调用这些接口 | `uses:<接口>` |
| 动作 `kinds` 里写别的插件的 kind | 读那种资源、给它加动作（需对方 `exports`） | `resources:<全名>` |
| kind 借用别的插件的页面 | 那个插件的代码能读这种资源 | `pages:<全名>` |

读写**自己的** kind 的资源不需要声明。读别的插件的 kind 需要对方 `exports` 且自己 `depends`。插件自己的数据文件夹 `plugin-data/<id>/`（相对路径）不需要 `files` 权限。

### 7.2 方法参考

所有方法都返回 Promise。失败时抛出 `Error`，带 `code`（`conflict`、`denied`、`invalid`、`notFound`、`invalidParams`、`unknownMethod`、`pluginError` …）和 `params`（如 `params.reason`）。“仅运行中”= 只能在动作的执行里调用，其他地方被拒 `denied/notInRun`。

不同设备上的 OneDesk 带的部分不一样（阶段 4，D535）：手机和服务器上可能没有 `files`、`process`、`network`、`packages`、`letters`、`listing`、`transfer`、`code`、`tools`、`plugins` 这几类宿主接口里的某些，调用时抛 `unsupported`。要在多种设备上用的插件，遇到 `unsupported` 就告诉用户“这台设备上不能做”，别当成出错。

**device**（D650）

`device()` → `{ id, name }`：这一份库是哪一份、这台电脑叫什么。`id` 是本库号（每份库不同，同步不过去；同一份库重开不变；从备份恢复或换了库时会变），`name` 是“我的设备”里这台电脑的名字（还没领身份时 `null`，插件自己写“这台电脑”）。凡是“一处一份”的事用它，例如账簿的单据簿每台电脑一本（D652）。纯计算里也能读；能读资源（`requires.resources`）的插件就能用，不另要权限；不给指纹或别的身份资料。

**resources**（自己的 kind 无需权限）

| 方法 | 参数 → 返回 | 说明 |
|---|---|---|
| `get(id)` | → 资源或 `null` | 别的插件的资源：对方导出可读时返回（无密钥字段），否则 `denied/foreignKind` |
| `list({ kind?, parent? })` | → 资源数组 | 不给 `kind` = 自己所有 kind；`parent: null` = 顶层 |
| `create({ kind, name?, description?, tags?, body?, parent? })` | → 新资源 | `kind` 必须是自己的，或者 `core:group`（分组，书里的章；阶段 6，D586）：只能建在**自己类型的资源下面**（`parent` 是自己类型的资源，或往上第一个不是分组的祖先是自己类型的分组），别处（没给 `parent` 也一样）`denied/foreignKind`；删自己的资源时里面的分组跟着进回收站；`body` 不给则用 `defaults`，`name` 不给则用 `newName` |
| `update(id, changes, basis?)` | → `{ rev }` | `changes` 是 bind 路径 → 值（`{ "body.text": "…", "name": "…" }`）；给 `basis`（rev）时有冲突抛 `conflict`；受保护字段不能写 |
| `upsertByKey(kind, items, { othersMissing? })` | → 报告 | 按外部键批量新建/更新，`items` 每项只能有 `key`、`name`、`description`、`body`、`parent`；≤ 5000 项；键 1–1024 字、不重复（`badKey`/`duplicateKey`）；`othersMissing: true` 把没出现的标为“来源已不在” |
| `move(id, { parent? } \| { before })` | → `null` | |
| `remove(id)` | → `null` | 进回收站 |
| `search(opts)` | → 结果 | 需 `requires.resources`；`{ query, kinds?, limit? }` 按相关度返回 `[{ id, kind, name, snippet, score }]`；或基本搜索 `{ text, kinds, tags, … }` |
| `tree(id, { offset?, limit? })` | → `{ nodes: [{ id, name, kind, icon, depth, parent, rev }], next }` | D487：需 `requires.resources`；按树的顺序（先父后子）列出 `id` 下面的全部节点，`depth` 从 1 开始；每次最多 2000 个，`next` 接着读；不含正文 |
| `embed(id, { section?, args?, params?, inline?, within? })` | → 和外壳的 `resource.embed` 一样（`view`、`name`、`refs`…；行内调用是 `text`、`error`；参数写错是 `badParams`） | D487：需 `requires.contents`；按调用所在标签页的环境；`params` 是引用里 `\|` 后面的原文；`within`（D487 §23）：这个引用写在哪个资源里——有签章的资源给的是签章时的样子 |
| `stamp(id, { label, signer })` / `unstamp(id, { reason })` | → `{ stamps }` | D487 §23（K6）：只对自己的类型；页面事件、命令或运行里（不能在事件处理函数、纯计算、AI 里）。第一个签章落下时资源变成只读（改、恢复、删除都是 `denied/stamped`，可以移动），它的嵌入和带参数引用取快照；`unstamp` 撤下全部签章，理由必填（`invalid/noReason`）。签章的名称、签名人只存不解释；`ctx.resource.stamps`、`stampLog` 能读到。这台电脑有身份时内核自动给签章签名（D487 §33，K18；阶段 2 起由这台电脑的设备钥匙签，D512），`stamps[]` 多了 `verified`（`valid`、`invalid`、`unsigned`）和 `signedBy`（`{ name, fingerprint, known, deviceName?, via?, mark? }`：`fingerprint` 是签名人的根指纹；`deviceName` 是签名的电脑；以单位名义签时 `name` 是单位、`via` 是经办人；`mark` 为 `revokedLater` 表示那台电脑后来作废了，`direct` 表示阶段 2 之前由根钥匙直接签的）。没有身份时宿主接口给 `invalid/noIdentity`；有阶段 2 之前的身份还没升级时给 `invalid/notUpgraded`。参考 `org.onedesk.document` |
| `refs(id)` | → `[{ text, target: { id, name, kind } \| null, section, embed }]` | D487 §15：需 `requires.resources`；这个资源正文里每个 `[[…]]`、`![[…]]` 现在指向谁（`text` 是写下的样子；读者看到的是目标现在的名字） |
| `snapshot(root, { offset?, limit? })` | → `{ rows, total, next, left }` | 阶段 6（D583）：需 `requires.snapshot`；只在运行里（不在纯计算、事件处理函数、AI 的运行里：`denied/notInRun`）；只读。`root` 必须是**正在运行的资源**的某个 `type: "ref"` 字段里存着的那个资源（用户在页面上选的；否则 `denied/notChosen`），不能是只读副本（`denied/readOnlyCopy`）。`rows` 是 `root` 和它下面整棵子树按树的顺序的第 `offset` 起 `limit` 行（默认 200，最多 500；超了 `invalidParams`），每行是公开规范 §9.3 一个资源的写法；`total` 是一共几行（超过 20 000 行 `invalid/tooLarge`）；`next` 是下一批的 `offset`，读完了是 `null`。**一律不带**：保留字段（`withheld`）、和运行标着“不留”的值（D563）相同或互相包含的字段（`name`、`description` 也查）、别人发来的只读副本的行；`left` 逐条说明这一批里没带的 `{ id, field?, name?, reason }`（`withheld`、`notKept`、`copy`）。参考 git 插件的“可读的镜像”（`mirror.js`） |
| `kinds()` | → `[{ kind, label, icon }]` | 需 `requires.resources`；资源树里能有的所有类型（已启用的插件，`kind` 是全名，`label` 是 Label），供“按类型”的条件让用户勾选，不要让用户手写类型全名（D477） |

插件拿到的资源还带 `externalKey` 和 `missing`。

**`host.letters`**（D487 §35，K19；要 `requires.resources`）：
- `write(root, { pages, to, subject, comment, due, tasks, rootKind, route })` → `{ path, letter }`：把自己类型的 `root` 和附上的 `pages`（各带它下面的子树）写成签了名的来件（`.odletter`）。`route` 是寄到哪：`{ file: 路径 }` 写到授权的文件夹（要 `requires.files`；旧写法 `path` 也行），`{ post: 信箱编号 }` 放进那个信箱（阶段 6，D572；要写了收件人，否则 `invalid/noRecipient`；这时 `path` 是 `post:<信箱编号>`）。收件人 `to` 是联系人的编号或指纹（空 = 谁都可以收）；`root` 若是收到的来件，则 `{ reply: { pages: [{ page, task, data, summary }], response }, route }` 写回件。只在用户的操作里；工作区没有身份时 `invalid/noIdentity`。写明收件人的来件和所有回件加密给对方和自己的设备（阶段 6，D571）；这里没有对方的身份卡时 `invalid/noCard`（`params.name` 是谁）。
- `info(id)` → 一份来件或发件（按它的资源或它下面的任何资源找）：方向、对方（签名者）、收件人、事由、附言、期限、要做的事、页的对照；发件还有收到的回件。
- `write` 的选项（阶段 6 §7，D573）：`kept: [{ page, facts, text }]` 要留存的页是什么（`page` 是附的一页，`text` ≤ 64 KB；`onedesk.letter/1` 的 `keep` 给出）、`receipt: true` 要回执；附页的签章内核自己带上，插件不用传。事件处理函数里只能写**回执**：`{ reply: { pages: [], response: { received: true } }, route: { post } }`（只经信箱）和传阅的下一步（见下面 `chain`），别的都是 `denied/notInRun`。
- 可读件（阶段 6，D594、D595）：`route: { readable: true, file: 路径 }` 把这封**给任何人的**来件（`to` 为空；有收件人或是回件时 `invalid/notReadable`）签好，请发起这次运行的窗口把信里的内容（事由、签名人、每一页 `kept` 的要素和能读的样子、核对号）排成 PDF，把来件嵌进去、按公开规范 §25.4 自查，写到 `file`（应当以 `.pdf` 结尾）；返回 `{ path, letter, code }`，`code` 是核对号。只在用户从窗口发起的运行里（命令、事件处理里 `denied/notInRun`；没有窗口 `denied/noWindow`；网页版做不了 PDF，`denied/notHere`）。不能和 `post` 一起写（`invalidParams`）。旧版 OneDesk 不认 `readable`、返回里没有 `code`：插件应当据此提示先更新。`letter.inspect`、`letter.receive`、收文簿收下文件都认可读件（`.pdf`），取出里面的来件照常处理。
- `write` 的选项 `chain: { order: [联系人编号或指纹] }`（阶段 6 §11，D581）：**传阅**，这份发件依次寄给 `order` 里的人（2 到 50 个，不重复），每次 `to` 只能是其中一个；排在他前面的每一位都得已经回过（带签名的回件，否则 `invalid/chainNotAnswered`）。每一步寄的都是同一份来件（同一个编号），包里多 `letter.chain`（公开规范 §13.10），前面每一位的回件原样带着。发件记下整个顺序和已经寄给了谁，所以顺序里每个人的回件都收得下。`letter.replied` 的事件处理函数里也能写传阅的下一步，但只能经信箱、顺序和第一次寄出时一样、寄给还没寄过的人、附页一样（附页下面可以多出东西，比如别人回件后挂上的审签记录，但不能多出别处的资源），否则 `denied/notInRun`。
- `info(id)` 对传阅多给 `chain`：发件是 `{ order, sent }`（指纹）；来件是 `{ of, step, ofTotal, before: [{ who, name, at, verified, response, from?, pages: [{ page, task, summary }] }] }`，`before` 每一项内核收下时已核对：签名有效、是对这份来件的回件、签名的人就是 `who`、带着的 `response` 和签过名的那份一字不差（`verified`）；`response`、`pages` 取自签过名的那份。
- `place(page, parent)` → `{ name }`：把自己类型的来件附的一页挪到 `parent` 下面（归档，阶段 6 §7.4，D573），返回 `parent` 的名字（它多半是别的插件的，比如书，收发文插件读不到，靠这个说“归到了哪里”）；挪了仍是只读副本、仍属那份来件。不是来件附的页 `invalid/notALetterPage`；别的插件的来件 `denied/foreignKind`。事件处理函数里也能用（按规则自动归档）。
- `info(id)` 多给（阶段 6）：`kept`、`receipt`、`stamps: [{ page, parent, stamps: [{ label, signer, at, verified, signedBy }] }]`（附页上开具方的章，按寄出处的编号验）。附页挪走以后用它也找得到那份来件。`pages` 的每一项带 `name`（页的名字：附页多半是别的插件的类型，收发文插件读不到，归档后也不在来件下面了）。
- `file({ subject, source: { system, ref?, fetchedAt? }, pages: [{ name, body?, files?: [{ path } | { blob }, name?] }], register? })` → `{ letter, refreshed }`（阶段 6 §8.3，D574；要 `requires.letters`，只在运行里，不在纯计算、事件里：`denied/notInRun`）：在收文簿下面建一份**登记**——没有签名的来件，信是读者自己的资源，下面的页是副本（只读）。收文簿是 `register`（一种 `letters: true` 的资源）或最早建的那个（没有 `invalid/noInbox`）；登记和页的类型是收文簿那个插件的 `filed` 类型（没有 `invalid/noFiling`）。`files` 里的文件（`path` 是自己数据文件夹里的相对路径或授权文件夹里的绝对路径，`blob` 是已存的文件号）存好后放进页类型里收文件的附件字段。`source.by` 由内核写成调用的插件；同一个插件、同一个 `system`、同一个 `ref` 再登记一次是**刷新**：页换成新的内容（多出来的删掉），旧的在历史里，`refreshed: true`，不再发 `letter.received`。运行显示为“不留”的值（D563）——任何一段 6 个字以上的文字和不留的结果里的文字相同或互相包含——写不进来（`denied/notKept`），“不留”的文件也一样。新登记给收文簿的插件发 `letter.received`（多 `filed: true`）。`info` 对登记多给 `source`、`filed: true`，`from` 是空。
- `mailboxes()` → 这个工作区用上了的信箱：`[{ id, name }]`（阶段 6，D572）。寄的时候给用户选“经由”哪个。
- `me()` → 这个工作区的身份：`{ name, orgs }`，还没领身份时 `null`（阶段 6，D591）。`orgs`（阶段 6.5，D713）是这个人现在持有成员证的单位 `[{ root, name }]`（身份卡上本来就有），按单位匹配征集时用。页上“签名人”没填、环境里也没有时，用它当缺省签名人（章和来件本来就是用这个身份签的）。纯计算里也能读。只给名字和单位：不给指纹、设备名、恢复信息或别的身份资料；能读资源（`requires.resources`）的插件就能用，不另要权限。
- `contacts()` → 通讯录：`[{ id, name, fingerprint, checked, canEncrypt, blocked }]`；`canEncrypt`：这里有他的身份卡，能给他寄加密的来件（D571）；`blocked`：屏蔽了（阶段 6.5，D709）。
- 类型的清单字段 `letters: true`：这种资源收信（收下的来件放在它下面）。`letters: "own"`（阶段 7，D632）：只收根资源是**本插件的类型**的来件（例如存证簿收同事寄来的见证请求），这种来件只放进它那里，不进收文簿；普通来件和 `letters.file` 的登记照旧只找 `letters: true` 的。
- 事件：`letter.received` `{ letter, parent }`（给收信那种类型的插件）、`letter.replied` `{ letter, from, response }`（给发件那种类型的插件）、`letter.reply` `{ letter, page, task, data, summary, from }`（给那一页的插件：回件里交回给它的东西）。阶段 6.5 起 `letter.replied`、`letter.reply` 多一个 `original`：这份回件留下的原件的摘要（7-0 §6，D704），结果簿用它链到原件。
- **征集**（阶段 6.5 §6，D695、D708）：`write` 的选项 `call: { for: { text, tags, places, orgs, facts: [{ key, any }] }, who: { kind: "anyone" | "contacts" | "org" | "list", org?, list? }, answer: { signed, anonymous: "no" | "open" | "ballot" }, due?, returnTo? }`。内核照公开规范 §13.2 查：`callTooLarge`、`callWho`、`callList`、`callAnonymous`、`callNoAnswer`、`callBallotKey`，和传阅一起用 `callWithChain`。`list` 写联系人编号或指纹（寄出时都换成指纹），`due` 不写就用来件的；`anonymous: "ballot"`（每人一份）时内核生成这份征集的钥匙，私钥放钥匙保管处、随自己的同步走，同一份再寄用同一把。`info` 多 `call`（不带钥匙）、经订阅收的多 `via: { plugin, publisher }`。
- `receive({ path, publisher, register? })` → `{ resource }`（阶段 6.5 §7.5，D696；要 `requires.letters.receive`，只在运行或自己的闹钟里，不在纯计算、事件里：`denied/notInRun`）：经订阅取来的一份征集交给内核收下，放进 `register`（一种 `letters: true` 的资源）或最早建的收文簿。只收签了名、没封信封、不写收件人、带征集说明、签名人就是 `publisher`（订阅时确认过的发行者）的来件：否则 `notACall`、`otherPublisher`、`badSignature`；收过的 `alreadyReceived`；签名人被屏蔽 `blocked`。
- **陌生人和屏蔽**（阶段 6.5 §8，D699、D700、D709）：`pending()` → `[{ id, mailbox, from: { name, fingerprint, org?, code }, subject, tasks, at }]`，信箱里通讯录以外的人寄来、等用户看的来件（只读了外面一层；`code` 是指纹的核对码）。`accept(id)` → `{ resource }` 收下（先把他放进通讯录，标未核对）；`decline(id)` 不收（只删这一份）；`block(fingerprint, on)` 屏蔽或取消（待确认里的陌生人也行）。这三个只在用户点了的地方（`denied/notInteractive`），要 `requires.letters`。屏蔽了的人，经任何一条路来的都不收（`invalid/blocked`），信箱里的照样取走、不提醒。
- **匿名的回件**（阶段 6.5 §9，D702、D710）：写回件时多 `anonymous: true`（缺省晚一点投：随机 1 到 24 小时，不晚于截止那天结束）或 `anonymous: { when: "now" }`（下一轮就投）。内核用一次性的钥匙签名、只封给发出者、信箱里叫 `anon-<随机>`；插件不用管怎么做。征集不收匿名的 `invalid/anonymousNotAllowed`；征集只收匿名的、写了署名的 `invalid/signedNotAllowed`。收到的一方 `letter.replied`、`letter.reply` 的 `from` 和 `info` 里回件的 `from` 是 `{ anonymous: true }`，每人一份的再带 `ballot`（表的记号前 4 位）。
- **每人一份**（阶段 6.5 §9.3，D703、D711）：征集是 `anonymous: "ballot"` 时，回件（署名的、匿名的都一样）要带一张表。插件照常 `write`；表还没有时内核先寄领表的请求、把这份回件存着，返回 `{ waiting: "ballot" }`，表到了内核自己寄出。只走信箱（`invalid/ballotNeedsMailbox`）。`ballot(来件[, { post: 信箱 }])` → `{ state: "none" | "asked" | "ready" | "refused" | "used", refused?, needed }`：看领到哪一步；带信箱时还没领就去领（用户点“填写”时）。领到或领不到时给那份来件的插件发 `letter.ballot` `{ letter, state: "ready" | "refused" }`。领不到时 `write` 回 `invalid/ballotRefused`（`params.why`：`notInRange`、`alreadyIssued`、`closed`、`badIssue`），用过的 `invalid/ballotUsed`。发出的一方 `info` 多 `ballots: { issued, used }`；发表是内核在收信时自动做的。
- 接口 `onedesk.letter/1`（`org.onedesk.inbox` 用，各角色实现）：`tasks` → `{ tasks: [{ task, label }] }`、`todo`（输入 `{ task }`）→ `{ state: "todo" | "done", summary }`、`reply`（输入 `{ task }`）→ `{ data, summary }`；阶段 6 起 `tasks` 可以给 `keep`（留存：定稿的单据），可选动作 `keep` → `{ facts: { issuer?, number?, date?, amount?, currency?, reverses? }, text }`（都是文字，`text` 是 Markdown，公开规范 §13.5）。阶段 6.5 起可选动作 `call`（输入 `{ to, due, mailbox }`）→ `{ call }`：这一页是征集单时给出征集说明（公开规范 §29.1），寄出时交给 `letters.write` 的 `call`（D712）。
- 接口 `onedesk.screen/1`（阶段 6.5，D712，`org.onedesk.inbox` 实现）：`screen({ call, subject, from, via, register? })` → `{ result: "yes" | "no" | "unsure", why }`，按收文簿选的策略筛一份推送（屏蔽的人是 `no`）。订阅取来以前调它。
- 接口 `onedesk.release/1`（阶段 6.5，D714，`org.onedesk.distribution` 实现）：`listings()` → `{ listings: [{ id, name, folder }] }`，工作区里有文件夹的发行目录；`refresh()`（以发行目录资源为锚点）→ `{ serial, items, skipped }` 或 `{ error }`，重新生成它的发行清单。收发文插件把征集放进发行目录的文件夹后调它（同一次点击）。
- 接口 `onedesk.match/1`（阶段 6.5，D698，`org.onedesk.inbox` 用，策略的页实现）：`match({ call, subject, from: { name, fingerprint, known }, via: { listing?, post? } })` → `{ result: "yes" | "no" | "unsure", why }`，纯计算，`why` 是给人看的一句话。
- 接口 `onedesk.task-source/1`（D564；阶段 6 D578）：`list` → `{ data: { label, tasks: [{ id, title, system?, at?, due?, target? }] } }`；可选的 `due` 是期限（`YYYY-MM-DD` 或毫秒时间戳），待办树显示期限、过期的标出来，日程按它提醒。收发文（要回的来件、有人没回的发件）、流程（停在“等人确认”的运行，步骤的“几小时内要确认”）实现它。
- 接口 `onedesk.compose/1`（收发文插件实现，阶段 6 §7.6）：`compose`（输入 `{ page, name?, task?: "keep", to?: 联系人编号 }`；`name` 是这一页的名字，由调用的插件给，因为别的插件的页收发文插件读不到）→ `{ data: { sent } }`，用这一页新建一份发件。账簿、文书的“发给对方”经 `interfaces.call` 调它，结果给一个打开发件的链接；没装收发文插件时说一句。参考 `org.onedesk.exercise` 的 `letters.js`、`org.onedesk.document` 的 `signoff.js`。

**`host.evidence`**（阶段 7 第 3 步，D621；要 `requires.evidence`，否则 `denied/notRequested`；格式见公开规范 §26）：
- `originals({ since?, what?, unproven? })` → `[{ digest, what, ref, at, size, here, volumes }]`：这里留的原件（§26.1），`what` 是要的种类的数组，`unproven: true` 只要还没进任何一卷的，`volumes` 是它在的卷。
- `volume({ digests, hash?, journal? })` → `{ id, root, count }`：把这些原件装成一卷（排序、去重；`journal: true` 时连同这台设备此刻的账页摘要）。没有身份 `invalid/noIdentity`，空的 `invalid/empty`，不认识的摘要 `notFound/original`，超过 100 000 件 `invalid/tooLarge`。
- `attest(id)` → 这一卷（同 `status({ volume })`）：由这台电脑签 `sig`（事 `attest`）。
- `witness(id, w)` → 同上：添一个别处来的证明人（阶段 7 第 4 步：`sig`、`postmark`、`rfc3161`，写法见公开规范 §27）；对不上 `invalid/badWitness`，认不出的 `kind` `invalid/unknownWitness`。登记处和时间戳服务第一次加进卷时自动记为“认”（用户去掉过的不会加回）。
- `attestFor({ hash?, root })` → `{ kind: "sig", seal }`（阶段 7 第 4 步，D632）：这台电脑替别人签一个树根（事 `attest`，签 §26.4 的文字），什么都不记下；`root` 不是 64 位小写十六进制 `invalidParams`。只在用户的动作或插件自己的闹钟里。参考实现只在用户打开“替别人见证”时调用它。
- `trusted()` → `[{ key, kind, name, source: "self" | "contact" | "added", trusted }]`：认的证明人名单（§27.4）；纯计算、AI 也能读。`trust({ key, kind, name? })`、`distrust({ key, kind })`：认、不再认一个；只在用户的动作里（不在闹钟、事件处理函数、AI 里，`denied/notInRun`）。本人永远认。
- `export(digest, stem)` → `{ original, proofs, tokens, statements }`：把一份原件写成 `<stem>.<扩展名>`、它在每一卷里的单件证明写成 `<stem>.odproof`（多卷时 `-2`、`-3`…），卷里有时间戳服务的小条时另写 `<stem>.tst` 和它盖的声明 `<stem>.statement.txt`，别的工具（如 `openssl ts -verify`）直接能查；`stem` 必须在授权文件夹里；还没进任何一卷 `invalid/noProof`。
- `status(digest)` → `{ volumes, proof }`（`proof` 同签名结果的 `proof`：`{ notAfter, by, layers }` 或 `null`）；`status({ volume })` → `{ id, hash, root, made, by, count, leaves, statement, statementSha256, witnesses: [{ kind, name, at, valid, taken, self, key, revokedLater }] }`（`statement` 是证明人签的文字，`statementSha256` 是它的摘要，时间戳服务要的就是这个；`key` 是证明人的钥匙，§27；`revokedLater`：签名的设备在它给的时间之后作废了，照样算，D644）。
- `volume`、`attest`、`witness`、`export` 只能在用户的动作（页面事件、命令）或插件自己的闹钟里，不在纯计算、事件处理函数、AI 的运行里（`denied/notInRun`）；AI 只能读 `originals`、`status`。参考内置插件“存证簿” `org.onedesk.evidence`。
- 签名结果（`stamps[].signedBy` 以外的 `PluginSigning`，如 `original.check`）多一个可选的 `proof`：这份东西有证明记录时它证明到的时间（§26.5），有它时“后来作废”按 §26.6 处理。

**`host.proposals.pending()`** → `[{ id, title, at, proposer, items }]`（D565）：等着用户审的修改，新的在前（最多 50 份）；`items` 是还没处理的几处。只给这些，不给改了什么。需 `requires.resources`；纯计算里也能用。打开一份用 `resource:<id>`。

**`host.proposals.create({ title, comment?, items })`** → `{ id }`（D487 §29，K16）：提出一份修订提案，交给用户在“待审的修改”里逐项接受或拒绝；不写任何别的资源。`items` 每项是 `{ op: "update", id, rev?, changes }`、`{ op: "create", kind, parent?, before?, name, values? }` 或 `{ op: "delete", id, rev? }`；只能改名字、说明、标签和页面上可编辑的文字字段（不能碰密钥、保留字段，不能改签了章的、只读副本里的）；最多 50 项。需 `requires.resources`；只在用户的操作里（页面事件、命令、运行），不能在事件处理函数、纯计算、AI 的运行里。比如 AI 工作台把一次回答里的多页修改变成一份提案。

**files**（需 `requires.files`，或相对路径 = 自己的 `plugin-data/<id>/`）

| 方法 | 说明 |
|---|---|
| `roots()` | 已授权的文件夹 |
| `list(path, opts?)`、`stat(path, { sha256? })`、`readText(path)`、`find(path, query, opts?)` | 读；`stat` 带 `{ sha256: true }` 时多给文件的 SHA-256（阶段 3：核对发行清单列的文件） |
| `writeText(path, text, { basis?, executable?, conflict? })` | 写；返回 `{ basis, path, skipped }`。`basis` 是文件内容的 SHA-256（64 位小写十六进制，阶段 1 起；以前是“16 位十六进制-长度”）：升级前拿到、升级后才交回的旧写法会被当作“文件变了”拒绝一次（`conflict`），重新读一遍即可。插件只把它当作不透明的文字 |
| `mkdir(path, { recursive? })`、`copy(from, to, opts)`、`move(from, to, opts)`、`trash(path)`、`remove(path)` | 改；事件处理函数里不能用 |
| `open(path)`、`reveal(path)` | 用系统打开/在访达中显示；只限授权文件夹 |
| `writeBlob(blob, path)` | D487：把工作区里存着的一个文件（图片，阶段 6 起也可以是文档）写到授权文件夹 → `{ path }`。文件号必须被本插件自己的资源用到（有 `requires.contents` 时任何资源都可以）；不覆盖已有文件（`conflict/exists`）；`path` 没有扩展名时按图片类型补上（`.png`、`.jpg`、`.gif`、`.webp`）；事件处理函数里不能用 |
| `importBlob(path)` | 阶段 6（D585）：把授权文件夹里的一个文件存进工作区的文件存放处（和用户拖进来的图片同一处）→ `{ blob, type, size, width?, height? }`。**只给编号，不给内容**：能做的只是把编号写进资源的附件字段，或正文里的 `![说明](blob:编号)`。要 `requires.files` 和 `requires.contents`（否则 `denied/notRequested`）；`path` 在授权文件夹外 `denied`；只收内核认得的图片和文档（`invalid/notAnImage`，和附件字段一样），最大 20 MB（`invalid/tooLarge`）；只在运行里（`denied/notInRun`）。同一个文件同一个编号；一天里没被哪个资源用到的照常清掉。参考 `org.onedesk.import.markdown` |
| `addRoot()`、`replaceRoot(path)`、`removeRoot(path)` | 请用户选择/替换文件夹（系统对话框，用户的选择即同意）；结果稍后以插件事件和树刷新到达 |

在网页版的多人主机上（阶段 4.5 §7.3，D557）：`roots()` 只有这个人的“文件”文件夹（不用授权就有）；`addRoot`、`replaceRoot`、`removeRoot` 和用户的“授权文件夹”都被拒绝（`denied/hostPolicy`）；`trash` 放进这个文件夹里的 `.deleted/`。插件不用为此分两种写法：照旧先看 `roots()`。

**network**（需 `requires.network`）

`request({ url, method?, headers?, body?, bodyHex?, binary?, timeoutMs?, stream?, onChunk?, idleTimeoutMs?, maxBytes? })` → `{ status, headers, body, truncated }`。

- 二进制（阶段 7，D629）：`bodyHex` 是十六进制写的请求体（不能和 `body` 同时用；写错 `invalid/badBodyHex`）；`binary: true` 时回答多 `bodyHex`（十六进制），`body` 是空串。带 `bodyHex` 的请求不算 AI 能做的只读 GET。

- 方法：`GET`（默认）、`HEAD`、`POST`、`PUT`、`PATCH`、`DELETE`、`OPTIONS`，以及 WebDAV 的 `PROPFIND`、`MKCOL`（阶段 5，D548）；只认 http/https。
- 不能设置 `host`、`content-length`、`transfer-encoding`、`connection` 请求头（`invalid/forbiddenHeader`）。
- 网址、请求头、请求体里的 `{{secret:名字}}` 由宿主代入；回答里出现的密钥值被替换成 `***`。跳到别的主机时凭据和代入的密钥不会带过去。最多 5 次跳转。
- 时限：默认 30 秒；非运行中最长 60 秒；运行中最长 10 分钟。响应体最多 8 MB。
- 流式（仅运行中）：`stream: true` + `onChunk(text)`，按块交回文字（自己解析 SSE/NDJSON），两块之间默认最长 120 秒无数据即超时（`idleTimeoutMs` ≤ 600 000）；总量默认 8 MB、最多 64 MB（`maxBytes`）。用 `runs.partial({ type: "text", text })` 把已生成的文字推给界面。
- 事件处理函数里不能联网（`notInRun`）。拒绝原因：`notRequested`、`hostNotAllowed`、`blockedByPolicy`、`localAddress`、`secretNotAllowed`、`badUrl`、`badMethod`、`timeout`。

**连外部系统**（阶段 4.5b，D562）：插件从头到尾不碰对方的令牌和用户的口令。

- `captureSession: { name, from, expiresIn?, storage?, logout? }`（`request` 的选项）：回答是 2xx 时，宿主从回答里取出令牌存起来，**插件拿到的回答里那一段已经换成 `***`**，结果多 `session: { name, captured }`。`from`：`json:/指针`、`header:名字`、`cookie:名字`；`expiresIn`：秒数，或同样写法的位置；`logout`：会话结束时宿主替你发的请求（`{ method, url, headers?, body? }`，里面照样写 `{{session:名字}}`）。之后的请求写 `{{session:名字}}`（可加 `|json`、`|url`、`|base64`）；没有或过期了抛 `denied/noSession`（`params.session` 是名字），这时让用户重新登录。`also: { 小名: 位置 }`（D566，最多 4 个，小名是字母数字和 `_-`，≤ 32 字）：同一个回答里还要留的值（例如刷新令牌 `refresh: "json:/refreshToken"`），和令牌一起由宿主保管，插件同样看不到；用 `{{session:名字.小名}}`（`network.hasSession("名字.小名")` 也认），会话结束时一起没有。二次验证换来的新令牌不带某个小名时，原来的值留着。
- 令牌存在哪里由清单 `requires.network.sessionStorage` 定：`memory`（缺省）——只在内存里，工作进程停掉（登出、闲置、作废浏览器）时宿主先替你到对方那里登出（`logout`），再丢掉；`keychain`——存进用户的钥匙串（网页版是他的钥匙文件）。请求里 `storage: "memory"` 可以选得更严，不能更松。都不进数据库、日志、导出、历史。
- `host.ui.ask({ title, message?, fields: [{ name, label, secret?, kind? }] })`（只在窗口里开始的运行中）：在开始运行的那个窗口弹一个框问用户，→ `{ values }`。`secret: true` 的字段**不回给插件**，只在这次运行里能用：请求里写 `{{once:名字}}`（同样可加 `|json` 等）；运行结束就没了。`kind`：`text`、`password`、`code`（一次性验证码）。用户取消抛 `invalid/cancelled`，5 分钟没答 `invalid/timeout`。表单登录这样写：先 `ask` 用户名和口令，再 `request` 登录接口，带 `captureSession`。
- `stepUp: { when: { status, json?, equals? }, ask, request, captureSession }`（`request` 的选项）：对方的回答像 `when` 写的那样（例如 403 且 `/error/code` 是 `MFA_REQUIRED`）时，宿主问用户（`ask`），发 `request`（里面写 `{{once:code}}`），把新令牌存进 `captureSession`，**再把原来的请求发一次**；结果多 `steppedUp: true`。验证失败抛 `denied/stepUpFailed`。
- `idempotent: true`：宿主加 `Idempotency-Key`，这一次操作的所有重发（`Retry-After`、二次验证以后）用同一个。
- `Retry-After`：对方答 429 或 503 并带秒数的 `Retry-After` 时，宿主等一等再发，最多 3 次，不超过时限；只对 `GET`、`HEAD` 和带 `idempotent` 的请求。
- `realAddress: true`：网页版上宿主加 `X-Forwarded-For: 用户浏览器的地址`（主机程序看到的，插件改不了；插件自己写这个头是 `invalid/forbiddenHeader`）。桌面上没有就不加。
- `hasSession(name)` → `true`/`false`（不给值）；`endSession(name)`：发 `logout`、忘掉这个会话（用户点“登出”时用）。
- `oauth({ authorizeUrl, tokenUrl, clientId, scope?, params?, redirectKey?, title?, captureSession })`（只在运行中，只在网页版的主机上，桌面上是 `unsupported`）：跳转登录（OAuth 授权码 + PKCE）。窗口里弹出“打开登录页”，用户在新标签页登录，对方把浏览器送回主机的 `https://主机/oauth/callback/<redirectKey>`（缺省是这个资源的编号；在对方那里登记的就是这个地址），宿主拿授权码换令牌、存进 `captureSession`（缺省 `from: "json:/access_token"`，自己写上）→ `{ ok, status }`。
- 在用户替 AI 跑的运行里不能用会话和一次性的值（`denied/aiRun`）。

**process**（需 `requires.programs`）

在网页版的多人主机上（阶段 4.5 §7.2，D557），主机缺省不让运行程序：`process.*` 和 `transfer.capture` 回 `unsupported`。管理员可以在主机配置里打开（`allowProcess`）。

- `ready(name)` → `{ ready: true }` 或 `{ ready: false, reason }`。任何地方可用。
- `run({ program, args?, env?, cwd?, stdin?, timeoutMs?, lines?, maxLines?, onOutput? })` → `{ code, signal, stdout, stderr, truncated, … }`。参数 ≤ 256 个、总长 ≤ 256 KB；环境变量不得是 `DYLD_*`/`LD_*`；stdin ≤ 8 MB；输出各 ≤ 8 MB；默认时限 60 秒，最长 2 小时；同时最多 4 个。`onOutput(chunk)` 逐块交回输出。等待程序的时间不计入动作的时间预算。

**transfer**（仅运行中）

- `download({ url, to, overwrite?, timeoutMs?, onProgress? })`：网址 → 文件（需 network；`to` 是相对路径 = 自己的数据文件夹，或授权文件夹里的绝对路径，后者需 `files`）。结果 `{ status, headers, bytes, path, sha256 }`（`sha256`：写下的内容的 SHA-256，阶段 3）。
- `upload({ from, url, method?: "POST"\|"PUT"\|"PATCH", … })`：文件 → 网址。
- `capture({ program, args?, to, … })`：把程序输出写进文件（需 programs）。
- 默认时限 10 分钟，最长 2 小时；等待时间不计入动作预算。

**secrets**：没有读取方法（只用占位符）。`get(name)` 仅在声明 `plaintext: true` 时可用，否则 `denied/plaintextUndeclared`。

**settings**：`get(name)` → 字符串（未设置时是 `default`）。只能读自己声明的（`denied/undeclaredSetting`）。

**params**：`get(name)` → `{ found, value, sourceName }`，从当前环境链按名字取值（`sourceName` 是环境的名字；工作区自带的那个环境名字是键 `core:env.default`，D501：放进表单字段的 `envSource` 时外壳会按语言说，自己写进文字时请用插件自己的词）；`config(name)` → 同样形状，从工作区配置取。占位符语法由插件自己定义，核心只按名字取值。

**storage**（插件自己的键值存储，按版本分开）：`get(key)`、`set(key, value)`（JSON 值；`null` = 删除）、`remove(key)`、`keys()`；`readFrom(version, key)` 只能在 `migrate` 里用（读旧版本的值）。键 1–200 字；单个值 ≤ 256 KB；每个版本最多 1000 个键、共 16 MB。

**runs**

| 方法 | 说明 |
|---|---|
| `partial(output)` | 仅运行中：推送部分输出（与最终输出同形） |
| `call(resourceId, { params })` | D487 §25（K14），要 `requires.runs`，仅运行中（AI 的运行不行）：运行那个资源**自己的运行**（它页面上第一个“运行”按钮），就像用户在它的页面上点了“运行”——输入是它保存的值，页面参数按标签页的环境取，`params` 里给的优先 → `{ status: "ok" \| "failed", output, data?, error?, ms, truncated? }`。等待的时间不算调用方的时间；调用方被停止，被运行的一方一起停；不能运行自己正在跑的资源，嵌套最多 4 层（`denied/loop`）；没有运行的资源 `invalid/notRunnable`；审计 `run.call`。运行动作的结果里的 `data`（D441）原样交回：HTTP、SQL、命令、脚本插件给出可供后续步骤取用的值（各语言的值名都有）。参考 `org.onedesk.runbook` |
| `read(runId)` | 仅结果区动作里、只能读被点的那次运行 → `{ output, meta }` |
| `saveArtifact(runId, { name, kind, data })` | 在运行旁保存东西（≤ 1 MB，密钥被替换）；只在结果区动作里，或页面事件里给已有自己附件的运行 |
| `listArtifacts(runId)`、`getArtifact(id)`、`deleteArtifact(id)` | 只看得到自己的 |

**actions**：`call("<插件 id>:<动作>", input, { resource? })` → 对方动作的返回值（含 `data`）。仅运行中；对方必须在自己的 `depends` 范围内且 `exports.actions` 里有它（否则 `denied/notExported`）；对方动作绑定 kind 时必须给该 kind 的资源（`wrongKind`）；调用深度 ≤ 4 且不得成环（`callDepth`）。对方失败时抛 `pluginError`，`params.reason = "calleeFailed"`，`message`/`detail` 是对方错误文字的第一行（密钥已替换）。

**interfaces**（需在 `uses` 里，否则 `denied/notUsed`）

| 方法 | 说明 |
|---|---|
| `list(接口)` | → `[{ plugin, kind, label }]`，已启用的实现者 |
| `resources(接口)` | → 实现者锚点资源 `[{ id, name, kind, fields }]`（不含密钥）；纯计算里也能用（D564） |
| `call(接口, 动作, input, { resource?, plugin? })` | 接口有锚点 kind 时给资源 id（按资源的类型找实现者，`kind` 和 `kinds` 都算）；`plugin`（D487）直接指定实现者。没有实现者 `invalid/noImplementation`；资源不是该接口的 `invalid/wrongInterface`。**不在运行中**（页面、嵌入、`place` 里，D487）也能调用：对方以纯计算方式执行（只能读，写被拒 `pureCall`），5 秒内返回，结果是 `{ data }`。画页面、展开树时发起的这种调用（和它往下的调用）还可以用 `network.request`、`network.hasSession`，30 秒内返回（D564）。用户在页面上点按钮、操作或表格的行按钮（页面事件 `onEvent`）时直接调的那一个实现者，还可以写它自己的存储（`storage.set`、`storage.remove`），比如记下对方的回答；别的仍不能写，它再往下调的仍是纯计算；打开、画页面时不行（D795）。调用回到调用链上已有的插件时（例如连接问正在等它的连接器“怎么登录”），那一次按纯计算执行，运行中也一样；深度最多 4 层（`denied/callDepth`）。 |

**events**：`on(name, handler)`，只在 `activate` 里注册（§5.8）。

**plugins**（需 `requires.plugins.install`）：`list()`；`requestInstall({ folder, source? })` 只在页面事件或运行中（`notInteractive`），文件夹必须在本插件可读的范围内；阶段 1（D-5）：代为请求安装的包**必须签名**（没签名的由用户在确认框里看到拒绝原因 `unsignedRequest`；阶段 3：随应用安装的插件请求**用户授权的文件夹里**的包可以没签名，下载到自己数据文件夹里的必须签名），签名规则同安装（下面 §9）；被拒后 30 秒内再请求 `conflict/cooldown`；`source`（≤ 200 字）是文件从哪里来，原样显示在确认对话框上（如“程序书《单位换算》”，D487 §37）。

**plugins.check / plugins.build**（D487 §37，K20）：`check(files)`（不需要权限，只计算）——`files` 是 `{ 路径: 文字 }`（最多 200 个、共 4 MB；路径相对、只用字母数字和 `. _ -`）→ `{ ok, id?, version?, problems: [{ file, field, code }] }`：清单用安装时同一套检查（原因码相同，如 `badVersion`），再查 `main` 在不在（`mainMissing`）、语言文件是不是“键 → 文字”（`localeMissing`、`badLocale`）、键齐不齐（`missingKey`），还有 `noManifest`、`badJson`、`badPath`、`tooLarge`。`build(files, { path })`（要 `requires.files`，写到授权的文件夹；不能在事件处理函数里）→ `{ path, id, version, bytes }`：检查通过（否则 `invalid/badPlugin`）后写出 `.odplugin`（条目排序、没有时间，同样的文件得到同样的字节），用工作区身份签名，包里多一个 `signature.json`（写法见书的规范 §15.4）；没有身份 `invalid/noIdentity`；审计 `plugin.build`。参考 `org.onedesk.program`。

**code**（需 `requires.code`）：`run({ files, entry, call, input })`——新开一个一次性的沙箱（和插件同一个引擎、同样的语言内置对象，**没有** `host`、`console`、定时器、`fetch`），只装 `files`（只能是 `.js`，最多 200 个、共 4 MB），文件之间 `import "./路径"`（从根算起）；调用 `entry` 导出的 `call` 函数（可以是 async），参数是 `input`（JSON）→ `{ ok: true, value }`（返回值按 JSON）或 `{ ok: false, error: { message, file?, line? } }`；内存 32 MB、10 秒，超了中断。可以在 AI 的运行和纯计算里用。程序书的测试就是这样跑的（D487 §37，K21）。

**ui**

| 方法 | 说明 |
|---|---|
| `open(target, { params? })` | 打开目标（`invalid/badTarget`）；`params`（D565）是打开的页面一开始的页面参数（名字 → 字符串，最多 50 个，每个 ≤ 1000 字），例如把一行的值填进表单 |
| `notify(message, tone?, { system?, target? })` | 提示，`message` 是 `Label`。阶段 6（D578）：`system: true` 只在到点的运行里（`ctx.scheduled`，否则 `denied/notScheduled`），外壳另发系统通知（桌面版是 macOS 通知；网页版是浏览器通知，没授权就只在页面里）；`target` 是点“打开”时打开的目标（`invalid/badTarget`） |
| `copy(text)` | 复制到剪贴板 |
| `openExternal(url)` | 用系统打开 http/https/mailto（≤ 2048 字）；只在运行中或页面事件里（`notInteractive`），每次调用最多 5 次（`tooMany`） |
| `ask({ title, message?, fields })` | 阶段 4.5b：在开始运行的窗口问用户几个值，见上面“连外部系统”；`secret` 的字段不回给插件 |

**packages**（D487 §21，K9；要 `requires.files`，只能在运行里，根必须是本插件的类型）：`publish(root, { edition, printing, variant, exclude?, reveal?, path })` 把 `root` 和下面的整棵子树（加上用到的图片）存成第 `edition` 版的存档（每版只存一次，再存是 `conflict/exists`），再印成一个资源包文件（`.odpack`）写到授权文件夹的 `path` → `{ path, resources }`；`reprint(root, 同样的选项)` 从那一版的存档印（没存过是 `notFound/edition`）。`variant` 是 `teacher`（整棵）或 `student`（不带 `exclude` 里的资源和它们下面的；保留字段按类型的 `seal` 处理，`reveal: { 资源: [字段] }` 的原样带上）。用户用“导入资源包”导入，得到只读副本（`Resource.copy` 说明来源和版次；改、往里加、删一部分、拖出都是 `denied/readOnlyCopy`）。参考 `org.onedesk.book` 的 `colophon.js`。
- **阶段 3（D520、D521）**：`publish/reprint` 的选项多 `starter?: boolean`（发成样本，书-24：读者得到自己的、能改的一份，编号全部重新分配）和 `changed?: string`（这一版改了什么，书-23，≤ 4000 字，导入确认框里显示）；结果多 `requires`（这个包需要的插件：类型所属的插件、版本、出版者的根，书-18，内核自己算）。正文里 `[[名字]]` 发布时连到的编号随包带上，导入后连到同一个资源。`changes(root, { since })` → `[{ id, name, kind, change: "added"|"removed"|"changed" }]`：这棵子树现在和第 `since` 版存档相比（勘误表用它）。`requestImport({ path, source? })`（要 `requires.packages.import`，只在页面事件或运行里）：请用户导入一个资源包文件（在授权文件夹或自己的数据文件夹里），用户看到的是平常的导入确认框；结果 `{ outcome: "imported", root }`、`declined`、`expired`、`failed`，被拒后 30 秒内再请求 `conflict/cooldown`，同一时间一个（`conflict/pendingRequest`）。有 `requires.packages.publishAny` 的插件可以发布**任何**资源（不只是自己的类型），但只能在用户点了的页面事件或页面上的运行里（`notInteractive`）。参考 `org.onedesk.distribution` 的 `listing.js`。

**listing**（阶段 3，D519、D520；发行清单 `releases.json`）：`write({ folder, title, description?, as?, withdrawn?, serial?, app? })`（要 `requires.packages.listing`，只在用户点了的页面事件或运行里；阶段 6.5 起（D714）也可以是用户的点击经另一个插件的 `interfaces.call` 调到这里，同一次运行里，不是 AI、事件、定时运行）——内核看授权文件夹 `folder` 里的资源包和插件包，只列签名人是 `as`（空：用户本人；或用户能代表的单位的根指纹）的那些，用本机签名写 `folder/releases.json` → `{ path, serial, items, skipped: [{ file, reason }] }`（`reason`：`unsigned`、`otherSigner`、`badPackage`、`badSignature`、`withdrawn`、`badName`）；`serial` 只增不减；`withdrawn: [{ file, reason, at }]` 列出撤回的，它们不再列在清单里；`app: { version, platform, minOS, page? }` 写一个 OneDesk 新版本的项目。`read({ path, root? })`——验一个已经在本机的清单（签名不对、格式太新都抛错）→ `{ list, signer, relation }`，`relation` 是签名人和 `root`（读者确认过的出版者）的关系：`same`、`rotated`（有换钥声明）、`other`。阶段 7-0 第 5 步（D660）：文件夹里有同一名义签的算法现状表 `algorithms.json` 时，`write` 把它列成一项 `{ type: "algorithms", file, bytes, sha256 }`；`read` 可以多给 `algorithms`（插件取到本机的那个表文件的路径），大小和 SHA-256 与清单列的一样时交给内核，结果多 `algorithms`：`taken`（生效了）、`waiting`（放宽了什么，等用户在“签名方式”页接受）、`stale`（不比已有的新）、`mismatch`、`notOfficial`（不是官方出版者签的，不算数）。阶段 6.5（D697、D708）：文件夹里的来件（`.odletter`）也列：只列签名人是这个发行处、不写收件人、带合规征集说明的（征集），写成 `{ type: "letter", file, bytes, sha256, id, subject, due, publishedAt, call }`（`call` 里不带钥匙）；不合的在 `skipped` 里，`reason` 多 `notACall`、`badCall`。旧版读清单时跳过这一项。`official()` → `{ url, root, appVersion }`：官方发行处的地址、官方出版者、当前 OneDesk 的版本（没有官方发行处时 `url` 为 `null`）。`identities()` → 可以签清单的名义：用户本人和他能代表发布的单位。参考 `org.onedesk.distribution`。

**sealed**（D487 §21，K10；只对本插件类型的资源）：`check(resource, field, writing)` → `true`/`false`，没有指纹时 `null`；`open(resource, field)` → 钥匙串里的原文，没有时 `null`。页面、嵌入里也能用（只读）。

**units**（阶段 7，D722，附件甲 §2.3；只对本插件的类型做根、或者里面有本插件类型的单元，否则 `denied/foreignKind`）：
- `members.get(unit)` → 当前一版成员表 `{ v, after, custodian, keeper, writer, rows, cutoffs, remark, hash, keeperHere }`；一个人的书是 `null`。纯计算里也能读。
- `members.plan(unit, { rows, writer?, custodian?, keeper?, remark? })` → `{ v, added, removed, narrowed, rotate, cutoffs }`：生效前预览（多了谁、少了谁、谁收窄了、要不要换书钥）。
- `members.set(unit, { rows, writer?, custodian?, keeper?, remark? })` → `{ v, added, removed, narrowed, rotate, cutoffs }`：写新一版。只在**保管设备**上（否则 `denied/notKeeper`）、只由保管人（`denied/notCustodian`）、只在用户的操作里（页面事件、命令、运行；事件处理函数、纯计算里 `denied/notInRun`，AI 里 `denied/aiReadOnly`）。`rows` 每行 `{ who: { person } | { org, title }, kinds: { <类型或 "*">: [<修改>] } }`，修改是 `create`、`edit`、`move`、`delete`、`stamp`、`propose`、`submit`、`act:<名字>`，别的是 `denied/badChange`。`writer` 填一台设备的编号就是正本制（只有它写），`null` 是对等。保管人永远全权，不用写在表里。`custodian` 可以是 `{ org, title? }`：这时“生效”的人要持有这个单位能经管书（`books`）的成员证。可选 `cutMembers: [<成员证编号>]`：截断用这些成员证签的本库号（保管设备在成员证作废后自己会写，D849）。
- `status(unit)` → `{ box, label, joinedAt, leftAt, sent, lastRound, keeperHere, submits, master, masterHere }`：本机和这本书的共用箱的关系；没共用过是 `null`。`master`：这本书有正本（成员表写了正本在哪台），`masterHere`：正本就在本机（D845；账簿的单据簿只在这里开号）。纯计算里也能读。
- `places()` → `[{ id, name, kind }]`：本机能做共用箱的存放位置（实现 `onedesk.store/1` 的插件的**所有**类型的资源，同步箱那种类型也算，D843）。
- `attach(unit, place)`（D766）→ `{ unit, round }`：保管人第一次“生效”以后，把书放进 `place` 这个存放位置做共用箱，马上对一次账。只在保管设备上（`denied/notKeeper`）、只在用户的操作里。
- `join(信里的页, { place, parent? })` → 加入那封邀请信请的书；`place` 是本机指向同一个共用箱的存放位置。只在用户的操作里；信不是本插件的 `denied/foreignKind`，不是邀请 `invalid/notInvite`。
- `leave(unit)` → 退出共用：书从本机拿掉（原件照留）。保管设备不能退（`invalid/keeperCannotLeave`）。只在用户的操作里。
- `now(unit)` → 和这本书的共用箱马上对一轮。只在用户的操作里。`attach`、`join`、`leave`、`now` 和后台的对账一次只做一轮（D767）。

**wake**（阶段 6，D578，补-28；只对**自己这个资源**，它的类型要 `wakes: true`，否则 `denied/notWakes`）：
- `get()` → `{ at, device, here, now }`：闹钟在什么时候（毫秒，没有是 `null`）、在哪台设备响、是不是本机；`now` 是内核的钟（测试里可以拨），按它算“今天”。页面、纯计算里也能用。
- `set(at | null, { device? })` → `{ at, device, here }`：定下一次（或取消）。`device` 是 `"here"`（本机）或设备编号，缺省是原来那台（没有时本机）。只在用户对这个资源的操作里：它的运行、它的页面事件，以及**保存之后内核调的那一次 `wake`**（输入 `{ saved: true, now }`，纯计算，只能定闹钟）；其他地方（事件处理函数、纯计算、AI 的调用）`denied/notInteractive`。顺着位置找不到环境时 `invalid/noEnv`（到点运行要一个环境）。审计记 `wake.set` / `wake.clear`。
- 到点：闹钟是同步的（几台都知道），只有 `device` 那一台响。响之前先取消，再以来源 `scheduled` 运行动作 `wake`，输入 `{ at, now, missed }`；晚了 5 分钟以上 `missed: true`（审计 `wake.missed`），由插件决定补不补。下一次由 `wake` 自己 `set`。

**util**：`sleep(ms)`（≤ 10 000；沙箱里没有计时器，等待用它）；`collate(texts, locale)`（D487 §15）→ 按这种语言排序后的下标数组（中文按拼音，日文按读音，其他按各自的字母顺序），最多 20 000 条，同样的保持原来的顺序。`verify(key, text, signature)`（D770）→ `"valid"`、`"bad"`、`"tooNew"`（本程序不认识那种算法）或 `"retired"`（验得过，但这台电脑生效的算法现状表已让那种锁退役；当作签名不对处理）：这把公钥签过这段文字没有。写法同格式库：第一代十六进制，以后的算法 `<名字>:<base64url>`（书的规范 §1.3、§28.1）；文字最多 64 KiB。不要权限，事件、AI 里也能用；它不认人，钥匙是谁的由插件自己定（比如邮戳插件验登记处的日志头）。

### 7.3 密钥的正确用法

1. kind 里声明一个 `type: "secret"` 字段（如 `apiKey`），页面上用 `kind: "secret"` 的表单字段绑定它。用户输入后由框架写进钥匙串，资源里只存 `{ secret: "<名字>" }`。
2. 发请求时写占位符：`headers: { "x-api-key": "{{secret:<名字>}}" }`，名字从 `ctx.resource.body.apiKey.secret` 取。可选编码：`{{secret:名字|base64}}`、`{{secret:名字|url}}`、`{{secret:名字|basic:<用户名>}}`（HTTP Basic）；其他写法 `invalid/badSecretFormat`。
3. 可用的名字 = `requires.secrets.names` 里声明的 + **本次调用所关于的资源**（`ctx.resource`，必须是自己的 kind）里保存的密钥名字。名字不在其中 `denied/secretNotAllowed`；钥匙串里没有 `denied/unknownSecret`。
4. 永远不要把密钥写进 `storage`、资源 body 的普通字段、输出、`summary`、错误文字或日志。

---

## 8. 多语言

- 文字放 `locales/<locale>.json`：平面 `{ "键": "文字" }`，值都是字符串。
- `en-US` 必需，是兜底；官方插件还必须有 `zh-CN`；内置插件（`plugins/`）还必须有 `ja-JP`。
- **所有语言文件的键完全相同**，每个键的 `{占位}` 也相同。清单里用到的每个键都必须在 `en-US` 里。
- 代码里用 `ctx.t(key)` 取 `Label`。要拼成纯文字（`summary.message`、`output.label`、`throw new Error(...)`、资源名）时用这个小工具（各官方插件同款）：

```js
export function tr(ctx, key, vars) {
  const label = ctx.t(key);
  let text = typeof label === "string" ? label : label[ctx.locale] || label["en-US"] || key;
  for (const k of Object.keys(vars || {})) text = text.split(`{${k}}`).join(String(vars[k]));
  return text;
}
```

- 能直接给 `Label` 的地方（视图字段的 `label`、`hint`、`placeholder`，`onEvent` 的 `message`，`ui.notify`）直接给 `ctx.t(key)`，外壳按语言显示。
- 内核不含界面文字；内核错误由外壳按 `code` 配文字。

---

## 9. 版本、升级与 `upgradesFrom`

- `version` 用 semver。改了行为就升版本：修复升 patch，加功能升 minor，不兼容（字段改名、body 结构变化）升 major 或在 0.x 里升 minor。
- 同一 id 的多个版本可以同时安装。每个资源绑定创建它的版本，由那个版本的代码处理。
- **激活版本**：用户确认过的更高版本会自动成为激活版本（除非用户把插件固定在某个版本）。阶段 1（D-6）起，没有经过用户确认的新版本，只有下面**四条都成立**才自动接过去：签名有效；签名的公钥是这个插件记录里的出版者；权限不超出已确认的版本（或者什么权限都不要）；不运行本机程序（`requires.programs` 为空）。少一条就等用户确认，插件详情里写明原因（没签名 / 会运行本机程序 / 要了新的权限）。
- **安装时验签**（阶段 1，D-5，书的规范 §15.5）：带 `signature.json` 的包，安装前验签；验不过的装不上（`badSignature`）。一个插件第一次装上签了名的版本，它的公钥就记成这个插件的出版者（`plugins/.publishers.json`）；以后的版本必须是同一个出版者签的（`otherPublisher`），也不能变回没签名（`signedBefore`）。没签名的包只能由用户自己从本机文件安装，确认框里醒目地写“未签名”。随应用安装的插件的编号不接受外来的包（`builtinPlugin`），只能随 OneDesk 更新。手工复制进插件文件夹的版本按同样的规矩决定加载不加载。
- **签名的办法**（阶段 2，D512、D517）：程序书的“构建”用这台电脑的设备钥匙、以你本人的名义签名（编号前缀属于你所在的单位时，以单位名义）；命令行 `pnpm plugin:pack` 打包后也签名（`onedesk-plugin sign`，默认用正式版 OneDesk 的身份，第一次 macOS 问能不能用钥匙串，点“始终允许”；官方前缀以官方单位名义），签不了就失败，加 `--unsigned` 才出不签名的包（只在本机试用）。`onedesk-plugin check` 的结果里 `signing` 报告签名状态。
- **编号前缀属于出版者**（插-19，D516）：编号的前两段（`com.example.todo` 的 `com.example`）第一次被哪个出版者签了名用上，以后这个前缀下的新插件必须是同一个出版者签的；随 OneDesk 安装的插件的前缀属于官方发行身份。
- **接管数据**：切换激活版本时，新版本接管旧版本资源的条件是旧版本号满足新版本的 `upgradesFrom` 范围**且**低于新版本（`Plugin::upgrades_from`）。不写 `upgradesFrom` = 不接管任何旧资源，旧资源留在旧版本上。
- 接管时对每个资源调用新版本的 `host.kinds.handle(kind, { migrate(body, fromVersion, ctx) })`：返回新 body，或 `null`/不注册 = body 不变。`migrate` 是纯计算（只读）；可以用 `storage.readFrom(旧版本, key)` 读旧版本的存储。**任何一个资源迁移失败（抛错、返回非对象），整批都不接管**（`pluginError/migrateFailed`）。迁移不能改受保护字段（`denied/grantField`）；`secrets` 文字字段可以改，但其中的密钥名字集合不能变。
- 接管是一批，可以撤销（插件页“撤销升级”）。手动切回旧版本会把插件固定在那个版本。
- 删除的版本移到数据目录 `plugins/.removed/<id>/<version>-<毫秒>`，不会真删。
- 推荐写法：每次发布都写 `"upgradesFrom": ">=<最早能接管的版本>, <<本版本>"`，例如 0.3.0 能接管 0.1 与 0.2 的数据就写 `">=0.1.0, <0.3.0"`，并为变化的 body 写 `migrate` 和测试。

---

## 10. 错误

内核返回 `{ code, params }`，不含文字；外壳按 code 配文字（D219）。插件这一侧的规则：

- `throw new Error(text)`，**不带 `code`**：界面显示 `text` 的第一行。所以 `text` 必须是翻译过的文字（`tr(ctx, "error.x")`），且不得含密钥、令牌、密码。
- 让宿主错误原样冒出去（带 `code` 为 `conflict`、`denied`、`invalid`、`notFound`、`invalidParams`）：外壳显示自己按 code 配的文字，**你的文字不会出现**。想显示自己的说明，就捕获后抛不带 `code` 的 `Error`。
- `actions.call` / `interfaces.call` 的对方失败：见 §7.2 `actions`。不要依赖对方的 `params`。
- 运行失败时，运行记录保存的是替换过密钥的文字。
- 想保留输出又标记失败：返回 `{ output, failed: { message } }`。
- AI 服务商类接口的错误习惯（`onedesk.ai.chat/1`）：返回 `data: { error: { code, message } }` 而不是抛错，调用方按 `code` 处理。
- **存放接口 `onedesk.store/1`**（阶段 5 §7.3，同-32）：实现它的插件是一种“同步箱”。内核的对账模块以同步箱资源为锚点调用这六个动作（不在运行里；没有同步箱资源时——新电脑加入——资源是一个没存下的临时资源）：
  - `list({ prefix })` → `data: { names }`：以 `prefix` 开头的全部文件（任意深度，完整的名字，`/` 分隔）；
  - `read({ name, to })` → `data: { found }`：把文件内容放进 `to`；
  - `write({ name, from })` → `data: { written }`：新建，**已经有了就 `written: false`、不动它**；要么完整写进去，要么没有（先写临时名再改名）；
  - `replace({ name, from })`：覆盖（只用于这台设备自己的 `tips/`、`seen/`）；
  - `remove({ name })`：没有也算成功；
  - `about()` → `data: { kind, everyHint, note? }`。
  - `from`、`to` 是插件自己数据文件夹里的相对路径（内核放好或取走，调用完就删）：内容不经沙箱，用 `host.files.copy` 或 `host.transfer` 搬。
  - 同步箱资源是同步的（每台电脑一样）；**只属于这台电脑的东西不放在它的正文里**（文件夹的路径是授权文件夹，口令是密钥）。
  - **信箱**（阶段 6，D572）：同一个插件可以再提供一种“信箱”类型，在 `implements["onedesk.store/1"].kinds` 里列上它（`kind` 仍是同步箱那一种）；内核的 `post` 模块以信箱资源为锚点调用同样六个动作（`replace` 只用于自己的 `cards/`、`took/`）。信箱资源的正文里要有 `receiveOn`（在哪台电脑上收，缺省空字符串，内核填）和 `every`（多久看一次，秒）、`auto`（是否按时看）。参考 `org.onedesk.box.folder` 的 `mailbox.js`。

---

## 11. AI 辅助（AI 对话，D479）

AI 辅助由**外壳和 AI 工作台统一提供**（`docs/redesign/ai-chat.md`）。插件**不写任何 AI 代码**：

1. 每个内容页的操作栏自动有 **“AI 对话”**：打开（第一次时新建，放在这个资源旁边）关于这个页面的对话。说明是长期背景，对话框里每次说的是这次的要求；AI 的回答里有对页面的修改时，“应用到”把它放进页面，成为**未保存的修改**，照常保存或撤销。字段旁不再有 ✨。
2. AI 能改的是页面上可编辑的 `text` / `longtext` / `code` 字段（有 `bind`、不是运行参数、不只读）。插件可以在 `render` 返回的字段上加 `assist`，三个属性都可选：
   ```js
   { type: "form", id: "main", layout: "stack", fields: [
     { name: "sql", label: ctx.t("field.sql"), kind: "code", language: "sql", bind: "body.sql",
       assist: { hint: ctx.t("assist.sql"), format: "code:sql" } },     // 告诉 AI 这里写什么、什么格式
     { name: "code", label: ctx.t("field.code"), kind: "text", bind: "body.code",
       assist: { off: true } },                                          // AI 不能改的字段
   ] }
   ```
   `hint` 是给 AI 的说明（用 `ctx.t` 取本地化文字）；`format` 是 `text`、`markdown`、`json` 或 `code:<语言>`，省略时按字段类型推断；`off: true` 时 AI 看得到这个字段（作为背景），但不能修改它。
3. 用户在信息面板里允许“AI 可见”的资源，才会作为资料发给 AI；点“AI 对话”本身就是允许这个页面。资料是拖到对话上的任意资源（内容和在当前环境下最近一次运行的结果）。AI 回答前还可以自己去查（D480）：用的就是外部 AI 客户端经 MCP 用的工具，所以插件想让 AI 能查到什么，就照 §4.9 在动作上写 `ai: { readOnly: true }` 或贡献 `aiTools`，不需要为对话另做什么。
4. 插件**不得**：直接调用 AI 服务商插件或 `uses: ["onedesk.ai.chat/1"]`；自己画 AI 按钮、预览、发送或模型选择；把数据行塞进字段供 AI 读取。
5. 旧接口 `onedesk.ai.generate/1` 已去掉（D500）：AI 工作台不再实现它，SQL 插件也改用“AI 对话”。

**实现 AI 对话的插件**（只有 AI 工作台，规则 10）：实现接口 `onedesk.assist/2`（不带 `kind`），贡献命令 `openChat`（外壳的按钮以页面为上下文运行它：`target`、`tabId`、`args.envId`、`args.name`）。只有它可以：在页面事件结果里返回 `apply: { target, tabId?, label?, values }`（内核只留下目标页面可编辑的文本字段）；调用 `host.tools.list()` / `host.tools.call(name, arguments)`（和 MCP 相同的只读工具，在调用它的标签页的环境里）；调用 `host.pages.fields(target, envId?)`（页面的字段和值，不含密钥；资源须“AI 可见”）和 `host.runs.latest(resourceId, envId?)`（最近一次成功运行的结果）；在 `host.resources.search` 的结果里看到 `aiVisible`。

## 12. 沙箱限制

| 限制 | 值 |
|---|---|
| 内存 | 每个插件版本 32 MB |
| 栈 | 512 KB |
| 一段同步 JS | 1 秒（死循环看门狗） |
| 激活（模块求值 + `activate`） | 10 秒 |
| 每次处理函数调用（render、onEvent、命令、树、迁移…） | 15 秒，含宿主调用 |
| 每次动作运行 | 60 秒；等待 `process.run`、`transfer.*`、长网络请求和用户确认的时间不计入（最多暂停 1 小时） |
| 可用的内置对象 | 只有语言内置：`Date`、`RegExp`、`JSON`、`Map`/`Set`、TypedArray、`Promise`、`eval` |
| 模块 | 只能 `import "./x.js"`（包内 `.js` 文件），不能 `..`、不能绝对路径、不能 node 模块 |

超时或内存超限时该运行时被丢弃，下次使用时重建（重新 `activate`），所以不要依赖模块级变量保存状态；要持久的东西放 `storage` 或资源里。处理函数里没 await 的宿主调用在处理函数结束时被一起结束。

---

## 13. 命名规则汇总

| 东西 | 规则 |
|---|---|
| 插件 id | 小写反向域名，`[a-z0-9._-]`，≤ 128；官方 `org.onedesk.<名>` |
| 插件文件夹 | 等于 id |
| 包文件 | `<id>-<version>.odplugin` |
| kind/page/tree/command/action/setting | 短名 `[A-Za-z0-9._-]{1,64}`，惯用 camelCase 或小写单词 |
| 语言键 | 点分：`plugin.name`、`plugin.description`、`kind.<kind>`、`kind.<kind>.new`、`action.<id>`、`field.<name>`、`error.<what>`、`summary.<what>`、`message.<what>`、`setting.<name>` |
| 文件 | kebab-case；入口 `main.js`；测试 `<源文件>.test.ts` 同目录 |
| 接口 | `<名字>/<主版本>` |
| 提交 | `plugin/<短名>: <做了什么>` + 空行 + 为什么 |

---

## 14. 完整示例：`org.example.wordcount`

一个类型（`memo`），一个页面（`editor`），一个动作（`count`）。这四个文件放在 `plugins-external/org.example.wordcount/` 里能通过测试和清单校验（已在仓库环境下跑过测试）。

`manifest.json`：

```json
{
  "id": "org.example.wordcount",
  "version": "0.1.0",
  "apiVersion": "2",
  "name": "plugin.name",
  "description": "plugin.description",
  "icon": "file-text",
  "main": "main.js",
  "author": "Example",
  "license": "MIT",
  "contributes": {
    "kinds": [
      {
        "id": "memo",
        "label": "kind.memo",
        "icon": "file-text",
        "tree": "resources",
        "page": "editor",
        "newName": "kind.memo.new",
        "defaults": { "text": "" },
        "fields": { "text": { "type": "longtext" } },
        "draggable": true,
        "accepts": []
      }
    ],
    "actions": [
      { "id": "count", "label": "action.count", "icon": "hash", "kinds": ["memo"], "output": "text" }
    ],
    "pages": [
      {
        "id": "editor",
        "actions": [
          { "id": "count", "role": "run", "action": "count", "label": "action.count", "icon": "hash", "primary": true, "shortcut": ["Mod", "Enter"] },
          { "id": "save", "role": "save", "label": "action.save", "icon": "save", "shortcut": ["Mod", "S"] }
        ]
      }
    ],
    "menus": { "new": ["memo"] },
    "locales": { "en-US": "locales/en-US.json", "zh-CN": "locales/zh-CN.json" }
  }
}
```

`locales/en-US.json`：

```json
{
  "plugin.name": "Word count",
  "plugin.description": "Write a memo and count its words.",
  "kind.memo": "Memo",
  "kind.memo.new": "Untitled memo",
  "action.count": "Count",
  "action.save": "Save",
  "field.text": "Text",
  "field.text.placeholder": "Type here…",
  "error.empty": "The memo is empty.",
  "summary.counted": "{words} words, {chars} characters"
}
```

`locales/zh-CN.json`：

```json
{
  "plugin.name": "字数统计",
  "plugin.description": "写一段备忘，统计它的字数。",
  "kind.memo": "备忘",
  "kind.memo.new": "未命名备忘",
  "action.count": "统计",
  "action.save": "保存",
  "field.text": "正文",
  "field.text.placeholder": "在这里输入…",
  "error.empty": "备忘是空的。",
  "summary.counted": "{words} 个词，{chars} 个字符"
}
```

`main.js`：

```js
// Word count plugin: one kind ("memo"), one page ("editor"), one action ("count").
// Runs in the sandbox: no console, timers or fetch; everything outside goes through ctx.host.

// ctx.t(key) gives a Label (a string, or { locale: text }); this turns it into text with {var} filled in.
export function tr(ctx, key, vars) {
  const label = ctx.t(key);
  let text = typeof label === "string" ? label : label[ctx.locale] || label["en-US"] || key;
  for (const k of Object.keys(vars || {})) text = text.split(`{${k}}`).join(String(vars[k]));
  return text;
}

export function countWords(text) {
  const s = String(text || "").trim();
  return s ? s.split(/\s+/).length : 0;
}

// The text as the person sees it: the run's input, then the unsaved draft, then the saved body.
function textOf(ctx, input) {
  if (input && typeof input["body.text"] === "string") return input["body.text"];
  if (ctx.draft && typeof ctx.draft["body.text"] === "string") return ctx.draft["body.text"];
  const b = ctx.resource && ctx.resource.body;
  return b && typeof b.text === "string" ? b.text : "";
}

export default {
  activate(host) {
    host.pages.handle("editor", {
      async render(ctx) {
        const ro = ctx.run ? { readOnly: true } : {};
        return {
          view: [
            {
              type: "form",
              id: "content",
              layout: "stack",
              fields: [
                { name: "text", label: ctx.t("field.text"), kind: "longtext", bind: "body.text", fill: true, placeholder: ctx.t("field.text.placeholder"), ...ro },
              ],
            },
          ],
        };
      },
    });

    host.actions.handle("count", async (ctx, input) => {
      const text = textOf(ctx, input);
      if (!text.trim()) throw new Error(tr(ctx, "error.empty"));
      const message = tr(ctx, "summary.counted", { words: countWords(text), chars: text.length });
      return { output: { type: "text", text: message }, summary: { message } };
    });
  },
};
```

`main.test.ts`（在 `plugins-external/<id>/` 里，测试辅助的路径是 `../../plugins/_testing/view-check`；在 `plugins/<id>/` 里是 `../_testing/view-check`）：

```ts
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
// @ts-ignore plain JS module, no types
import plugin, { countWords } from "./main.js";
import { RENDER_KEYS, checkActionResult, checkView, onlyKeys, registry, t } from "../../plugins/_testing/view-check";

const ctxOf = (extra: Record<string, unknown> = {}) => ({ target: "resource:r1", locale: "en-US", host: {}, t, resource: { id: "r1", body: { text: "" } }, ...extra });
const manifest = JSON.parse(readFileSync(new URL("./manifest.json", import.meta.url), "utf8"));
const en = JSON.parse(readFileSync(new URL("./locales/en-US.json", import.meta.url), "utf8"));
const zh = JSON.parse(readFileSync(new URL("./locales/zh-CN.json", import.meta.url), "utf8"));

describe("word count plugin", () => {
  it("registers exactly what the manifest declares", () => {
    const r = registry(plugin);
    expect(Object.keys(r.pages)).toEqual(manifest.contributes.pages.map((p: any) => p.id));
    expect(Object.keys(r.actions)).toEqual(manifest.contributes.actions.map((a: any) => a.id));
  });

  it("render: a valid view with the text bound to the body", async () => {
    const out = await registry(plugin).pages.editor.render(ctxOf());
    expect(checkView(out.view)).toEqual([]);
    expect(onlyKeys(out, RENDER_KEYS)).toEqual([]);
    expect(out.view[0].fields[0]).toMatchObject({ name: "text", kind: "longtext", bind: "body.text" });
  });

  it("render: a run's page is read only", async () => {
    const out = await registry(plugin).pages.editor.render(ctxOf({ run: { id: "x" } }));
    expect(out.view[0].fields.every((f: any) => f.readOnly)).toBe(true);
  });

  it("count: success, from the run input before the saved body", async () => {
    const res = await registry(plugin).actions.count(ctxOf({ resource: { id: "r1", body: { text: "old" } } }), { "body.text": "one two  three" });
    expect(checkActionResult(res)).toEqual([]);
    expect(res.output).toEqual({ type: "text", text: "summary.counted" });
    expect(res.summary.message).toBe("summary.counted");
  });

  it("count: fills {words} and {chars} in the run's language", async () => {
    const texts: Record<string, Record<string, string>> = { "summary.counted": { "en-US": "{words} words, {chars} characters", "zh-CN": "{words} 个词，{chars} 个字符" } };
    const ctx = ctxOf({ locale: "zh-CN", t: (k: string) => texts[k] ?? { "en-US": k } });
    const res = await registry(plugin).actions.count(ctx, { "body.text": "a b" });
    expect(res.output.text).toBe("2 个词，3 个字符");
  });

  it("count: an empty memo fails with the plugin's own text", async () => {
    await expect(registry(plugin).actions.count(ctxOf(), { "body.text": "   " })).rejects.toThrow("error.empty");
  });

  it("countWords", () => {
    expect(countWords("")).toBe(0);
    expect(countWords("  a\nb\tc ")).toBe(3);
  });

  it("locales: en-US and zh-CN have the same keys and {holes}", () => {
    const holes = (s: string) => (s.match(/\{[a-zA-Z_]+\}/g) ?? []).sort().join();
    expect(Object.keys(zh).sort()).toEqual(Object.keys(en).sort());
    for (const k of Object.keys(en)) expect(holes(zh[k]), k).toBe(holes(en[k]));
  });
});
```

说明：测试里的 `t` 是 `view-check.ts` 的替身，返回 `{ "en-US": key, "zh-CN": "zh:" + key }`，所以 `tr` 在 en-US 下得到键本身——断言写键名即可。

更多写法可读这些真实插件：`org.onedesk.link`（最小）、`org.onedesk.note`（页面事件、命令、页面参数）、`org.onedesk.prompt`（`param` 字段、实时预览）、`org.onedesk.datasource`（程序、密钥、进度、长运行）、`org.onedesk.ai.anthropic`（`fromResources` 网络、流式、接口实现）、`org.onedesk.catalog`（文件、provided 树、导出）、`org.onedesk.table`（`aiTools`）、`org.onedesk.lang.zh-cn`（语言包）。
