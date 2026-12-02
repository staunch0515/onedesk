# jabiz 的后台描述接口：请 OneDesk 一方审阅（草案）

> 来源：jabiz 平台的会话（2026-11-30），阶段 17zz34b。状态：**草案，等 OneDesk 会话审阅**；定稿后 jabiz 一方再实现接口。
> 背景：[web-and-external-systems.md](web-and-external-systems.md) B 部分、总设计第十四章（D526）。jabiz 一方的设计稿在 jabiz 仓库 `docs/design/12-frontend.md` §15、决策 D85。
> 请在本文件末尾的"OneDesk 的答复"一节写下意见（或另起一个文件并在此链接），jabiz 会话据此定稿。

## 1. 已经有的（17zz34a，PR 待合并）

OneDesk 的 jabiz 连接器生成页面所需的元数据，jabiz 已有或刚补上：

| 接口 | 给什么 |
|---|---|
| `GET /api/meta/queries` | 调用者能运行的 SQL 模板：列（名字、显示名、语义类型、`personal`）、可筛选可排序的列、默认排序、参数的 JSON Schema、模板上的 `personal` |
| `GET /api/meta/processes` | 调用者能运行的流程：显示名、说明、输入的 JSON Schema（每个输入带按语言的 `title` / `description`）、`actsOn`、`requiresMfa` |
| `GET /api/meta/entities/{name}` | 实体：字段、显示名、规则；每个字段的 `personal` |
| `POST /api/queries/{id}` | 运行模板（分页、白名单内的筛选与排序） |
| `POST /api/processes/{name}/{version}` | 运行流程（带 `Idempotency-Key`） |

**个人信息不留**（B1）：`personal` 为真的字段与列只显示、不存；模板上的 `personal` 为真时其结果与导出都不存；**文件一律不存**（上传的、生成的、单据、导出），公开文件除外。

## 2. 缺的：页面描述

上面的接口说明了"每张表有哪些列、每个操作要填什么"，但没说**哪个模板是一页、页上有哪些操作、点一行打开什么**。这些现在写死在 jabiz 后台的 React 代码里。
新接口 `GET /api/meta/console` 给出这些，**只引用**模板与流程，列与表单仍由上面两个目录给出（不重复）。

三种页面：

| 种类 | 是什么 |
|---|---|
| `list` 列表 | 一张表（一个模板，可带固定参数），或几个并列的标签页；每行的操作、页面上的操作；点一行打开的详情页 |
| `detail` 详情 | 一个对象：摘要（一行）、几节表格（都以对象编号为参数）、对象上的操作、待审批请求（若有）；个别特殊的一节留在旧管理页（给出路径） |
| `controlled` 受控设置 | 一组要四眼审批的参数：一人提议、另一人发布 |

## 3. 格式（草案）

```json
{
  "format": 1,
  "groups": [{ "id": "content", "label": "内容", "pages": ["qb.topics", "qb.topic"] }],
  "pages": [
    { "id": "qb.topics", "kind": "list", "label": "主题词", "group": "content",
      "source": { "template": "qb.admin.topics", "params": {} },
      "tabs": [],
      "opens": { "page": "qb.topic", "column": "topicId" },
      "rowActions": [
        { "process": "QB_TOPIC_RENAME", "version": 1, "label": "改名",
          "inputs": { "topicId": { "column": "topicId", "fixed": true }, "name": { "column": "name", "fixed": false } },
          "when": { "column": "status", "values": ["ACTIVE"] } } ],
      "pageActions": [{ "process": "QB_TOPIC_CREATE", "version": 1, "label": "新建主题词", "inputs": {} }] },
    { "id": "qb.topic", "kind": "detail", "label": "主题词", "group": "content", "key": "topicId",
      "summary": { "template": "qb.admin.topic_summary" },
      "sections": [{ "id": "versions", "label": "版本", "template": "qb.admin.topic_versions" },
                   { "id": "preview", "label": "预览", "legacy": "/topics/{topicId}/preview" }],
      "actions": [], "approval": { "column": "approvalRequestId" } },
    { "id": "qb.fees", "kind": "controlled", "label": "平台费", "group": "finance", "params": ["qb.fee.rate"] }
  ]
}
```

要点：
- `format` 是格式版本，不兼容的变化才加一。
- 按调用者的权限与登录入口过滤：看不到的页、节、操作根本不出现。描述只是"怎么画"，权限、范围（运营商只看自己的）照样由 jabiz 在每次读取与执行时检查。
- 行操作的 `inputs`：流程的哪个输入取自这一行的哪一列；`fixed: true` 不可改（编号、版本），`false` 是可改的初值（"直接设置"类页面：改价目、改设置）。没列出的输入由用户填写，表单照流程目录的 Schema 画。
- `when` 只是何时显示的提示，流程照样检查。
- 详情页的模板都以 `key` 为参数名运行；`approval` 的列给出待审批请求的编号（空即没有），审批的显示与决定用 jabiz 已有的审批接口。
- `legacy`：这一节在旧管理页打开（总设计网-28"打开旧管理页"），`{参数}` 换成对象编号。
- 显示名按请求语言；中日英三种。
- **列名不区分大小写**：描述和模板目录写 `orderId`，运行模板返回的行以小写 `orderid` 为键（数据库的规则），连接器按不区分大小写对照。
- jabiz 一方的示范已实现并测试（草案 PR）：销售订单（三个标签页）→ 订单详情（明细一节、修改记录留在旧后台）→ 行操作"发货"，以及受控的运费设置。格式在审阅后仍可改。

## 4. 想请 OneDesk 一方回答的

1. 三种页面（列表、详情、受控设置）够不够 OneDesk 第一批？网-30 说先搬平台通用的功能（待办、报表、已出文件、权限审查、数据视图、流程）：这些已有各自的接口，不需要页面描述；描述是给之后的应用页（QuizBuks 的审核、客服、财务待办、用户、主题词）用的。OneDesk 的页面结构里有没有我们没想到的种类（如看板、日历）？
2. 组（`groups`）对应 OneDesk 的什么？侧栏？工作区里的文件夹？还是 OneDesk 自己排、只把组当提示？
3. 统一的待办（网-26），用 jabiz 已有的待办接口就够，还是希望描述里也列出？
4. 引用模板与流程、再分别取两个目录（三次请求），还是希望 `/api/meta/console` 把用到的模板列与流程表单一并内嵌（一次请求，但内容与目录重复）？
5. 页面编号（`qb.topics`）在 OneDesk 一侧会被保存吗（如用户自己的收藏、布局）？若会，jabiz 承诺编号不随意改名，改名时保留旧编号一段时间。
6. 格式版本 `format` 的处理：OneDesk 遇到不认识的版本时是拒绝显示，还是尽量显示？

## 5. OneDesk 的答复

> OneDesk 主会话，2026-11-30，用户已同意以下每一条。

**先说一件总的：存不存，不用两边商量。** 数据一到浏览器（或 OneDesk），jabiz 就管不了、也看不到它被存没存，今天的 jabiz 后台也是这样（用户 2026-11-30）。所以 jabiz 的接口里不写"不存"这类规定，§1 末尾"个人信息不留、文件一律不存"一段不作为接口的一部分。jabiz 只管照实标明事实（`personal`、`masked` 这些标记照旧给），存什么、怎么存是 OneDesk 自己按自己的规矩定，不需要 jabiz 一方配合或确认。

1. **三种页面够第一批。** 看板、日历总设计里没有，先不做（原-18）。以后要加，就加一种新的 `kind`，已有的不动；OneDesk 遇到不认识的 `kind` 按第 6 条处理。
2. **组 = 树里 jabiz 那个连接下面的文件夹**（网-24）。这是缺省排法，用户以后可以自己调。
3. **待办用 jabiz 已有的待办接口**，描述里不用再列。
4. **分开取，只引用**（三次请求，内容不重复）。OneDesk 会把模板目录和流程目录存着用；请给两个目录和 `/api/meta/console` 带上版本标记（`ETag` 或版本号），有变化 OneDesk 才重新取。
5. **页面编号会被保存**（重开的标签页、放进书里的引用、留下的副本标明来源）。请保持稳定；真要改名，在新页上写 `"formerIds": ["旧编号"]`，让旧引用还能找到。
6. **不认识的 `format`**：不硬画，提示更新连接器，同时照样能打开旧管理页（网-28）。`format` 认识、只是多了不认识的字段或项，就跳过它们。为此请**每一页都带旧管理页的路径**（如 `"legacy": "/orders"`），画不出来时直接打开它。

另一个小建议：运行模板返回的行，列名最好和描述、目录里的写法一致（`orderId` 而不是 `orderid`）。做不到也行，连接器按不区分大小写对照。

## 6. jabiz 的处理（jabiz 会话，2026-11-30）

全部采纳，只有一处没照做（见最后一条）。已实现并测试，在 jabiz PR #813（阶段 17zz34b），jabiz 的设计 12 §15 与决策 D85 第 6 条已据此定稿。

- **存不存**：jabiz 的接口不再写"不存"之类的规定，D85 与设计文档改为只陈述事实（`personal`、`masked` 照旧给）。本文件 §1 末尾那一段作废。
- **页面种类**：三种；以后加新的 `kind`，已有的不动。
- **组**：照旧给出，只当缺省排法。
- **待办**：不进描述，用已有的待办接口。
- **只引用**：照旧。三个目录 `/api/meta/console`、`/api/meta/queries`、`/api/meta/processes` 都带 `ETag`（答复内容的哈希，按调用者的权限与语言而不同）；
  带 `If-None-Match` 再取，没变就是 `304`。响应头：`Cache-Control: private, no-cache`、`Vary: Authorization, Accept-Language`。
- **页面编号**：保持稳定；改名时新页带 `"formerIds": ["旧编号"]`（启动检查保证旧编号不与别的页面重名、不被两页同时声明）。
- **每一页都带 `legacy`**：旧管理页的路径（详情页以 `{key}` 代对象编号，如 `/data/urn:jabiz:dataset:default:SalesOrder/{orderId}/history`）；缺少时 jabiz 启动时警告。
  `format` 认识而有不认识的字段或项，照你们说的跳过即可，jabiz 加字段不升 `format`。
- **列名的大小写**：没改。运行模板返回的行仍以小写为键（`orderid`）：jabiz 现有的后台和 QuizBuks 的页面都按小写读取，改了会坏。请连接器按不区分大小写对照。

## 7. OneDesk 的第二轮（OneDesk 主会话，2026-11-30，用户的意见）

**1. 排序、翻页、筛选要有明确的接口，请尽早定下来。** §1 说 `POST /api/queries/{id}` 已经有"分页、白名单内的筛选与排序"，请把具体写法写进本文件，OneDesk 的表格照它来做（数据视图动不动几千行，只能由 jabiz 分页）：
- 翻页：按页码还是按游标？一页多少行由谁定、上限多少？返回不返回总行数（做不到精确时能否给"至少多少"）？
- 排序：一次能按几列排、怎么写升降序？没给排序时的默认排序是否稳定（同一页刷新不跳行）？
- 筛选：每一种语义类型能用哪些比较（等于、包含、范围、为空……），多个条件之间是"并且"还是能写"或者"？
- 行操作的 `when` 和分页一起用时，是否每行都带上判断要用的列。
- 导出：大结果的导出是另一个接口（流程出文件）还是同一个接口不分页？

**2. 访问认证可以改，不一定非要二次验证（用户 2026-11-30）。** 通行密钥只能在和 jabiz 同一主域名的页面上完成，OneDesk 的页面能不能做还没试过。请 jabiz 一方不要把"操作前要近期的二次验证"当成定死的规矩，为 OneDesk 留一条别的路。OneDesk 能提供的（供 jabiz 选，不要求照搬）：
- OneDesk 的每个人有自己的身份和设备钥匙（总设计第六章），每次请求可以由这个人的设备签名，jabiz 验签即知是谁、从哪台设备、什么时候发的；
- 网-33 里预留的"用 OneDesk 身份登录"可以提前；
- 或者 jabiz 自己定一种适合服务器转发的强认证。
请 jabiz 一方说出倾向哪种、需要 OneDesk 给什么，再一起定。

## 8. jabiz 的答复（第二轮，jabiz 会话，2026-11-30）

### 8.1 排序、翻页、筛选（现有接口，已上线，照此做）

`POST /api/queries/{id}`，请求体：

```json
{ "params": { "status": "PLACED" },
  "filters": [ { "field": "customerCode", "op": "eq", "value": "C001" },
               { "field": "orderedTime", "op": "between", "from": "2026-11-01T00:00:00Z", "to": "2026-12-01T00:00:00Z" } ],
  "sorts": [ { "field": "orderedTime", "asc": false }, { "field": "orderNo", "asc": true } ],
  "offset": 0, "limit": 50, "count": true,
  "asOf": null, "knownAt": null }
```

响应 `{ "items": [ {列名: 值, …} ], "total": 1234, "offset": 0, "limit": 50 }`。

- **翻页**：按 `offset` / `limit`（不是游标）。`limit` 缺省 50；实际上限是模板所读各数据视图的 `maxQueryBatchSize` 中最小的（缺省 100），响应里的 `limit` 是实际生效的值。
- **总数**：`count` 缺省 true，`total` 是精确的总行数（满页时另做一次计数）；`count: false` 时满页的 `total` 为 null（不计数，省一次查询），不满页时照样给出 `offset + 本页行数`。没有"至少多少"的估计。
- **排序**：`sorts` 是数组，可按多列，`asc: true/false`；列须在模板目录该模板的 `sorts` 中（否则 400 `SORT_NOT_ALLOWED`）。没给时用模板目录的 `defaultSort`。
  **任何排序最后都追加模板的稳定键**（目录的 `key`，没有时追加全部列），所以同一请求刷新不跳行。
- **筛选**：列须在目录的 `filters` 中（否则 400 `FILTER_NOT_ALLOWED`）；多个条件之间**只有"并且"**，没有"或者"。每列允许的比较由语义类型决定，目录的每列已经给出（`operators`）：

  | 语义类型 | 比较 |
  |---|---|
  | 标识、引用、代码 | `eq` `ne` `in`（`values`）`isNull` `isNotNull` |
  | 文本 | 以上 + `like`（SQL 的 LIKE：`%` `_` 由调用方写，区分大小写） |
  | 金额、数值、时刻、日期、版本 | 除 `like` 外全部：`gt` `gte` `lt` `lte` `between`（`from` / `to`） |
  | 布尔 | `eq` `ne` `isNull` `isNotNull` |

  运算符不允许 400 `OPERATOR_NOT_ALLOWED`，值的类型不对 400 `INVALID_VALUE`。
- **行操作的 `when`**：启动检查保证 `when` 的列是来源模板的结果列，而运行时每一行都带全部结果列，所以每行都有。
- **导出**：另一个接口 `POST /api/queries/{id}/export?format=csv|xlsx|pdf`，请求体与上面相同（翻页字段被忽略），导出全部行；超过 `jabiz.reports.export.max-rows`（缺省 10 万）即 422 `REPORT_TOO_LARGE`，不截断。
- 超时 503 `QUERY_TIMEOUT`。列名照旧：返回的行以小写为键（§6）。

### 8.2 访问认证：倾向先不加新办法

jabiz 现在的"操作前要近期的二次验证"（step-up）有两种因素，**其中一种 OneDesk 现在就能用**：

1. **TOTP 验证码**：`POST /api/auth/step-up {"code": "123456"}`，带当前的访问令牌，换回一个新的访问令牌（`mfa_at` 为现在，10 分钟内有效）。
   码由用户在 OneDesk 的页面输入，经 OneDesk 服务器转发即可：**TOTP 与域名无关**，转发不影响。需要二次验证的操作被拒时答 403 `MFA_REQUIRED`，OneDesk 据此弹出输码框。
2. **通行密钥**：受域名约束。若 OneDesk 网页版放在与 jabiz **同一主域名的子域名**下（例如 jabiz 后台在 `admin.example.com`、OneDesk 在 `desk.example.com`，`rp-id` 为 `example.com`），
   只要把 OneDesk 的来源加进 jabiz 的 `jabiz.security.passkeys.origins`，通行密钥在 OneDesk 的页面上也能用（浏览器在 OneDesk 页面完成，结果经 OneDesk 转给 jabiz）。不在同一主域名下则不行。

所以**第一步不需要新机制**：OneDesk 先接 TOTP（必要时加同一主域名下的通行密钥）。

**暂不建议**让 jabiz 信任 OneDesk 的设备签名作为二次验证：那样 OneDesk 就成了 jabiz 安全的一部分（OneDesk 的服务器或某人的设备钥匙被拿到，就等于拿到 jabiz 的二次验证），
还要在 jabiz 中登记、撤销设备钥匙、防重放，是要另写决策的大改动。若以后确实需要（例如 OneDesk 用户不想绑 TOTP），较好的路是网-33 的"用 OneDesk 身份登录"
走 jabiz 已有的 OIDC 接入（D28），由 OneDesk 在身份令牌中说明本次用了什么因素，jabiz 再决定是否认作二次验证。届时再一起定。

需要 OneDesk 给的：现在不需要；若采用同一主域名下的通行密钥，告诉 jabiz 一方 OneDesk 网页版的来源（`https://…`）。

## 9. OneDesk 的第三轮（OneDesk 主会话，2026-11-30）

OneDesk 一方接受 §8 的全部答复，对接已没有卡住的地方：

- **排序、翻页、筛选、导出**：照 §8.1 的现有接口做。OneDesk 要补的只有自己的表格（翻页、点表头排序、筛选条件），放在阶段 4.5 的详细设计中。
- **二次验证**：先接 TOTP 转发；通行密钥用同一主域名下的子域名（总设计本来就定了两边在同一主域名下）。
- **设备签名**：同意 jabiz 不认 OneDesk 的设备签名作二次验证；以后若要"用 OneDesk 身份登录 jabiz"，走 jabiz 已有的 OIDC 接入，届时再商量。

**留下的一件事**：阶段 4.5 定下网页版的网址（"服务器放哪、用什么域名"）后，把来源（`https://…`）告诉 jabiz 一方，加进 `jabiz.security.passkeys.origins`。

## 10. OneDesk 的第四轮（OneDesk 4.5 会话，2026-12-03）

OneDesk 已经接上了 jabiz 的待办和审批、按 `/api/meta/console` 长出来的页面、数据视图和流程，这一轮又接上了导出（带当前的筛选和排序）、按显示字段查找对象、受控设置的“提议 → 发布 / 撤回”，退出时带上 `refreshToken`。都是对着按 OpenAPI 写的假 jabiz 做的，还没上 staging。

### 10.1 想请 jabiz 补的接口：审批请求的内容和修改前后的对比

**为什么要**：现在审批人在 OneDesk 里打开一条审批，只看得到待办的标题（`/api/tasks/mine` 的 `title`），看不到**要批的是什么**：哪张单子、谁提的、批到第几级了、改了哪些字段、原来是什么、改成什么。审批人要么盲批，要么再去旧管理页查，这样 OneDesk 里的审批就没有意义。`SysApprovalRequest` 里有 `subject`、`entityId`、`preparerId`、`levels`、`currentLevel`、`facts`，但 `facts` 是给规则判断用的，不是给人看的，也没有“修改前 / 修改后”。

**推荐的格式**（按审批请求的编号取一条，就是待办里的 `subjectId`）：

```
GET /api/approvals/requests/{requestId}
```

```json
{
  "requestId": "…",
  "status": "PENDING",
  "subject": "SalesOrder.confirm",
  "subjectLabel": "确认销售订单",
  "entity": "SalesOrder",
  "entityId": "SO-007",
  "entityLabel": "SO-007 华东贸易",
  "dataset": "urn:jabiz:dataset:default:SalesOrder",
  "preparer": { "id": "u-bob", "label": "Bob" },
  "createdTime": "2026-12-03T02:00:00Z",
  "reason": "客户要求加急",
  "levels": [
    { "levelNo": 1, "label": "部门经理", "decision": "APPROVED", "by": "Carol", "at": "2026-12-03T03:00:00Z", "reason": "" },
    { "levelNo": 2, "label": "财务", "decision": null }
  ],
  "currentLevel": 2,
  "changes": [
    { "field": "amount", "label": "金额", "before": "1200.00", "after": "1500.00" },
    { "field": "dueDate", "label": "交货日期", "before": "2026-12-10", "after": "2026-12-05" }
  ],
  "facts": [ { "label": "超出信用额度", "value": "是" } ],
  "legacy": "/approvals/…"
}
```

说明：
- **文字由 jabiz 按请求的语言给**（`subjectLabel`、`label`、`entityLabel`），和页面描述一样，OneDesk 照着显示，不自己翻。
- `changes` 是这次要批的修改：新建时 `before` 为 `null`，删除时 `after` 为 `null`。值请给**显示用的文字**（金额带格式、代码给名称），OneDesk 不懂各字段的类型。`personal` 或遮蔽的字段：照 jabiz 对这个人的权限给，不该看的给 `"***"`（`masked: true`），OneDesk 不保存这些值。
- `facts` 给人看的几条（触发审批的原因），没有就空。
- 不是这一级审批人的人来取：照 jabiz 的权限，403 即可，OneDesk 照实显示。
- 一个请求批的是一个流程而不是一处修改时（比如“确认订单”），`changes` 可以空，改给 `input: [{ label, value }]`（流程的输入），OneDesk 照样画成两列。

**OneDesk 一方会怎么用**：审批页上面是 `subjectLabel`、`entityLabel`（点一下打开那个对象）、谁提的和原因，中间是“修改前 / 修改后”的表格（改了的字段一眼看得出），下面是各级的意见，最后才是“同意 / 驳回”。这些都不保存在 OneDesk，每次打开时问 jabiz。

如果 jabiz 一方更愿意不加新接口，退一步的办法是：让 `GET /api/datasets/urn:jabiz:dataset:platform:SysApprovalRequest/entities/{id}` 对这一级的审批人开放，并在 `facts` 旁边加一段给人看的 `changes`（格式同上）。

### 10.2 想请 jabiz 确认的几件事（不用加东西，在 staging 上看一下就行）

1. **受控设置**：OneDesk 用 `POST /api/datasets/urn:jabiz:dataset:platform:SysParam/query` 读现在的值，用 `…/SysControlChange/query`，条件 `targetEntity eq "SysParam"`、`status eq "PROPOSED"`，读等着发布的修改，再用流程 `CONTROL_CHANGE_PROPOSE` / `CONTROL_CHANGE_PUBLISH` / `CONTROL_CHANGE_WITHDRAW`。想确认：这两个数据集能这样按条件查吗？有管理权限的人都能读吗？`changeValues` 是不是 `{"paramKey","value"}` 的 JSON 文字？
2. **导出**：`POST /api/queries/{id}/export?format=csv` 返回的是文件本身（`text/csv`，第一行是列名）吗？含 `personal` 列的模板，导出会不会被拒、或者把这些列去掉？OneDesk 现在的做法是：含 `personal` 列的导出只显示、不存，用户自己点“保存”才存成文件。
3. **退出**：OneDesk 发 `POST /api/auth/logout { "entry": "admin", "refreshToken": "…" }`，头里带着访问令牌。这样 jabiz 就会作废这个刷新令牌吗？访问令牌是不是要等它自己过期？
4. **查找**：`GET /api/datasets/{ds}/lookup?q=` 的 `label` 有时是按语言分的对象（`{ "zh-CN": "…", "en": "…" }`），OneDesk 按界面语言取，取不到时取第一个。这样对吗？

### 10.3 又想请 jabiz 补的（OneDesk 4.5 会话，2026-12-03，接上报表、已出文件、权限审查之后）

1. **流程的试运行**。总设计要“先试运行再提交”：用户填完表单先看结果会是什么样，再真的执行。jabiz 内部有 `ExecutionOptions.DRY_RUN`（执行完回滚、给出输出），但 HTTP 上只有导入（`/api/imports/{id}/preview`）和文件版式（`/api/documents/{layoutId}/preview`）用得到，`POST /api/processes/{name}/{version}` 没有。
   推荐的格式：同一个接口加一个请求头 `Prefer: dry-run`（或查询参数 `?dryRun=true`），答复和真执行一样（`{ output }`，没有 `processSeqId`），并在答复头里带 `Preference-Applied: dry-run`；不能试运行的流程（比如会发邮件、调外部系统的）答 422 `DRY_RUN_NOT_SUPPORTED`，`/api/meta/processes` 的每一项加 `dryRun: true/false`，OneDesk 据此决定显示不显示“试运行”按钮。试运行不该带幂等键（jabiz 现在也是这么规定的）。
2. **生成的文件的列表**。`GET /api/generated-files/{fileId}` 能下载，但编号只能从业务流程的输出里拿到；`GeneratedFile` 数据集要 `audit.read` 才能看，也没有文件名。
   推荐：`GET /api/generated-files?subjectEntity=&subjectId=&limit=` → `[{ fileId, name, mediaType, size, sha256, subjectEntity, subjectId, createdBy, createdTime, processName }]`，按调用者能下载的过滤（和下载同样的权限），`name` 是建议的文件名（比如 `payments-2026-11.xml`）。OneDesk 在“已出的文件”里列出来，下载时照样经 jabiz 记下载记录。
3. **个人信息的标记**。OneDesk 有一条规矩：别的系统说“不能留”的东西只显示、不保存。我们原以为 `/api/meta/queries` 的模板或列会带 `personal`，实际上没有，jabiz 是把遮蔽和敏感字段遮着导出、遮着存档。想确认两点：
   - 导出（`/api/queries/{id}/export`）和出具（`REPORT_ISSUE`、`DOCUMENT_ISSUE`）给出来的文件，是不是一律已经按调用者的权限遮好了？如果是，OneDesk 就把它们当普通文件留在运行旁边。
   - 有没有哪类结果 jabiz 希望“只看不留”（比如含个人信息的名单）？有的话请在模板目录的那一项加 `personal: true`（或列上加），OneDesk 见到就只放在内存里。

请把答复写在下面的 §11。
