# claude/admiring-bardeen-xx9vfa：OneDesk 在 Linux 上的试验（2026-11-30）

目标：试出 OneDesk 能不能在 Linux 上编译、测试、运行无界面主进程（`onedesk-devhost`），把挡路的地方修到能跑通。
不做网页版本身（多人登录、HTTPS、口令加密的钥匙文件）。分支：`claude/admiring-bardeen-xx9vfa`，从 main（`b041f19`）开始，未合进 main。

## 环境

| 项 | 值 |
|---|---|
| 系统 | Ubuntu 24.04.5 LTS，x86_64，内核 6.18（云端容器，以 root 运行） |
| Rust | `rustc 1.100.1 (20ddd0171 2026-11-25)`、`cargo 1.100.1`（`rust-toolchain.toml` 的 stable；rustup 顺带下载了清单里的两个 apple-darwin 目标，无害） |
| Node / pnpm | Node v22.23.5、pnpm 12.10.1（容器里已有，没有另装） |
| 浏览器 | 容器预装的 Chromium（Playwright 1.59 的构建 1243）；项目锁定 `@playwright/test` 1.65，它要的构建 1254 没有，见第 4 步 |
| bash | GNU bash 5.2.21（macOS 自带的是 3.2，见第 5 步） |

只装了一个系统包：`sqlite3` 命令行工具（`apt-get install sqlite3`，3.45.1），因为 `e2e/round19.spec.ts` 用它直接查审计表。没有加任何项目依赖；`Cargo.lock` 没有变化。

## 每一步的结果

### 1–2. 编译

- `cargo build -p onedesk-kernel`：**失败**，`objc2` only works on Apple platforms。原因是 `crates/kernel/Cargo.toml` 里 `keyring`（apple-native）、`security-framework`、`objc2`、`objc2-foundation` 都是无条件依赖。
- 改成只在 macOS 上依赖后，下一批错误是只有 macOS 的 libc 调用：`proc_pidinfo`/`proc_bsdinfo`（取进程开始时间）、`renameatx_np`/`RENAME_EXCL`（不覆盖的改名）、`__error()`（取 errno，内核 `process.rs` 和主进程 `install.rs` 各一处）。
- 按平台分开后：`cargo build -p onedesk-kernel -p onedesk-worker -p onedesk-host` **成功**（含 `onedesk-devhost`、`onedesk-plugin`、`onedesk-worker`）。
- `src-tauri`（`onedesk` 包）：**排除在这次范围外**。Linux 上 Tauri 要 GTK 3 / WebKitGTK 的系统库（首个报错：`gdk-sys` 找不到 `gdk-3.0`）。桌面版仅 macOS，网页版也不用它，所以没去装这些库。后面所有 `cargo` 命令都带 `--exclude onedesk`。

### 2. `cargo test --workspace --exclude onedesk`

第一次跑：6 个失败，都不是内核在 Linux 上的毛病，而是测试或检查里写死了 macOS 的情况：

| 测试 | 原因 | 处理 |
|---|---|---|
| `process::search_tests::round17_home_paths_…` | `safe_location("/bin/sh")` 在 Ubuntu 上是 `None`：`/bin` 本身是指向 `usr/bin` 的链接，Linux 上链接自己的权限位永远是 `rwxrwxrwx`，被当成“别人可写” | 代码修正（见下），测试改为比较 `/bin/sh` 的真实路径（macOS 上就是 `/bin/sh`，不变） |
| `process::cleanup_tests::ends_a_group_whose_leader_is_gone…` | 成员进程已被杀死，但容器的 1 号进程不回收孤儿，留下僵尸，`kill(pid, 0)` 仍返回成功 | 测试里“已结束”的判断接受 Linux 上的僵尸状态（`/proc/<pid>/stat` 为 `Z`）；macOS 上先看 `kill`，不变 |
| `round16::review16_18_own_folder_case_links_and_dotdot` | 假定磁盘不分大小写（macOS 默认 APFS、exFAT）；Linux ext4 分大小写，`BIN/` 是另一个不存在的文件夹，返回 `notFound` | 测试先看这个卷是否不分大小写，是就照原样断言，否则断言 `notFound` |
| `round4::network_allow_lists_…`、`round8::each_end_refuses_by_its_own_rules` | 假定系统解析器把 `a.localhost` 解析为 127.0.0.1（macOS 会；Linux 要 systemd-resolved 或 `/etc/hosts`，这个容器是 `files dns`，解析不出） | 只在 `a.localhost` 真的解析到回环地址时断言 `localAddress`（macOS 上照旧断言）。另外在本容器的 `/etc/hosts` 临时加上 `127.0.0.1 a.localhost` 跑了一遍，**内核在 Linux 上确实拒绝了**（两个测试都通过），之后恢复了 `/etc/hosts` |
| `files::tests::round17_trash_errors_say_what_happened` | 本容器以 root 运行，root 不受文件权限限制，“打不开的废纸篓文件夹”打得开 | **没改**。把内核单元测试的可执行文件交给普通用户 `tester` 运行：112 通过、0 失败 |

修完后：除上面那个 root 才会失败的测试外，全部通过（以 root 跑，合计约 990 个测试通过；`round4`、`round8`、`round16` 也在加了 hosts 条目的情况下各跑过一遍）。

### 3. 按平台分开的地方（改了什么）

macOS 走的都是原来的代码，只是外面加了平台条件；Linux 走新加的分支。

- `crates/kernel/Cargo.toml`：`keyring`、`security-framework`、`objc2`、`objc2-foundation` 移到 `[target.'cfg(target_os = "macos")'.dependencies]`。
- `crates/kernel/src/secrets.rs`：`KeychainStore` 只在 macOS 上有。`SecretStoreHandle::from_env()` 在 macOS 上照旧用钥匙串（含 `ONEDESK_KEYCHAIN_SERVICE`）；在其他平台上用内存保管处（进程结束就没了）。`ONEDESK_SECRET_STORE=memory` 两边都照旧。
- `crates/kernel/src/files.rs`：
  - `trash_system`（`NSFileManager trashItemAtURL:`）只在 macOS 上有；其他平台上 `files.trash` 不带测试文件夹时拒绝，返回 `invalid/trashUnavailable`，什么都不移动。
  - `rename_excl`：macOS 用 `renameatx_np(RENAME_EXCL)`；Linux 用 `renameat2(RENAME_NOREPLACE)`。文件系统不支持时（Linux 上是 `EINVAL`）走原来那个“先看再改名”的退路。
- `crates/kernel/src/process.rs`：
  - `start_time`：macOS 用 `proc_pidinfo`；Linux 读 `/proc/<pid>/stat` 第 22 项（开机后的时钟滴答数），返回 `(ticks, 0)`。这个值只拿来和自己记下的值比，单位不同没关系。
  - `group_exists`：macOS 用 `*libc::__error()`；其他平台用 `std::io::Error::last_os_error()` 取 errno。
  - `safe_location`：对“写出来的那条路径”的检查拆成 `safe_named`。macOS 等于原来的 `safe_entry`；Linux 上遇到链接只看属主（属主是 root 或自己），因为 Linux 的链接权限位永远是 777、访问时也不看它；放链接的那些文件夹照常检查。
- `crates/host/src/install.rs`：`process_alive` 取 errno 的方法同上。
- `crates/host/src/data_dir.rs`：`default_data_dir()` 在 macOS 上不变（`~/Library/Application Support/onedesk[-dev]`）；其他平台用 `$XDG_DATA_HOME/onedesk[-dev]`（要求是绝对路径），否则 `~/.local/share/onedesk[-dev]`。`ONEDESK_DATA_DIR` 仍然最优先。用一个临时小程序（不在仓库里）试过四种情况，结果都对。
- `crates/host/src/bin/onedesk-plugin.rs`：`sign` 的身份钥匙在 macOS 钥匙串里。其他平台上直接报 `{"ok":false,"reason":"unsupported"}`，因为签名要一个比进程活得长的身份，内存保管处做不到。
- 测试：`crates/kernel/tests/round4.rs`、`round8.rs`、`round16.rs`、`process.rs` 里的两个测试，见上表。
- `plugins/_testing/shell-quote-bash.test.ts`：见第 5 步。

内核里没有加任何具体插件的名字（`pnpm lint` 通过）。

### 4. 跑起 devhost，用无头浏览器真用一遍

- `onedesk-devhost --data-dir … --port … --token … --plugins plugins` 正常起来：打印 `READY`，只听 127.0.0.1，工作进程起来后在数据目录下建了 `workspaces/default/workspace.db`。
- Playwright：项目锁定 1.65，要的浏览器构建（1254）容器里没有，预装的是 1243。没有改仓库的 `playwright.config.ts`，而是写了一个本地配置（不入库），它沿用仓库的配置，只多加了 `launchOptions.executablePath=/opt/pw-browsers/chromium`。在自己的 Linux 机器上 `pnpm setup`（`playwright install chromium`）之后应该不需要这一步。
- `e2e/week1.spec.ts`（经 devhost 连真实工作进程）：**6 通过，1 跳过**（跳过的那个是测试里本来就写了 `skip`）。这个用例正好就是要试的流程：
  - 新建分组 → 新建笔记 → 输入 `hello from light` → 标签显示“未保存”的点 → 保存，标签上的点消失；
  - 改名、复制、拖进分组、删除副本；
  - **停掉整个 devhost，在同一个数据目录上重新起一个**，重新打开页面：分组和笔记都在，打开笔记，内容还是 `hello from light`；
  - 授权一个文件夹，打开里面的文本文件，改完保存，磁盘上的文件确实变了；
  - 用 `pkill -9` 杀掉工作进程：界面自己恢复，数据完好，还能继续新建。
- 截图在 `test-results/screenshots/week1-*.png`（不入库）。看到的：`note-dirty` 是编辑器里一行 `hello from light`，标签有未保存的点，右侧信息栏写着“Not saved yet”；`after-restart` 是重启后资源树里 `Work-light` 下有 `Plan-light`，编辑器里还是那一行，保存按钮是灰的（没有未保存的改动），信息栏有修改时间和创建时间。浅色、深色两套都对。
- 整套 e2e：见“全部 e2e”一节。截图是最后单独重跑 `week1` 生成的（中间的调试运行清空过 `test-results/`）。

### 5. 检查

| 命令 | 结果 |
|---|---|
| `pnpm typecheck` | 通过 |
| `pnpm lint` | 通过（架构检查：内核侧 191 个文件，内置插件 31 个，插件文件 138 个；界面规范检查通过） |
| `pnpm test` | 第一次：2 个失败（同一个用例，在 command 和 script 两个插件上各一次）。修完后 1394 个全部通过 |
| `pnpm clippy`（实际跑的是 `cargo clippy --workspace --exclude onedesk --all-targets -- -D warnings`） | 通过，没有警告 |

`pnpm test` 的那个失败：`plugins/_testing/shell-quote-bash.test.ts` 的模板 3 是 `printf '[%s]\n' ${a:-x :x}`，值为空时，测试写死“输出 `[x]`”。这是 macOS 自带 bash 3.2 的行为：它会丢掉不加引号的 `${…}` 里那个空的带引号的词；bash 5 会保留它，输出 `[x]` 和 `[]`。两种情况下值都只是数据，没有被执行，所以这不是安全问题。改法：测试先问一下当前的 bash，看它对字面写的 `''` 怎么处理，再按这个来期望空值的输出。macOS 上期望和原来完全一样。

**macOS 没能在这里验证**：容器里没有 macOS SDK，交叉检查 `cargo clippy --target aarch64-apple-darwin` 卡在 `rquickjs-sys` 编译 C 代码那一步（缺 macOS 头文件）。macOS 那几支都是原来的代码，只是加了 `#[cfg(target_os = "macos")]`，我逐处对过；但合并前请在 Mac 上跑一次 `pnpm check`。

## 全部 e2e

`pnpm exec playwright test -c <本地配置> --trace off`，485 个，一个工作线程，23 分钟：**304 通过，7 失败，122 跳过，52 没跑**。
跳过的是测试里自己写了条件的（要 PostgreSQL 等外部服务、要真实应用窗口等），和 macOS 上一样。“没跑”的是串行文件里排在一个失败后面的用例。

7 个失败逐个查过：

| 用例 | 单独再跑 | 原因 |
|---|---|---|
| `no-jitter.spec.ts` 三种宽度 | 仍失败 | **浏览器的手势，不是界面的问题。** 测试往左大幅滚动滚轮时，Linux 上的 Chromium 把它当成“向左滑 = 后退”，页面退回到 `about:blank`，窗口各部分都没了。`html`/`body` 上已经有 `overscroll-behavior: none`，Chromium 在这种情况下仍然后退。用 `--disable-features=OverscrollHistoryNavigation` 启动浏览器后，三种宽度连跑两遍都通过。**对网页版有影响**：用户在 Chrome 里用触控板往左滑，可能会离开 OneDesk。见“只有网页版阶段才需要的” |
| `round19.spec.ts` 总开关默认关 | 装了 `sqlite3` 后通过 | 容器里没有 `sqlite3` 命令（`spawnSync /usr/bin/sqlite3 ENOENT`） |
| `round19.spec.ts` 后面的“对 AI 可见”开关 | 4 次里 3 次失败，失败处不同（825、828、843 行），1 次全部通过 | 连续快速点同一个开关，内核里的状态有时没跟上。**时有时无**；没有 Mac 对比，判断不了是不是 Linux 才有。记为待查 |
| `round11.spec.ts` 欢迎页随语言变化 | 连续两次全部通过（20/20） | 全量跑的时候我正在另开浏览器调试 `no-jitter`，机器负载高，像是超时 |
| `resource-trees.spec.ts` | 通过（4/4） | 同上，全量里是 2 分钟超时 |
| `round6.spec.ts` 程序输出边跑边显示 | 通过（14/14） | 同上，靠时间判断的用例 |

所以确定和 Linux 有关的只有 `no-jitter`（浏览器行为），另外还有一个原因不明、时有时无的开关用例。

## 还没解决的

1. **钥匙在 Linux 上只在内存里**：工作进程重启后，密钥和工作区身份的钥匙都没了。用户已经说过，正式的做法是网页版主机的口令加密钥匙文件（第十四章），属于阶段 4.5。在那之前，Linux 上的 OneDesk 只适合试用，不能用来存密钥。
2. **Linux 上没有系统废纸篓**：`files.trash` 会被拒绝（`trashUnavailable`）。要的话可以按 freedesktop 的废纸篓规范（`~/.local/share/Trash`）实现，这次没做。
3. **Linux 上不能签插件包**：`onedesk-plugin sign` 报 `unsupported`，因为依赖第 1 项。
4. **`src-tauri` 在 Linux 上没编**：要 GTK/WebKitGTK。桌面版仅 macOS，所以不打算做；网页版用 devhost 那条路。
5. `round19.spec.ts` 里“对 AI 可见”开关连点时有时失败（见“全部 e2e”），需要在 Mac 上跑几次对比。
6. 那个只有 root 才会失败的测试（`round17_trash_errors_say_what_happened`）原样留着，用普通用户跑是通过的。如果以后 CI 在容器里以 root 跑，可以考虑在 root 下跳过这一段权限检查。
7. `*.localhost` 是否算回环地址取决于系统解析器。Linux 上没有 systemd-resolved 时解析不出来，请求会直接连不上（不会因此放行），所以不是漏洞。如果想在所有平台上都一样，可以让内核自己把 `*.localhost` 当回环地址处理（RFC 6761）。这算内核行为变更，留给主会话决定。

## 只有网页版阶段才需要的

- 口令加密的钥匙文件（取代上面第 1 项的内存保管处）；
- 多人登录、每人一个工作进程和数据目录的分配；
- HTTPS / WSS；devhost 现在只听 127.0.0.1，用一次性令牌；
- Linux 服务器上的进程管理（systemd 单元、作为普通用户运行）。在容器里以 root 跑会遇到上面那种“权限检查不起作用”的情况，正式部署不应以 root 运行；
- 浏览器的“左滑后退”：网页版要防住它（比如在应用里拦住横向滚动到头的滚轮事件，或者离开前提示）。桌面版的 WKWebView 不会这样；
- 1 号进程要回收孤儿进程（容器里用 `tini` 或 `--init`），否则被结束的进程组会留下僵尸。内核清理进程组的逻辑本身在 Linux 上是对的。

## 需要谁确认

- 主会话：上面第 7 项（`*.localhost`）要不要改成内核自己判断；Linux 默认数据目录用 XDG 位置是否同意（接口外的行为，没有记进 decisions.md）。
