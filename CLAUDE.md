# OneDesk

OneDesk 是个人和企业日常工作的统一桌面入口：一个“内核 + 插件”的框架。内核只认识**资源、插件、视图**；所有具体功能都由插件提供。它**不是**某个具体工具（不是笔记软件、不是 HTTP 客户端），也不是中心化的 Web 服务；网页版是单位自己的主机（总设计第十四章，D526）。

## 技术栈

Tauri 2（Rust stable）· React 19 · TypeScript 7 · Vite 8 · SQLite（rusqlite）· rquickjs（插件沙箱）· ts-rs（协议类型生成）· Radix UI + 自有 CSS token · lucide 图标 · vitest · Playwright。桌面版仅 macOS 11.3+（网页版的主机跑在 Linux 上，阶段 4.5）。包管理 pnpm，Node 22（`.nvmrc`）。

总设计在 `docs/blueprint/`（从 `README.md` 读起；用户 2026-11-27 确认，D490），它是唯一的设计依据：原则在第一章，现有功能的去留在第十一章，开发顺序在第十二章。**书相关的开发必须严格遵守第一章的原-5 到原-11：书只装订，逻辑放在担当它的角色（页类型）里，加功能就是加角色，先问现实里怎么做（D487）**；每个阶段开工前先写详细设计给用户确认。`docs/redesign/` 等旧设计文档已作废，只留作历史。协议约定见 `docs/handoff/week1-protocol.md`。插件开发、测试、打包、验收见 `docs/plugins/`。第二十一轮之前的交接、验收记录、截图和技术小样已清理，需要时看标签 `v0-r21-before-cleanup`。

## 命令

```bash
pnpm start                # 启动桌面应用（tauri dev）
pnpm prototype            # 浏览器里的纯假数据原型（外观基准）
pnpm gen:types            # 由 crates/protocol 生成 TS 协议类型
pnpm typecheck / lint / test
pnpm test:rust            # cargo test --workspace
pnpm clippy               # 警告即失败
pnpm e2e                  # Playwright
pnpm plugin:check <目录>   # 检查一个插件（清单、语言、规则、测试）
pnpm plugin:pack <目录>    # 检查后打包成 dist/plugins/<id>-<版本>.odplugin
pnpm check                # 以上全部，失败不得提交
```

## 目录

| 目录 | 职责 |
|---|---|
| `crates/protocol` | 协议类型，Rust 为准；TS 生成到 `src/workbench/protocol/generated/`（不手改） |
| `crates/kernel` | 内核库（不依赖 Tauri）：工作区、写入管线、资源与树、插件沙箱与宿主接口、页面 |
| `crates/worker` | 工作进程：一个工作区一个 |
| `crates/host`、`src-tauri` | 主进程：启动和监视工作进程、转发；`src-tauri` 只是窗口外皮 |
| `src/design/` | 设计系统：`tokens.css`（唯一定义数值的地方）+ 基础组件。所有 CSS 只能放这里 |
| `src/workbench/` | 外壳界面，只经 `ProtocolClient` 工作；`protocol/mock` 是演示数据 |
| `plugins/` | 随应用打包的基础插件（`manifest.json` + `main.js` + `locales/`）；`_testing/` 是共用测试工具 |
| `plugins-external/` | 其他官方插件：在这里开发和测试，不进安装包，以 `.odplugin` 包文件发布（D456） |
| `e2e/` | Playwright 界面检查 |
| `docs/` | `blueprint/`（总设计）、`plugins/`（插件作者文档）、`book-spec/`（书的公开规范）、`decisions.md`、`handoff/`（会话交接）、`manual/`；`redesign/` 已作废 |

## 硬性规则

1. 内核（`crates/kernel`、`crates/worker`、`crates/protocol`）和主进程不得出现任何具体插件的名字、kind 或逻辑（`pnpm lint` 检查）。
2. 内置插件只通过宿主接口工作，运行在沙箱里，与外部插件同一条加载路径；插件不含 CSS/TSX，只返回视图树。
3. 界面只用设计 token 和 `src/design` 的基础组件；页面不写一次性样式，不写死颜色/像素/时长（`pnpm lint` 检查）。
4. 外壳文字放 `src/workbench/i18n/`（英语为兜底）；内核不含界面文字；插件自带语言文件。
5. 资源内容里的参数占位符，写法由插件定义。内核只认这几种通用记号：引用和嵌入（连同它参数值里按名字取环境值的 `{{名字}}`）、密钥代入、填写项位置；除此之外不解析任何内容里的写法（D490，核-24）。
6. 数据库结构变更只能新增迁移文件，不改已发布的迁移；每个迁移都有升级测试（第一个正式发布版是 1.1.0；从它起每个迁移带升级测试，用装着数据的 1.1.0 样本库，D460、D490）。
7. 密钥只在钥匙串，数据库、清单、导出文件中不得出现明文。
8. 测试只用内存库或临时目录，钥匙只放内存里的保管处；测试代码不得调用取默认数据目录和系统钥匙串的两个入口（`default_data_dir`、`SecretStoreHandle::from_env`，`pnpm lint` 检查）。调试构建的默认数据目录和钥匙串服务名都带 `-dev`，和正式的分开（D264、D305）。
9. 新依赖先在 `docs/decisions.md` 写用途、替代方案、许可证（仅 MIT/Apache-2.0/BSD/ISC/Zlib/Unicode-3.0）。
10. 接口（`crates/protocol`、清单格式、宿主接口）的变更由主会话决定，并记入 decisions.md。

## 约定

- 命名：文件 kebab-case；React 组件 PascalCase；CSS 类名 `od-` 前缀。
- 错误：内核返回 `{code, params}`，不含文字；外壳按 code 配文字（D219）。
- 测试与源码同目录：`foo.ts` ↔ `foo.test.ts`；Rust 测试在模块内 `#[cfg(test)]`。
- 提交：`<范围>: <做了什么>` + 空行 + 为什么。范围如 `kernel`、`design`、`plugin/link`、`rust`、`docs`。先 `pnpm check` 再提交。
- 改完就编译、就跑对应测试；写完 JSON 立即 `python3 -m json.tool` 校验。路径写完整绝对路径（数据目录是 `~/Library/Application Support/onedesk/`，不是 `/Library/...`）。
- 仓库在 exFAT 盘上：macOS 会生成 `._*` 文件，已被 git、vitest、Playwright 和打包忽略；不要提交它们。界面测试的截图写到 `test-results/screenshots/`，不入库。
- Rust 的编译目录只放在 `/Volumes/CargoTarget/` 下（XDisk 上的 APFS 磁盘映像，`~/.zshenv` 自动挂载）：默认是 `/Volumes/CargoTarget/target`；会话需要自己单独的编译目录时，建在 `/Volumes/CargoTarget/<名字>`，用完删掉。不得放在内置盘上（`~/Library/Caches`、临时目录、会话的草稿目录都不行）：一个编译目录能涨到近 20G，内置盘已多次被占满。没挂上时先 `hdiutil attach /Volumes/XDisk/CargoTarget.sparseimage`，见 `docs/blueprint/stages/README.md` 第 1.3 节。
- 多会话：一个文件同一时间只有一个写入者；会话间只通过 `docs/handoff/` 交流；范围外的问题记到 `docs/handoff/todo.md`。

总设计见 [docs/blueprint/README.md](docs/blueprint/README.md)，所有决定见 [docs/decisions.md](docs/decisions.md)。
