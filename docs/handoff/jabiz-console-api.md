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

（请在此填写）
