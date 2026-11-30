# Linux 试验（2026-11-30）

目的：看 OneDesk 能不能在 Linux 上编译、测试、跑起无界面主进程（`onedesk-devhost`），为网页版（总设计第十四章，阶段 4.5，D526）打底。分支 `claude/linux-trial-35810c`，只改了让它在 Linux 上跑通所必需的地方。

## 结论

能。内核、工作进程、主进程（含 `onedesk-devhost`）在 Linux 上都编得过；Rust 测试 999 个全过（另有 6 个本来就标了 ignore）；clippy 无警告；前端类型检查通过，前端单元测试 1394 个全过。在 Linux 上跑起 `onedesk-devhost`，从 Mac 的浏览器连上去，新建一篇笔记、保存，把 Linux 上的主进程整个停掉再起来，刷新后笔记还在。

改完后在 macOS 上跑了 `pnpm check` 的每一步，全过（前端 1394、Rust 999、clippy、插件检查、界面测试 477 过 8 跳过）。中途碰到的三次失败都和这次改动无关：工作树里 exFAT 生成的 `._*` 文件（`src-tauri/capabilities/._default.json` 让 Tauri 编不过，`crates/kernel/tests/fixtures/plugins/._*` 让工作进程测试读目录出错，删掉这些被忽略的 `._*` 文件后就好了），以及 `src-tauri` 的一个文档测试在多个会话共用的 `/Volumes/CargoTarget/target` 上撞了并发（单独重跑就过）。

桌面外皮 `src-tauri` 没在 Linux 上编（缺 GTK/WebKit 系统库，`gdk-sys` 编不过）。这是预料之中的：桌面版只做 macOS，网页版用不到它。

## 环境

- OrbStack 里的 Docker（服务端 29.8.2，arm64），镜像 `rust:1-bookworm`（Debian 12，Rust 1.100.1），容器里装了 Node 22.23.5（官方压缩包，校验过 SHA256）和 pnpm 12.10.1（corepack）。
- 用普通用户 `dev` 跑，不用 root（root 不受文件权限限制，几个测“没权限”的测试会假失败）。
- 容器用 `--init`（不然被杀的子进程没人收尸，变成僵尸进程，“进程组清理”的测试会假失败）。
- 源码复制到容器自己的盘上（`/src`），不直接挂 exFAT 上的仓库：挂进去时 Linux 能看到 macOS 的 `._*` 文件，权限也全成了 `rwx------`，会把测试搞乱。`target` 在 Docker 卷 `od-linux-target` 里，没写到仓库。
- `--network host`：devhost 只听 127.0.0.1，这样 Mac 上的浏览器能直接连到容器里的 127.0.0.1。
- `--add-host a.localhost:127.0.0.1`：见下面“环境差别”。

重做一遍的命令（Mac 上，仓库根目录）：

```bash
docker run -d --name od-linux --init --network host --add-host a.localhost:127.0.0.1 \
  -v od-linux-target:/target -v od-linux-cargo:/usr/local/cargo/registry \
  -e CARGO_TARGET_DIR=/target -e RUSTUP_TOOLCHAIN=stable rust:1-bookworm sleep infinity
# 建用户 dev，把源码（git ls-files，去掉 ._*）用 tar 拷进 /src，再：
docker exec -u dev -w /src od-linux cargo test --workspace --exclude onedesk --no-fail-fast
docker exec -u dev -w /src od-linux /target/debug/onedesk-devhost --data-dir /home/dev/od-data --port 17890 --token <口令> --plugins /src/plugins
docker exec -u dev -w /src od-linux pnpm exec vite --port 1420 --strictPort
# 浏览器打开 http://localhost:1420/workbench.html?kernel=ws%3A%2F%2F127.0.0.1%3A17890&token=<口令>
```

`RUSTUP_TOOLCHAIN=stable` 是为了绕开 `rust-toolchain.toml` 里只列了 macOS 的两个 target。

## 每一步的结果

| 步骤 | 结果 |
|---|---|
| `cargo build -p onedesk-kernel` | 一开始失败：`objc2` 只能在苹果系统上编；改完后过 |
| `cargo build -p onedesk-worker -p onedesk-host` | 又碰到几处 macOS 专用的系统调用，改完后过（含 `onedesk-devhost`、`onedesk-plugin`） |
| `cargo test --workspace --exclude onedesk` | 第一次 10 个失败；其中 6 个是环境问题（root、无 `--init`、挂载的 exFAT），换好环境后剩 2 个是测试本身假定了 macOS，改了测试后 999 个全过 |
| `cargo clippy --workspace --exclude onedesk --all-targets -D warnings` | 无警告 |
| `cargo build -p onedesk`（src-tauri） | 不过：缺 GTK/WebKit 系统库。没处理，不在范围 |
| `pnpm typecheck` | 过 |
| `pnpm test`（vitest） | 2 个失败，原因是 bash 版本不同（见下）；改测试后全过 |
| devhost + 浏览器 | 连上、新建笔记、保存、停掉主进程再启动、刷新后笔记还在 |

截图（不入库）：`test-results/screenshots/linux-1-connected.jpg`（连上 Linux 内核，空工作区）、`linux-2-saved.jpg`（保存后）、`linux-3-after-restart.jpg`（主进程重启后）。

## 改了什么

都按平台分开，macOS 上的行为不变。

1. `crates/kernel/Cargo.toml`：`keyring`、`security-framework`、`objc2`、`objc2-foundation` 挪到 `[target.'cfg(target_os = "macos")'.dependencies]`。没加任何新依赖。
2. `crates/kernel/src/secrets.rs`：`KeychainStore` 只在 macOS 上有。新加 `SecretStoreHandle::system(service)`：macOS 上是钥匙串，别的系统先用内存保管处（进程一停密钥就没了）。`from_env` 和 `onedesk-plugin` 都改用它。口令加密文件那种主机实现属于阶段 4.5，没做。
3. `crates/kernel/src/files.rs`：
   - “放进废纸篓”（`files.trash`）在非 macOS 上回 `trashUnavailable`（已有的错误码）；
   - 不覆盖的改名：macOS 用 `renameatx_np(RENAME_EXCL)`，Linux 用 `renameat2(RENAME_NOREPLACE)`，文件系统不支持时照旧退回“先看再改名”。
4. `crates/kernel/src/process.rs`：
   - 进程启动时间：macOS 照旧用 `proc_pidinfo`，Linux 读 `/proc/<pid>/stat` 第 22 项（只和同一台机器上记下的值比，单位无所谓）；
   - 取 errno 改用标准库的 `last_os_error()`（`libc::__error` 只有 macOS 有）；
   - “程序放的位置安全吗”的检查：Linux 上符号链接自身的权限永远是 777、系统也不看它，所以对链接本身只查属主；能不能改这个链接由它所在的文件夹决定，那一层照旧查。macOS 不变。
5. `crates/host/src/install.rs`：同上，errno 的取法。
6. `crates/host/src/data_dir.rs`：新加 `system_data_dir(name)`：macOS 是 `~/Library/Application Support/`，其他系统是 `$XDG_DATA_HOME`（没有就 `~/.local/share/`）。`default_data_dir` 和 `onedesk-plugin` 用它。`ONEDESK_DATA_DIR` 照旧最优先。
7. `scripts/check-arch.mjs`：测试禁用的入口加上 `SecretStoreHandle::system` 和 `system_data_dir`（它们和 `from_env`、`default_data_dir` 一样会碰真钥匙串 / 真数据目录，硬性规则 8）。
8. 测试：
   - `crates/kernel/tests/round16.rs`：`BIN/x`、`Bin/tool` 等于 `bin/` 只在不分大小写的文件系统（macOS）上成立；Linux 上它们是别的文件夹，这几条只在不分大小写时才查。`bin/tool` 照旧必须被拒。
   - `crates/kernel/src/process.rs` 的测试：`/bin/sh` 的真实路径在 Linux 上通常是 `/usr/bin/dash`，改成和 `canonicalize` 的结果比。
   - `plugins/_testing/shell-quote-bash.test.ts`：未加引号的 `${…}` 里一个空的带引号的词，bash 3.2（macOS）会丢掉，bash 5（Linux）会留下。改成先问当前的 bash 是哪种。安全性的检查（值只当数据、什么都没执行）不变。

## 环境差别（不是代码问题，记下来）

- `*.localhost` 解析：macOS 会把 `a.localhost` 解析成 127.0.0.1；Debian 容器里没有 systemd-resolved / nss-myhostname，解析不出来，两个网络测试会得到“找不到”而不是“本机地址被拒”（照样被拒，不是漏洞）。试验时用 `--add-host` 补上了。真的 Linux 服务器一般有 systemd-resolved，不会碰到。
- `docker exec` 的 umask 是 0000，所以容器里新建的文件是 666/777。这是 Docker 的默认，不是 OneDesk 的问题；正式部署时服务进程要有正常的 umask（或代码里显式给权限，见下）。

## 还没解决的

- 密钥在 Linux 上只放内存：主进程一重启就没了。网页版的主机需要自己的密钥保管处（口令加密文件之类），阶段 4.5 做。
- 在 Linux 上“删到废纸篓”不能用（回 `trashUnavailable`）。桌面 Linux 可以按 freedesktop 的规矩放进 `~/.local/share/Trash`；网页版的主机上大概要另想（例如放进工作区自己的“已删除”）。
- `src-tauri`（桌面窗口）没在 Linux 上编。要做 Linux 桌面版才需要。
- Playwright 界面测试（`pnpm e2e`）没在 Linux 上跑。
- 数据目录、钥匙串服务名、socket 路径之外，没逐个排查别的 macOS 写法（比如“在访达里显示”“用默认程序打开”这类，`open_link.rs` 等）；它们编得过，在 Linux 上可能做不了事。要做 Linux 桌面版时再逐个看。

## 只有网页版阶段才需要的

- devhost 只听 127.0.0.1、一个口令、一个数据目录；网页版要按人分工作进程、登录、HTTPS、对外监听（总设计第十四章）。
- 主机上的密钥保管处（见上）。
- 新建文件的权限不能靠 umask（多人主机上更要紧）。

## 线上试验另外查出的（主会话补记，2026-11-30）

同一天另有一个线上会话（Ubuntu 24.04，x86_64）独立做了同样的试验，分支 `claude/admiring-bardeen-xx9vfa`，没有合进 main（改的地方和本分支基本相同，本分支在 macOS 上验证过，所以用本分支）。它多跑了全套界面测试（485 个：304 过、122 本来就跳过、7 失败），查出两件本分支没碰到的：

| 问题 | 怎么处理 |
|---|---|
| **浏览器的“左滑后退”**：Linux 上的 Chromium 把触控板向左大幅滑动当成“后退”，页面离开 OneDesk。`html`/`body` 上已有 `overscroll-behavior: none`，仍然后退（`e2e/no-jitter.spec.ts` 三种宽度因此失败；关掉 Chromium 的 `OverscrollHistoryNavigation` 就过）。桌面版的 WKWebView 不受影响 | 网页版（阶段 4.5）必须防住，例如拦住横向滚到头的滚轮事件，或离开页面前提示；做完 `no-jitter` 要在普通 Chromium 下通过 |
| **“对 AI 可见”开关快速连点偶发失败**：`e2e/round19.spec.ts`，点完后 15 秒内内核里的状态没变过去，4 次失败 3 次，停在不同的一下 | 先在 Mac 上单独跑几次这个文件，看是不是只有 Linux 有；像是前一次保存没回来又点了一下、这一下丢了，若是，就是界面开关的问题 |

主会话的两个决定：
- Linux 的默认数据目录用 `$XDG_DATA_HOME/onedesk`（没有就 `~/.local/share/onedesk`），调试构建照旧带 `-dev`。
- `*.localhost` 怎么解析仍交给系统，内核不另外处理：正常的 Linux 服务器有 systemd-resolved，会解析成本机；解析不出时请求连不上，也不会放行。
