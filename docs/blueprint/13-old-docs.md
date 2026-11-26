# 十三、旧文档的处置

> 用户 2026-11-27：这次整理一份完整的、全新的文档，旧文档全部作废。
> 本章逐个文件写明处置。用户 2026-11-27 确认后已按 §3 执行：§2.1 的文件顶上已标作废，`knowledge.md` 已删除，`decisions.md` 记了 D490，`CLAUDE.md` 已改。两份旧待办已合并成新的 `docs/handoff/todo.md`（补-18），`post-1.0.md` 已标作废。硬性规则 8 已核实并改写（补-12）。

## 1. 三种处置

- **作废**：不再作为任何开发的依据。文件留在仓库里（历史可查），顶上加一行“已作废，以 `docs/blueprint/` 为准”，从 `CLAUDE.md` 的指引里去掉。
- **保留**：它是描述现状的参考手册或规格，不是设计稿。继续维护，过时的地方按所列条文改。
- **删除**：从未入库或已无内容价值。

## 2. 逐个文件

### 2.1 设计和计划（作废）

| 文件 | 行数 | 处置 | 由哪里取代 |
|---|---|---|---|
| `docs/redesign/book.md` | 3242 | 作废 | 原则 → 第一章；角色、接口、规矩 → 第四章；第⑮步 → 第五章 §5；内核能力 → 第三章、第十一章 §1。已实现的细节以代码和测试为准 |
| `docs/redesign/direction.md` | 349 | 作废 | 方向 → 第一章、第四章 §7、第九章；§12.6 的语言分层 → 第四章 §3.3、第三章 核-8；§16 的顺序 → 第十二章 |
| `docs/redesign/kernel-design.md` | 740 | 作废 | 第三章；同步的预留接入点 → 第七章；插件接口那一层早已由 `docs/plugins/spec.md` 取代 |
| `docs/redesign/dev-plan.md` | 188 | 作废 | 第十二章 |
| `docs/redesign/v1-plan.md` | 41 | 作废 | 已完成；第十二章 |
| `docs/redesign/documents.md` | 1102 | 作废 | 第四章。其中 §19 的课本需求、§1–§8 的文书需求已经实现，以代码为准 |
| `docs/redesign/embed-book.md` | 679 | 作废 | 嵌入和引用已经实现，写在 `docs/plugins/spec.md`；书的部分 → 第四章 |
| `docs/redesign/ai-assist.md` | 130 | 作废 | 已被 D479 取代 |
| `docs/redesign/ai-interface.md` | 62 | 作废 | 第十章 §1；用户手册 07 |
| `docs/redesign/ai-plugins.md` | 129 | 作废 | 第十章 §1；已实现部分以代码为准 |
| `docs/redesign/ai-chat.md` | 207 | 作废（内容并入插件作者手册） | 第十章 补-8 |
| `docs/redesign/sqlpool-parity.md` | 227 | 作废（验收已完成） | 注意：`e2e/parity/make-report.py` 还在读它的 90 项表，作废前把那张表搬到 `e2e/parity/` 下 |
| `docs/redesign/knowledge.md` | 168 | **删除** | 从未入库；用户已废弃这个想法 |
| `docs/architecture.md` | 77 | 作废 | 第二、三章 |
| `docs/requirements.md` | 489 | 作废 | 仍然成立的要求已收进第一章；没做的逐项处置在第十一章 §6 |
| `docs/perf.md` | 43 | 作废 | 补-27 重新量 |
| `docs/design/requirements-trace.md` | 192 | 作废 | 它对照的是设计文档，不是代码 |
| `docs/design/sql-plugin.md`、`disk-file-plugin.md` | 99、73 | 作废 | 插件早已做出，样子不同 |
| `docs/design/external-server.md` | 35 | 作废 | 第九章 |
| `docs/handoff/desktop-checklist.md` | 25 | 作废 | 路径和前提都变了；阶段 0 重新做一份 |
| `docs/handoff/prototype-layout-v2.md` | 42 | 作废（已落地） | D465 |
| `docs/handoff/todo.md`、`post-1.0.md` | 192、73 | 合并后作废 | 补-18：逐条核对，合成一份新的待办 |

### 2.2 保留并维护

| 文件 | 处置 | 要改的 |
|---|---|---|
| `docs/decisions.md` | 保留。它是流水，不是设计。D489 以前的决定状态见附录；新决定从 D490 起继续记 | 顶上加一段说明：D489 以前的，和 `docs/blueprint/` 冲突时以后者为准；指向附录 |
| `docs/plugins/spec.md`、`workflow.md`、`acceptance.md`、`ai-prompt.md`、`README.md` | 保留。给插件作者的手册，和代码高度一致 | 第五章 §7 |
| `docs/book-spec/book-spec.md` | 保留。书的公开规范 | 书-20：按现状重写，补发行和订阅、身份的三层、流水的格式 |
| `docs/design/ui-spec.md` | 保留。外壳的界面规格 | 去掉从没做的页（版本化、网页访问、家庭服务器、备份页、模板） |
| `docs/manual/*` | 保留。用户手册 | 第五章 §7：阶段 0 之后按现状重写（现在完全没有“书”） |
| `docs/release/1.1.0.md` | 保留（历史记录） | 不改 |
| `docs/handoff/README.md` | 保留（会话之间的规矩） | 去掉已经不用的文件约定 |
| `docs/handoff/week1-protocol.md` | 保留其中仍准确的部分（线格式、沙箱数值、宿主接口的限制） | 过时的部分（“本周”范围、假数据方法清单、仓库结构表）删掉；长期看并入 `docs/plugins/spec.md` |
| `docs/handoff/plugin-review.md` | 保留 | 阶段 0 在这里记每个插件走一遍的结果（插-25） |
| `plugins/README.md` | 保留 | 数目更新 |
| `CLAUDE.md` | 保留 | 见 §3 |

## 3. 用户确认本套文档之后要做的事

按顺序做，做成一次提交（`docs: 新的总设计 docs/blueprint，旧设计文档作废`）：

1. `docs/blueprint/README.md` 顶上的状态从“待确认”改成“已确认（日期）”，把用户对 §5 清单的每一条答复写进去；和答复不一致的条文同时改掉。
2. §2.1 的每个文件顶上加一行：`> **已作废（日期）。以 docs/blueprint/ 为准。本文只留作历史。**` 其中 `book.md`、`embed-book.md`、`documents.md` 多写一句：“公开规范和插件作者手册重写完成之前（阶段 0），文件格式和接口的细节仍可在这里查，和代码不一致时以代码为准。”
3. 删除 `docs/redesign/knowledge.md`。
4. `docs/decisions.md` 顶上加说明；记一条 D490：“采用 `docs/blueprint/` 作为唯一的总设计；旧设计文档作废；身份分三层；同步单位是一本书；内核分两层；知识条目废弃；不用 git 做合并”，以及本套文档里每一条“修改或作废某条旧决定”的记录：作废 D140–D142、D146、D155、D156、D158、D203、D217、D271、D425；修改 D153、D228（身-28）、D165（家庭服务器改成主机）、D182 和硬性规则 5（核-24）、D223、D265（插-38）、D255（核-13）、D303（插-18）、D355（补-19）、D452、D463（公证，插-36）、D460（补-16）。
5. `CLAUDE.md`：
   - “设计在 `docs/redesign/`……”那一段改成指向 `docs/blueprint/`（原则在第一章；书的开发必须对照原-5 到原-11）；
   - 硬性规则 5 按核-24 改写（如果用户同意）；
   - 硬性规则 6 写明第一个正式发布版是 1.1.0（如果用户同意，补-16）；
   - 硬性规则 8 按补-12 核实后的结果改写（已做）；
   - “详细设计见”一行改掉。
6. 用户的记忆文件里指向 `book.md` §0 的地方，改成指向第一章。

## 4. 以后怎么维护这套文档

- 本套文档是**唯一**的总设计。任何功能在这里找不到，就是没有定；要做，先在这里加条文（用户确认）。
- 每个阶段的详细设计写在 `docs/blueprint/stages/<阶段>-<名字>.md`。阶段做完，把“实际做法和设计不同的地方”**改回各章的条文里**，不另起一节“实际做法”（旧的 `book.md` 就是因为设计稿和实际做法并排放着，才有五十多处不一致）。
- 条文的状态标记随开发更新：`〔新增〕` 做完后改成 `〔已有〕`。
- 条文编号一经使用不重排、不复用；作废的条文留着编号，标 `〔废弃〕`。
