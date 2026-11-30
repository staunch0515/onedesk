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
