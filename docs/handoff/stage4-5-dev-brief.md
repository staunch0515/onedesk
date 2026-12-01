# 交接：阶段 4.5（网页版和接 jabiz）的开发

> 写给开发阶段 4.5 的新会话。来自写设计的会话（阶段 4 开发 + 4.5 设计，2026-12-01）。开工时间由父会话问用户：按路线图在阶段 4 两周试用之后，用户也可以说提前。
> 阶段 4 两周以后的量数和收尾（含装好 Xcode 后的 iOS 检查、`stages/README.md` 里阶段 4 那两行）仍由原来的会话负责，**不在这份交接里**。

## 1. 设计在哪、定了什么

- 设计：[`docs/blueprint/stages/4-5-web.md`](../blueprint/stages/4-5-web.md)。它是唯一的依据；和它不一样的地方，先写进它（或问用户），不要在代码里自己另定。
- 总设计：第十四章（网-1 到网-34），第八章 §6（共-35 到共-38），第六章（身份），第三章核-13、核-14。
- 已经确认的（用户 2026-12-01）：
  - §0.3 网页版默认关掉“跑程序”和“授权文件夹”，管理员能打开；
  - §0.4 加 rustls 等新依赖（D538 已生效：`rustls`、`tokio-rustls`、`rustls-native-certs`、`rustls-pemfile`、后端 `ring`；`landlock`；`argon2` 只在有人设口令时用）；
  - §0.5 HTTPS 交给前面的反向代理，主机程序只在本机上听；自己做 HTTPS 是可选设置；
  - §0.6 的开关（门禁名单、隔离强度、钥匙文件怎么开、拿身份的三条路、闲置时间）不用用户再定；
  - §2 五处照改，第 5 处补了浏览器清数据的应对（D539，第八、十四章已改）。
- 和 jabiz 的接口已经两边定稿：[`jabiz-console-api.md`](jabiz-console-api.md) §6、§8、§9（分页、排序、筛选、导出的写法；二次验证先接 TOTP；页面描述的三种页）。jabiz 特有的规矩在 [`web-and-external-systems.md`](web-and-external-systems.md) B 部分，只进 jabiz 连接器，不进内核。

## 2. 还没定的两项，和定下来之前能先做的

| 没定的 | 卡住哪几步 |
|---|---|
| §0.1 哪台服务器、网址（推荐 `desk.staging.quizbuks.com`，要和 jabiz 同一个主域名）、管理员（推荐用户本人）。用户要告诉：staging 的主域名、那台机器能不能再装服务、谁有登录权限 | a7（装到服务器、4.5a 的“做完”）；告诉 jabiz 会话 OneDesk 的来源，加进 `passkeys.origins` |
| §0.2 staging 上的两个 jabiz 测试账号（甲：管理员、绑 TOTP；乙：部分权限），测试数据带固定标记（如 `ODTEST`）。可以请 jabiz 会话经 `docs/handoff/` 准备 | c1、c2 在 staging 上的验收（网-34 也允许连**本机**的 jabiz 测试环境，用户机器上有 `~/quizbuks`，是不是 jabiz 的仓库没核实） |

不卡的（设计 §17 的步骤表）：

- **a1 到 a6**：rustls、钥匙文件、`onedesk-server`、登录、Landlock 和主机策略、外壳的网页形态。全在本机做，Linux 部分在 Docker 里跑（§3 的做法）。
- **b1 到 b3**：外部会话、登录方式、二次验证、`ephemeral`、服务器分页的表格、连接 0.2.0、待办插件、旧管理页。用测试里起的**假外部系统**（本机 HTTP 服务）验，不需要 jabiz。
- **c 的代码**可以先写，对着 `jabiz-console-api.md` 的格式和假数据测；只有最后在 staging 上的验收等 §0.2。

顺序建议：a1 → a2 → a3 → a4 → a5 → a6，然后 b，再 c；a7 等 §0.1 一到就插进去。

## 3. linux-trial 分支（参考，只读）

- 分支 `refs/heads/claude/linux-trial-35810c`，提交 `6e37c97`；worktree 在 `.claude/worktrees/linux-trial-35810c`。用 `git log`、`git show` 看，**不要合并、不要改**。它的改动已经在阶段 4 第 9 步以平台层的形式进了 `main`（`crates/kernel/src/platform/`）。
- 记录：[`linux-trial.md`](linux-trial.md)。要点（设计 §4 已照录并注明出处）：
  - 在 Linux 上跑测试的做法：OrbStack 的 Docker，`rust:1-bookworm`，**普通用户**（root 让“没权限”的测试假失败）、`--init`（不然僵尸进程让进程组清理的测试假失败）、源码用 `git ls-files` 去掉 `._*` 后 tar 进容器（不要挂 exFAT 的仓库）、`--add-host a.localhost:127.0.0.1`、`RUSTUP_TOOLCHAIN=stable`（绕开 `rust-toolchain.toml` 只列了 macOS）。命令在那份记录里。
  - 密钥在 Linux 上只放内存 → 设计 §6 的钥匙文件。
  - 废纸篓在 Linux 上不能用 → 设计 §7.3（放进这个人的 `files/.已删除/`）。
  - 新建文件的权限不能靠 umask → 设计 §7.2。
  - Linux 的 Chromium 左滑后退（`e2e/no-jitter.spec.ts` 失败）→ 设计 §8.3，必须在普通 Chromium 下通过。
  - “对 AI 可见”开关快速连点偶发失败（`e2e/round19.spec.ts`）→ a1 先在 Mac 上单独重跑几次，看是不是只有 Linux。
  - Playwright 还没在 Linux 上整套跑过 → 设计 §16 要求跑。
  - 另一个线上会话的分支 `claude/admiring-bardeen-xx9vfa` 做过同样的试验，没合进 main，只作参考。

## 4. 阶段 4 留下、和 4.5 相关的

都在 [`todo.md`](todo.md) 或 D535 里：

- **Linux 检查不带 `network`**（D535）：TLS 走 OpenSSL，从 Mac 交叉编译不过。a1 换成 rustls 以后，把 `scripts/check-kernel-targets.sh` 里 Linux 那一行的特性加上 `network`，并删掉 todo 里这一条和 D535 里的说明（D538 已写明）。
- **Linux 上没有钥匙串时密钥放内存**（D535 第 5 条）：主机上换成设计 §6 的 `FileStore`。
- **平台层**：`crates/kernel/src/platform/linux.rs` 的 `keychain()` 现在返回 `None`；系统调用只许在 `platform/` 里（`pnpm lint` 查，核-15）。
- **Cargo 特性**：`server` 汇总（D535）。网页版的工作进程用它；`files`、`process` 的宿主接口按设计 §7.3 由**主机策略**在运行时关，不是再编一个特性。
- **插件沙箱偶发崩溃**（todo §3，QuickJS 的 `JS_REF_COUNT` 断言）：多人主机上一个工作进程崩了只影响一个人，但要留意出现的频率。

## 5. 这个仓库里容易踩的

- 先读 `CLAUDE.md` 的硬性规则；内核和主机程序里不许出现 jabiz 或任何插件的名字（`pnpm lint`）。
- 每一步 `pnpm check` 过了再提交，不推送；提交只放自己的文件，别提交 `._*`。
- 仓库在 exFAT 盘上，编译目录在 `/Volumes/CargoTarget/target`（几个会话共用）。Cargo 有时用旧的内核编译结果：跑 `pnpm check` 前先 `cargo clean -p onedesk-kernel`。
- 界面测试的端口 1421 被占时用 `E2E_PORT=1431`。界面测试截图写到 `test-results/screenshots/`，不入库。
- `scripts/build-app.sh` 已经在签名前删掉 `._*`（2a35c5b），打包出来的 app 复制以后不用重签。
- 协议变更由 `crates/protocol` 生成 TS（`pnpm gen:types`），记 decisions.md（阶段 5 的开发正在用 D543 往后的号，以 decisions.md 的末尾为准）。
- 汇报给用户用大白话，做完一整块再说；要用户试的东西写到按哪个按钮。做完一块向父会话（`local_4f76c92d-6a70-4060-95ab-0d125fa082a4`）汇报。
