# 阶段 0：内核文件按职责拆开——对照表

> 依据：[第三章](../03-kernel.md) 核-6；进度表见 [0-check-and-tidy.md](0-check-and-tidy.md) 第 12 项。
> 这一页记“哪个函数、类型、常量、测试从哪里搬到了哪里”。行号是搬之前的文件（提交 `e52c07a`）里的行号。
> 只搬不改：函数体、签名、注释、测试原样；改动只有 `use`、模块路径、分派里的引用，以及下面 §3 列出的几处可见性。

## 1. 新文件一览

| 新文件（`crates/kernel/src/`） | 里面是什么 | 从哪里来 |
|---|---|---|
| `dispatch.rs` | 两组协议方法的分派表：方法名 → 回答它的函数（`handle2`、`handle5`、`METHODS5`）。这里不实现任何东西 | `round2.rs`、`transfer.rs` |
| `env_params.rs` | 参数和环境 | `round2.rs` |
| `workspace_config.rs` | 工作区配置（配置节点上的参数） | `round2.rs` |
| `history.rs` | 资源的历史和按字段恢复 | `round2.rs` |
| `trash.rs` | 回收站：列出、放回、彻底删除 | `round2.rs` |
| `resource_meta.rs` | 收藏、最近使用（`resource_meta` 表） | `round2.rs` |
| `search.rs` | 文字搜索：搜索词的条件、`search.query`、带排序的搜索（候选、打分、摘录） | `round2.rs`、`round18.rs` |
| `audit_query.rs` | 审计的查询（写审计在管线里） | `round2.rs` |
| `result_actions.rs` | 结果区动作，以及被点的那个动作读结果（`host.runs.read`） | `round18.rs` |
| `assist.rs` | AI 辅助：谁是提供者，它能读什么（页面的字段、嵌入的文字、最近一次结果） | `round18.rs`、`runs.rs` |
| `artifacts.rs` | 运行产物（`host.runs.saveArtifact` 等） | `round18.rs` |
| `interfaces.rs` | 插件接口（`host.interfaces`）：谁实现了、实现者的资源、经接口调用 | `round18.rs` |
| `page_events.rs` | 页面事件 | `runs.rs` |
| `plugin_settings.rs` | 插件的开关和设置、插件页显示的内容（`plugin.get`） | `runs.rs` |
| `palette.rs` | 命令面板 | `runs.rs` |
| `computed_trees.rs` | 算出来而不是存着的树：插件树、运行树 | `runs.rs` |
| `ref_queries.rs` | 引用查询：出引用、入引用、输入时的建议、改写标记 | `transfer.rs` |
| `embed.rs` | 嵌入（`resource.embed`、`resource.embedAct`）和调用结果的缓存 | `transfer.rs` |
| `workspace_transfer.rs` | 整个工作区导出成文件夹、导入；数据目录之外的路径 | `transfer.rs` |
| `run_export.rs` | 运行结果导出成 CSV | `transfer.rs` |
| `install_requests.rs` | 插件请求安装另一个插件（原 `install.rs` 去掉时间预算） | `install.rs` |
| `time_budget.rs` | 一次调用在等待时暂停的时间预算（`Hold`） | `install.rs` |
| `ai_tools.rs` | AI 操作者的工具后端（原 `mcp.rs`；它不是 MCP 协议的实现） | `mcp.rs` |

`round2.rs`、`round18.rs`、`transfer.rs`、`install.rs`、`mcp.rs` 不再存在；`runs.rs` 只剩运行（1626 行 → 约 1010 行）。

主进程里同时改名的：`crates/host/src/external.rs` → `open_link.rs`（它做的是用系统浏览器打开链接）；`crates/host/src/process_groups.rs` 删除（和内核 `process.rs` 里的重复，合成一份，测试搬到 `process.rs`，见核-20）。

## 2. 逐段对照

### `round2.rs`

| 原文件 | 原行号 | 内容 | 新文件 |
|---|---|---|---|
| `round2.rs` | 17–19 | `to_value`：把返回值转成 JSON（`round2.rs`、`runs.rs`、`transfer.rs` 里三份一样的私有函数合成这一份） | `util.rs` |
| `round2.rs` | 21–56 | `text`、`fields_of`：把一份快照展开成“字段 → 文字” | `history.rs` |
| `round2.rs` | 58–87 | `search_words`：搜索词变成 SQL 条件 | `search.rs` |
| `round2.rs` | 90–143 | `handle2`：第 2 组协议方法的分派 | `dispatch.rs` |
| `round2.rs` | 147–291 | 参数和环境：`param_node`、`param_command`、`param_rename`、`display_of`、`env_view`、`env_options`、`resolve_param` | `env_params.rs` |
| `round2.rs` | 295–344 | 工作区配置：`config_holder`、`config_param`、`get_config`、`set_config` | `workspace_config.rs` |
| `round2.rs` | 348–472 | 历史和恢复：`history`、`restore_entry` | `history.rs` |
| `round2.rs` | 476–514 | 回收站：`list_deleted`、`undelete`、`purge`、`deleted_row` | `trash.rs` |
| `round2.rs` | 516–526 | 收藏和“用过一次”：`set_favorite`、`touch` | `resource_meta.rs` |
| `round2.rs` | 530–608 | `search.query`：`search`、`search_hit` | `search.rs` |
| `round2.rs` | 612–730 | 审计查询：`audit_list`、`audit_facets` | `audit_query.rs` |

### `round18.rs`

| 原文件 | 原行号 | 内容 | 新文件 |
|---|---|---|---|
| `round18.rs` | 16–18 | 常量 `SEARCH_MAX_WORDS`、`SEARCH_MAX_CANDIDATES` | `search.rs` |
| `round18.rs` | 19–21 | 常量 `ARTIFACT_NAME_MAX`、`ARTIFACT_MAX_BYTES` | `artifacts.rs` |
| `round18.rs` | 22–23 | 常量 `SNIPPET_SIDE` | `search.rs` |
| `round18.rs` | 25–33 | `output_type_of`：一次运行的输出类型 | `result_actions.rs` |
| `round18.rs` | 35、42–44 | `usable_result`（第 35 行是它的文档注释，原来错放在别的常量上面，搬时放回它头上） | `result_actions.rs` |
| `round18.rs` | 36–37 | 常量 `MAX_EMBEDS_READ` | `assist.rs` |
| `round18.rs` | 39–40 | 常量 `LATEST_ROWS` | `assist.rs` |
| `round18.rs` | 49–139 | 结果区动作：`result_actions`、`check_result_run`、`host_runs_read` | `result_actions.rs` |
| `round18.rs` | 143–286 | AI 辅助读取：`host_pages_fields`、`embedded_texts`、`host_runs_latest`、`assist_reader`、`ai_readable` | `assist.rs` |
| `round18.rs` | 290–369 | 运行产物：`host_artifacts` | `artifacts.rs` |
| `round18.rs` | 373–504 | 插件接口：`implementers`、`host_interfaces`、`interface_call`、`expand_implements` | `interfaces.rs` |
| `round18.rs` | 508–539 | `search_candidates`：带排序的搜索的候选 | `search.rs` |
| `round18.rs` | 542–603 | `Candidate`、`query_words`、`rank`、`snippet_of` | `search.rs` |
| `round18.rs` | 609–633 | 测试：`name_hits_and_frequency_rank_first`、`without_relevance_the_order_is_by_name` | `search.rs` |
| `round18.rs` | 635–642 | 测试：`interface_names`（它测的是 `manifest.rs` 的 `valid_interface`，接到那边测试模块的末尾） | `manifest.rs` |

### `runs.rs`

| 原文件 | 原行号 | 内容 | 新文件 |
|---|---|---|---|
| `runs.rs` | 1–26、30–39、42–69、74–88、109–341、361–975、1548–1626 | 运行本身：`METHODS`、上限常量、`json_size`、`ActiveRun`、`run_error`、`ActionOut`、`check_output`、`handle3`（第 3 组方法的分派）、`run_start` … `run_render`、`command3`、`err_p_detail` | `runs.rs`（留在原处） |
| `runs.rs` | 27–28 | 常量 `ASSIST_COMMAND` | `assist.rs` |
| `runs.rs` | 40–41 | 常量 `MAX_SETTING_BYTES` | `plugin_settings.rs` |
| `runs.rs` | 70–72 | `to_value`（和 `round2.rs` 那份一样） | 删掉，用 `util.rs` 的那一份 |
| `runs.rs` | 89–107 | 常量 `MAX_EVENT_PARAMS`、`MAX_EVENT_PARAM_BYTES`，`check_event_params` | `page_events.rs` |
| `runs.rs` | 342–359 | 谁是 AI 辅助的提供者：`assist_plugin`、`assist_provider` | `assist.rs` |
| `runs.rs` | 979–1138 | 页面事件：`page_event`、`editable_fields`、`page_protected`、`page_owner` | `page_events.rs` |
| `runs.rs` | 1142–1341 | 插件的开关和设置：`setting_kinds`、`setting_options`、`setting_value`、`plugin_trees`、`set_enabled`、`set_setting`、`plugin_detail`、`rejected_for` | `plugin_settings.rs` |
| `runs.rs` | 1345–1388 | 命令面板：`palette` | `palette.rs` |
| `runs.rs` | 1392–1547 | 计算出来的树：`plugins_tree_page`、`plugin_node`、`runs_tree` | `computed_trees.rs` |

### `transfer.rs`

| 原文件 | 原行号 | 内容 | 新文件 |
|---|---|---|---|
| `transfer.rs` | 21–22 | `METHODS`（改名 `METHODS5`）：第 5 组里由 `handle5` 回答的方法名 | `dispatch.rs` |
| `transfer.rs` | 24–25 | 常量 `EXPORT_FORMAT`、`EXPORT_VERSION` | `workspace_transfer.rs` |
| `transfer.rs` | 27–29 | `to_value`（和 `round2.rs` 那份一样） | 删掉，用 `util.rs` 的那一份 |
| `transfer.rs` | 31–39 | `db_err`、`write_failed` | `workspace_transfer.rs` |
| `transfer.rs` | 41–362 | 导出文件的格式（`ExportWorkspace`…`ExportResource`、`pretty`、`parse_json_text`）、导入计划（`GroupChoice`、`ParentChoice`、`ImportItem`、`ImportPlan`、`unique_name`）、写入一侧的 `Tx::import` | `workspace_transfer.rs` |
| `transfer.rs` | 364–406 | 导入的上限、`Analysis`、`Decision`、`valid_body` | `workspace_transfer.rs` |
| `transfer.rs` | 408–444 | 嵌入的上限常量、`EmbedCache` | `embed.rs` |
| `transfer.rs` | 446、454–467 | `mark_of`（第 446 行是它的文档注释，原来错放在 `call_of` 的注释上面，搬时放回它头上） | `ref_queries.rs` |
| `transfer.rs` | 447–452 | `call_of` | `ref_queries.rs` |
| `transfer.rs` | 470–503 | `handle5`：第 5 组协议方法的分派 | `dispatch.rs` |
| `transfer.rs` | 507–532 | `named`、`ref_target`、`field_label`、`visible_row` | `ref_queries.rs` |
| `transfer.rs` | 534–561 | `fill_env` | `embed.rs` |
| `transfer.rs` | 563–786 | 嵌入：`resource_embed`、`check_embed_view`、`resource_embed_act` | `embed.rs` |
| `transfer.rs` | 788–911 | 引用查询：`refs_suggest`、`refs_rewrite`、`refs_outgoing`、`refs_incoming`、`display_row` | `ref_queries.rs` |
| `transfer.rs` | 915–947 | 路径：`data_roots`、`outside_path` | `workspace_transfer.rs` |
| `transfer.rs` | 951–1129 | 导出：`export`、`refused`、`export_files` | `workspace_transfer.rs` |
| `transfer.rs` | 1133–1531 | 导入：`read_export`、`import_tree`、`decide`、`analyze`、`skips`、`import_preview`、`import` | `workspace_transfer.rs` |
| `transfer.rs` | 1535–1595 | 运行结果导出：`run_export` | `run_export.rs` |
| `transfer.rs` | 1598–1615 | `csv_field`、`cell_text` | `run_export.rs` |
| `transfer.rs` | 1617–1637 | `depth_first` | `workspace_transfer.rs` |
| `transfer.rs` | 1643–1653 | 测试：`csv_fields_are_quoted_only_when_needed` | `run_export.rs` |
| `transfer.rs` | 1655–1666 | 测试：`pretty_sorts_keys_at_every_level` | `workspace_transfer.rs` |

### `install.rs`

| 原文件 | 原行号 | 内容 | 新文件 |
|---|---|---|---|
| `install.rs` | 1–43、150–355 | 插件请求安装另一个插件：`REQUEST_TTL`、`REQUEST_COOLDOWN`、`GONE_DISABLED`、`Pending`、`Requests`、`Withdraw`、`METHODS`、`handle7`、`host_plugins`、`request_folder`、`request_install`、`install_requests`、`answer_install_request`、`drop_install_request` | `install_requests.rs`（整个文件改名） |
| `install.rs` | 44–148 | `Hold`、`HoldState`、`MAX_WAIT_PAUSE`、`HoldGuard`：一次调用等待时暂停的时间预算 | `time_budget.rs` |
| `install.rs` | 356–360 | `is_package_file` | 搬到 `util.rs`（和主进程 `unpack.rs` 的那份合成一份，见核-20） |
| `install.rs` | 366–393 | 测试：`waits_for_programs_count_once_and_at_most_the_cap` | `time_budget.rs` |

### `mcp.rs`

| 原文件 | 原行号 | 内容 | 新文件 |
|---|---|---|---|
| `mcp.rs` | 1–1257 | AI 操作者的工具后端：通用工具、清单里的 `aiTools`、限流、审计（整个文件，内容不动，只改了文件头里“四个通用工具”的过时说法） | `ai_tools.rs`（整个文件改名） |

没有列出的行：各原文件的文件头（`//!` 说明和 `use`，新文件各有自己的）、`impl Inner {` 和它的收尾、分节用的注释行（`/* ---- parameters */` 这类，现在由文件名表达）、`#[cfg(test)] mod tests { use super::*; … }` 的外壳（测试本身都在表里）。

## 3. 因为换了文件而必须改的地方

**可见性**（私有 → `pub(crate)`；原因都是“调用它的代码现在在另一个文件里”）

| 名字 | 现在在 | 谁在别的文件里用它 |
|---|---|---|
| `to_value` | `util.rs` | `dispatch.rs`、`runs.rs`、`page_events.rs`、`embed.rs`、`workspace_transfer.rs`；`kernel.rs`、`versions.rs` 里另外两份一样的私有函数也删了，用这一份 |
| `Inner::get_config`、`Inner::set_config` | `workspace_config.rs` | `dispatch.rs`（`handle2`） |
| `Inner::restore_entry` | `history.rs` | `dispatch.rs`（`handle2`） |
| `Inner::search` | `search.rs` | `dispatch.rs`（`handle2`） |
| `Inner::audit_list`、`Inner::audit_facets` | `audit_query.rs` | `dispatch.rs`（`handle2`） |
| `usable_result` | `result_actions.rs` | `assist.rs`（`host_runs_latest`） |
| `Inner::page_event` | `page_events.rs` | `runs.rs`（`handle3`） |
| `Inner::set_setting` | `plugin_settings.rs` | `runs.rs`（`handle3`） |
| `err_p_detail` | `runs.rs` | `page_events.rs` |
| `Inner::named`、`Inner::visible_row` | `ref_queries.rs` | `workspace_transfer.rs`（`named`）、`embed.rs`（`visible_row`） |
| `Inner::outside_path`、`Inner::refused`、`write_failed` | `workspace_transfer.rs` | `run_export.rs` |

模块本身的可见性：原来 `pub mod transfer`、`pub mod mcp` 是公开的（没有别的 crate 用到）；现在 `workspace_transfer`、`ai_tools` 仍公开，其余新模块都是私有的。`lib.rs` 的 `pub use` 没有变。

**名字和路径**

| 原来 | 现在 | 为什么 |
|---|---|---|
| `crate::transfer::METHODS` | `crate::dispatch::METHODS5` | 和 `handle5` 一起进了分派文件；那个文件里还有 `handle2`，不带编号看不出是哪一组 |
| `handle5` 里的 `M::…` | `M5::…` | `dispatch.rs` 里 `M` 已经是第 2 组方法名的别名 |
| `crate::round2::search_words`、`crate::round18::{query_words, rank}` | `crate::search::…` | 模块改名 |
| `crate::round18::ARTIFACT_MAX_BYTES` | `crate::artifacts::ARTIFACT_MAX_BYTES` | 模块改名 |
| `crate::transfer::{MAX_EMBED_ARGS, EmbedCache}` | `crate::embed::…` | 模块改名 |
| `crate::transfer::ImportPlan` | `crate::workspace_transfer::ImportPlan` | 模块改名 |
| `crate::install::{Hold, MAX_WAIT_PAUSE}` | `crate::time_budget::…` | 模块改名 |
| `crate::install::…`（其余） | `crate::install_requests::…` | 模块改名 |
| `crate::mcp::…` | `crate::ai_tools::…` | 模块改名（`Inner` 上的字段名 `mcp`、协议里的 `mcp.*` 方法名、参数名 `mcp.enabled` 等都没有动） |
| `onedesk_host::external::…` | `onedesk_host::open_link::…` | 模块改名（`src-tauri` 里一处） |

**顺手改对的注释**

- `round18.rs` 第 35 行、`transfer.rs` 第 446 行：两句文档注释原来错放在别的条目上面，搬的时候放回它们说的那个函数头上（`usable_result`、`mark_of`）。
- `ai_tools.rs` 文件头：“four general ones” → “seven general ones”（`general_tools` 里是 7 个）。
- `carry.rs` 文件头：“at most 1 hour” → “at most 2 hours”（`MAX_TIMEOUT_MS` 是 2 小时）；提到 `transfer.rs` 的地方改成 `workspace_transfer.rs`。
- `runs.rs` 文件头改成只说运行。
- `round18.rs` 里的测试 `interface_names` 测的是 `manifest.rs` 的 `valid_interface`，搬到了 `manifest.rs` 的测试模块末尾。

## 4. 没有拆的

- `handle3`、`command3` 留在 `runs.rs`：它们是第 3 组方法和命令的分派，里面一半是运行；页面事件、插件设置、命令面板的那几行只是转给新文件里的函数。要拆就得把一个函数切成几个，超出“只搬”。
- `pipeline.rs`、`reach.rs` 里和搜索有关的部分（写搜索索引、宿主接口的搜索）没有动：它们不在这次列的文件里，分别属于写入管线和宿主接口。

## 5. 同一次做的：重复的实现各留一份（核-20）、`.tmp` 的清理（核-21）

| 重复的东西 | 留下的那一份 | 原来两份的差别 |
|---|---|---|
| 孤儿进程组清理 `cleanup_recorded` | 内核 `process.rs`；主进程的 `process_groups.rs` 删除，四个测试搬进 `process.rs` | 记录里的组号超出 32 位整数时，内核那份截断后照用，主进程那份跳过这一行。留下的按主进程的写法（跳过） |
| 工作区信息文件的结构 | 内核 `workspace.rs` 的 `WorkspaceFile`（加了 `window`，`WindowBounds` 也搬到这里）；主进程的 `InfoFile` 只是它的别名 | 内核那份没有 `window`，每次打开工作区重写文件时把它丢掉，主进程再补回去。现在内核原样带过去；`window` 读不懂时当作没有，不让整份文件作废 |
| 判断是不是插件包文件 `is_package_file` | 内核 `util.rs`（连同扩展名常量 `PACKAGE_EXTENSION`）；主进程 `unpack.rs` 转出它 | 内核那份跟着符号链接走（`is_file`），主进程那份不跟（`symlink_metadata`）。留下的不跟。内核调用处传进来的路径已经解析过链接，所以结果不变 |
| 内置插件目录 | 主进程 `plugins.rs` 的 `bundled_dir_or`；`src-tauri` 只把“调试版用检出目录的 `plugins/`”作为参数传进去 | 环境变量 `ONEDESK_BUILTIN_PLUGINS` 是空字符串时，`src-tauri` 那份当作一个（不存在的）目录，结果是不装内置插件；主进程那份当作没设。留下的当作没设 |
| 套接字路径太长时退到 `/tmp` | 主进程新文件 `socket_path.rs`（`short_path`、`MAX_PATH`）；主进程的工作进程套接字、`onedesk-mcp` 的工作进程套接字、MCP 套接字都用它 | 三处算法相同，只是文件名不同 |
| 生成编号 | 内核 `util::new_id`；主进程 `workspaces.rs` 转出它（`now_ms` 同样） | 主进程那份读 `/dev/urandom`，内核那份用标准库带随机种子的哈希。`new_id` 本身没有改，换随机源是阶段 1 的事（核-11） |

`plugins/.tmp/` 的残留：主进程启动时调用 `install::clean_tmp`，删掉其中名字里的进程号已经不在运行的条目（`<id>-<版本>-<进程号>`、`unpacked-<进程号>-<序号>`）和认不出的条目；进程还在的（自己、另一个实例、`onedesk-mcp`）不动。`trash/workspaces/`、`plugins/.removed/` 没有动。
