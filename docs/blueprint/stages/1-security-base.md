# 阶段 1：安全的底（详细设计）

> **状态：用户 2026-11-27 确认，§0 的五件都按推荐。2026-11-28 开发做完（任务包“1-开发”，提交 3c84f3f 到本文件所在的提交），§10 的验收清单全部打勾，等“用过”（§11）。** 开发中发现的出入见 §13。
> 依据：[第十二章](../12-roadmap.md)阶段 1；核-9、核-10、核-11、核-19（[第三章](../03-kernel.md)）；插-13、插-14、插-15、插-17、插-18、插-21（[第五章](../05-plugins.md) §2）；[阶段 0](0-check-and-tidy.md) §4；`docs/handoff/todo.md`“阶段 1”一节；公开规范 `docs/book-spec/book-spec.md` 草案 0.2（§9、§12、§15、§18，附录 B、C）。
> 现状一律对着代码核实过（2026-11-27 的 `main`，提交 `23a53ac`），文中写了代码位置。

---

## 0. 要你定的事

一共五件。第 1 件最要紧，后面四件是顺带发现、需要你点头的小事。

**用户 2026-11-27 的答复：都按推荐。** 即：0.1 选甲（签名盖原始字节，资源包和来件出第 2 版，第 1 版只读）；0.2 自带插件的编号只能随 OneDesk 更新；0.3 选甲（日文语言插件改为随应用安装）；0.4 选甲（不改功能，把权限说明写实）；0.5 从待办里划掉。下文凡写“按 §0.x 的选择”的地方，都按这里的结论做。

### 0.1 签名到底“盖”在什么上面（最要紧）

**是什么。** 发出去的书（资源包 `.odpack`）和来件（`.odletter`）都带签名。签名的作用像骑缝章：证明“这份东西是某某出的，路上没被改过”。问题出在这枚章盖在哪儿。

现在的做法是：OneDesk 先把包里的说明文件（`package.json`）读进来，**只留下它认识的那些项**，按固定的顺序重新抄一遍，再在抄出来的那份上盖章。验章的时候也一样，先重抄再核对。

**为什么要定。** 这样做有两个毛病：

1. **以后没法在包里加新东西。** 假设新版 OneDesk 在包里加了一项“这本书需要哪些插件”（阶段 3 就要加）。新版盖章时把这一项抄进去了；旧版 OneDesk 验章时不认识这一项，重抄时把它丢掉，抄出来的和盖章时的不一样，就说“签名不对”。所以总设计里“同一个版本的格式只许加可选的项”这条规矩，现在做不到——任何一点增加都得把版本号升一级，旧版一律打不开。
2. **不在章底下的东西没人保护。** 反过来，旧版不认识、没抄进去的那一项，别人改了它，章照样是好的。

**有三种办法：**

| | 办法 | 好处 | 代价 |
|---|---|---|---|
| **甲（推荐）** | 出新一版的包格式（第 2 版）：**章直接盖在包里每个文件原样的字节上**，签名单独放在包里的一页 `signature.json` 里。旧的第 1 版包**照样能打开、能验章**，但 OneDesk 以后不再做第 1 版的包 | 包里以后加任何新项都不用换版本，旧版 OneDesk 只是不认识新项、章照样验得过；改动任何一个字都验不过；别的程序要验章，只要算文件的“指纹”，不用学 OneDesk 怎么重抄。插件包现在已经是这样盖的（每个文件原样的指纹），资源包和插件包从此一个规矩 | 新做出的书和来件，**还没更新的 OneDesk（1.1.x）打不开**，只会说“不是合格的包”（旧版里没有更好的提示，改不了）。现在实际用 OneDesk 的只有你，所以影响很小 |
| 乙 | 维持现在的盖法，**以后每加一项就把版本号升一级** | 不用改签名的做法 | 每次加东西，旧版 OneDesk 都打不开新包；而且要把总设计核-10 的“同一版本只许加可选项”删掉 |
| 丙 | 还是“重抄再盖”，但**连不认识的项也一起抄**（按一套统一的写法） | 包的样子不变 | 要求所有程序“抄”得一字不差：比如小数写成 `1.0` 还是 `1`，各家写法不同就验不过（公开规范附录 C2 就是这一处没法核实）。最容易出错，不推荐 |

**选甲会怎样**（已选甲，这份设计按甲写）：
- 你已经发出去、收到的旧包和来件，一切照旧：能导入、能验章、能更新。
- 从这一阶段起，发布新版、重新印刷、寄出来件、回件，做出来的都是第 2 版。
- 身份卡 `.odid` 这一阶段不改（阶段 2 本来就要出身份卡第 2 版，到时照同一个规矩做）。
- 总设计核-10 的文字不用改，只在后面补一句“签名盖原始字节”（§3.1 的规矩 R4）。

### 0.2 OneDesk 自带的插件，别人能不能发它的“新版本”

**是什么。** 每个插件有一个编号，比如书插件是 `org.onedesk.book`。现在任何人都可以做一个也叫 `org.onedesk.book`、版本号更大的包；你安装时会弹确认框，确认了它就接替自带的书插件。

**为什么要定。** 这一阶段官方插件还没有签名（要等阶段 2 有了官方的单位身份），所以“只认同一个出版者”这条规矩管不住自带插件——它们没有出版者可比。别人签了名的冒牌“书插件”会被当成“从没签名变成签了名”，是允许的（插-15）。

**我的推荐：** 自带插件的编号，**只能随 OneDesk 一起更新**，外面来的包用这个编号一律装不上，确认框里说“这个插件随 OneDesk 一起安装，只能随 OneDesk 更新”。这和总设计插-16“内置插件随应用安装包走”是一个意思。
**不这样做：** 维持现状，靠你在确认框里看清楚。

### 0.3 日文的语言插件

**是什么。** 总设计插-21 要求：安装确认、权限说明、签名和出版者、导入确认这几组文字，只用**随 OneDesk 一起安装**的语言插件里的译文，外面装的语言插件改不了它们（防止有人做一个“语言插件”，把“这个插件会运行本机程序”翻译成一句无关紧要的话）。中文插件是随应用安装的，没有问题。**日文插件现在是外置的**（`plugins-external/org.onedesk.lang.ja-jp`，单独发 `.odplugin`）。

**为什么要定。** 照这条规矩，用日文界面的人看到的这几组安全提示会变成英文。

**选项：**
- **甲（推荐）：** 把日文插件改成随应用安装（从 `plugins-external/` 挪到 `plugins/`，只有几个文字文件，安装包大不了多少）。日文的安全提示照常显示日文。
- 乙：保持外置。用日文界面时，这几组提示显示英文。

（另有一处顺带改：同一种语言有好几个插件时，现在是“编号小的那个生效”，任何人起一个比 `org.onedesk.lang.zh-cn` 小的编号就能抢走中文。改成“随应用安装的那个优先”。这一处不用你定。）

### 0.4 “按文字搜索”能被用来打听别的资源的内容

**是什么。** 插件声明了“读取所有资源的基本信息”（权限说明写的是：名称、类型、位置，**不含内容**），就能按一段文字搜索整个工作区。搜索结果里不给内容，但**会告诉它哪些资源里有这段文字**。一个坏插件可以一个字一个字地试，慢慢拼出别的资源里写了什么（钥匙串里的密钥不在搜索范围里，拼不出来）。

**为什么要定。** 现在只有“集合”插件用到按文字搜索（用户定的条件“包含某段文字”）。收紧会影响它。

**选项：**
- **甲（推荐）：** 不改功能，**把权限说明写实**：“读取所有资源的名称、类型和位置；能按文字查出哪些资源里有这段文字（看不到内容本身）”。用户确认权限时就知道它能做到什么。
- 乙：别的插件的资源，按文字搜索时只比对名称和标签，不比对正文。集合插件“包含某段文字”的条件就只对名称和标签有效了。

### 0.5 “放置”的时候插件能做什么——可以从待办里划掉吗

**是什么。** 待办里记着：把一个资源拖放到某个插件的资源上时（比如把一页拖进书），那个插件处理“放置”的那段时间里，能用它的全部权限。

**核实的结果。** 这一条在第十二轮已经收紧了（D394，`crates/kernel/src/host.rs:23-28`、`host.rs:152`）：放置期间，插件**只能改它自己类型的资源**（而且改动和放置一起生效，要么都成要么都不成）；新建、移动、删除资源、写文件、写插件存储，一律拒绝；联网、运行程序这类只在“运行”里才允许的事，放置时本来就不允许（`network.rs:476-479`、`process.rs:825`）。剩下能做的只有读——读它已经被你确认过可以读的东西。

**我的推荐：** 不再收紧，从待办里划掉。

---

## 1. 这一阶段做什么、不做什么

### 1.1 做的

| # | 事 | 条文 | 本文 |
|---|---|---|---|
| 1 | 资源编号换成系统随机源 | 核-11 | §2 |
| 2 | 抽出格式库 `crates/formats` | 核-9 | §3.2–§3.4 |
| 3 | 各格式的版本规则；签名盖原始字节；资源包、来件出第 2 版 | 核-10 | §3.1、§3.5、§3.6 |
| 4 | 读包时的收紧（加密标志、校验和、内容和编号对不上、重名的文件） | 核-9；公开规范附录 B2、B3 | §3.7 |
| 5 | 安装插件时验签；出版者的记录；安装确认框 | 插-13、插-14、插-15、核-19 | §4 |
| 6 | 带外部程序的插件单独标明；自动切换的四个条件 | 插-17、插-18 | §5 |
| 7 | 语言插件不能改写安全提示 | 插-21 | §6 |
| 8 | 待办里挂在阶段 1 的条目 | `todo.md` | §7 |

### 1.2 不做的

- **身份三层、换钥声明、单位身份、官方插件签名**：阶段 2。这一阶段出版者按“同一把公钥”认（§4.9 写清阶段 2 怎么接上）。
- **官方插件这一阶段不签名**（第十二章阶段 1 的说明：现在用临时钥匙签，阶段 2 换成官方身份后它们就全部升不了级）。
- **发行清单 `releases.json`、同步箱的分段文件**：格式库里留好位置（§3.2），内容在阶段 3、4 写。
- **身份卡第 2 版**：阶段 2。这一阶段身份卡只加“版本太新”的说明（§3.6）。
- **引用随包走**（包里带上引用的目标编号）：阶段 3（`todo.md` 阶段 3）。第 2 版的包格式允许以后加这一项，不用再换版本——这正是 §0.1 推荐甲的用处。
- **硬性规则 5**：文字已经按核-24 改好（`CLAUDE.md` 第 5 条），这一阶段不动。
- 不加任何新的界面功能（原-18）。确认框、插件详情里新出现的只是签名和出版者的说明。

---

## 2. 资源编号换成系统随机源（核-11）

### 2.1 现状

- `crates/kernel/src/util.rs:77-91`：`new_id()` 是两次 `random_u64()` 拼成 32 位小写十六进制。`random_u64()` 用标准库带随机键的哈希器（`RandomState`），混入一个计数器、当前纳秒、进程号。它不是密码学意义上的随机源：标准库只保证每个哈希器的键是随机的，不保证输出不可预测。
- 依赖它的地方（全部用的是 `crate::util::new_id`，没有第二套）：
  - 资源和修订：`pipeline.rs:1100`、`:1934`（批次）、`:2104`、`:2206`（批次）；运行 `runs.rs:340`；产物 `artifacts.rs:59`；安装请求 `install_requests.rs:151`；回件的编号 `letters.rs:430`；整库导入时换新编号 `workspace_transfer.rs:892`；
  - **保留字段的盐** `packages.rs:524`（公开规范 §9.6：盐是随机的）；
  - 临时文件名：`files.rs:279`、`:360`，`blobs.rs:237`，`calls.rs:254`，`pluginbuild.rs:65`，`workspace_transfer.rs:478`；
  - 主进程：工作区编号 `crates/host/src/workspaces.rs:155`、`crates/host/src/lib.rs:432`（经 `workspaces.rs:21` 转用内核的 `new_id`）。
- 总设计核-11 说的“主进程里另一套读 `/dev/urandom` 的办法”**已经不存在**：阶段 0 的核-20 把重复实现各留一份时去掉了（提交 `1b93c3d5`），现在主进程用的就是内核的 `new_id`。全仓库 `grep urandom` 没有结果。
- 身份的种子已经用系统随机源：`identity.rs:261` 用 `getrandom::fill`（`getrandom` 0.3 已是内核的依赖，`crates/kernel/Cargo.toml`）。

### 2.2 改成

```rust
/// 128 random bits from the system's random source, as 32 lowercase hex digits.
pub fn new_id() -> String {
    let mut b = [0u8; 16];
    if getrandom::fill(&mut b).is_err() {
        // One retry; the system source failing twice means the system is broken: stop, never fall back.
        getrandom::fill(&mut b).expect("system random source unavailable");
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}
```

- 删掉 `random_u64()`、`use std::hash::{BuildHasher, Hasher}`。
- 不退回到别的随机源：随机源坏了宁可停下，也不悄悄产生可预测的编号。macOS 上 `getrandom` 0.3 用 `getentropy`，对 16 字节不会失败；这一行只是兜底。
- 签名不变（仍是 `fn new_id() -> String`），调用的地方一处都不用改。
- 这件事放在内核的 `util.rs`，**不进格式库**：编号是内核生成的，格式库只读写已经有的编号。

### 2.3 对已有数据没有影响

- 写法完全相同：32 位小写十六进制。所有表、文件、协议只把编号当作不透明的文字比较，从不解析里面的位。
- 旧编号不重算、不迁移；新旧编号可以混在一起。
- 来件里的编号是由来件编号算出来的（`letters.rs:114`，SHA-256），不受影响。
- 不需要数据库迁移。

### 2.4 测试

- `util.rs` 现有的 `ids_are_unique_and_hex` 保留。
- 新增：一次生成 10 万个，不重复，长度都是 32，都是小写十六进制。
- 新增：把 1 万个编号的每一位十六进制数字统计一遍，每个数字出现的比例在 1/16 ± 1% 之内（粗查“不是常数、不是计数器”，不当作随机性检验）。

---

## 3. 格式库和版本规则（核-9、核-10）

### 3.1 规矩（写进总设计核-10 和公开规范 §18）

这一节就是 §0.1 推荐甲的具体写法。下面的 R1–R8 对**每一种**交给别人、别的程序、别的设备的文件都适用：现在的资源包、来件、回件、身份卡、插件包，以后的发行清单、同步箱的分段文件。

- **R1** 每种格式有一个整数的版本号 `format`。
- **R2** 读到比自己认识的**大**的版本，拒绝，并且说清楚“这个文件要更新的 OneDesk 才能打开”（§3.8 的错误码 `tooNew` 和文字）。读到比自己认识的**小**的版本，按那个版本的规矩读（只要那个版本还在“只读”名单里）。
- **R3** 同一个版本之内**只许加可选的项**：读的一方遇到不认识的项，忽略，不报错。
- **R4〔新〕签名一律盖在原始字节上。** 不允许“读进来、重新写一遍、再算签名”。
  - 打包的格式（zip）：签名单独放在包里的 `signature.json`；它签的原文列出包里**除它以外的每一个文件**的路径和原样字节的 SHA-256（§3.5）。
  - 单个文件的格式（如身份卡、发行清单）：被签的内容整段作为一个字符串放在外层里，签名盖这个字符串的 UTF-8 字节（阶段 2 的身份卡第 2 版、阶段 3 的发行清单照这一条做，本阶段不做）。
  - 因为签名盖的是原样的字节，R3 才成立：新版加的项在字节里，旧版不认识它但验得过签名；谁改了它，签名就不对。
- **R5** 已经发出去的版本不得改含义。要改含义，版本号加一。
- **R6** 签名原文的第一行是域名字符串，带自己的版本（`onedesk-package/2`）。签的内容或算法变了，换新的域名字符串，旧的继续能验。
- **R7** 旧版本**只读不写**：OneDesk 继续能读、能验每一个曾经发出去的版本，但只写最新的版本。“只读”的旧版本的代码冻结（不再改），用一组固定的样本文件守住（§3.9 的样本测试）。
- **R8** 格式库是公开规范的参考实现。规范和它不一致时，先改规范再改它（核-9 原文）。

### 3.2 格式库 `crates/formats`

一个新的 Rust 包（crate），名字 `onedesk-formats`，目录 `crates/formats/`，加进 `Cargo.toml` 的 `[workspace] members` 和 `[workspace.dependencies]`（`onedesk-formats = { path = "crates/formats" }`）。

**它依赖什么**（全部已经在 `Cargo.lock` 里，见 §9.3）：`serde`、`serde_json`、`sha2`、`ed25519-dalek`（`default-features = false, features = ["std", "zeroize"]`，和内核相同）、`flate2`、`crc32fast`。开发时依赖 `tempfile`。

**它不依赖什么**（`pnpm lint` 增加检查，§3.10）：`rusqlite`、`rquickjs`、`tokio`、`tauri`、`reqwest`、`keyring`、`security-framework`、`objc2`、`libc`、`onedesk-protocol`、`onedesk-kernel`。不读写文件系统以外的任何东西；除了“把插件文件夹读成一组文件”（§3.4 的 `plugin::read_folder`）以外，函数都只处理内存里的字节。不认识任何具体插件（硬性规则 1 照样适用，`pnpm lint` 把它加进“内核一类”的检查范围）。

**谁用它：**

| 谁 | 用来做什么 |
|---|---|
| 内核 `crates/kernel` | 读写资源包、来件、回件、存档；身份卡；验章用的公钥工具；程序书构建插件包并签名；工作进程检查插件包时验签（给确认框看） |
| 主进程 `crates/host` | 解开 `.odplugin`（换掉 `unpack.rs` 里自己的 zip 读取）；安装时验签、记出版者；插件目录的索引里记每个版本的签名状态 |
| `onedesk-plugin` 命令行（`crates/host/src/bin/onedesk-plugin.rs`） | `check` 时顺带报告签名状态 |
| 以后：服务器、别的命令行工具、第三方 | 同一套读写和验签 |

**模块和公开接口**（Rust 的精确签名；文档注释用英文，和仓库现有习惯一致）：

```rust
// crates/formats/src/lib.rs
pub mod error;    // FormatError, Reason
pub mod keys;     // hex, unhex, sha256_hex, fingerprint, verify, Signer
pub mod zip;      // read, write_stored, Entry, Limits
pub mod sigfile;  // signature.json: SigFile, Signing, entries_message
pub mod package;  // .odpack / .odletter: PackageFile, PackRow, SealedEntry, LetterMeta, read, write, sealed_fingerprint, letter_resource_id
pub mod card;     // .odid format 1
pub mod plugin;   // .odplugin signature: plugin_message, sign_files, verify_files, read_folder, is_junk
// 留位置，不在本阶段写：pub mod releases; (阶段 3)  pub mod sync; (阶段 4)
```

**`error`**

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormatError { pub reason: Reason, pub detail: Option<String> }

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    NotZip,                       // "notZip"
    Unsupported,                  // "unsupported": encryption, zip64, multi-disk, data descriptor, a method not allowed here
    Corrupt,                      // "corrupt": offsets, sizes or CRC-32 do not match
    UnsafePath,                   // "unsafePath"
    Duplicate,                    // "duplicateEntry": the same name twice (also differing only in letter case)
    TooBig,                       // "tooBig"
    Missing(&'static str),        // "missing" + what: "package.json", "manifest.json"
    BadJson,                      // "badJson"
    Schema(&'static str),         // "schema" + which field
    BlobMismatch,                 // "blobMismatch": a blobs/<hash> whose content has another SHA-256
    TooNew { what: &'static str, format: u64, known: u64 }, // "tooNew"
    BadSignature,                 // "badSignature"
    BadCard,                      // "badCard"
}
impl Reason { pub fn code(&self) -> &'static str { /* the camelCase strings above */ } }
```

内核和主进程各自把它换成自己的 `ProtocolError`：`code = invalid`，`params.reason = reason.code()`；`TooNew` 另带 `params.what`、`params.format`、`params.known`；`detail` 照抄。格式库不依赖协议包。

**`keys`**（从 `crates/kernel/src/identity.rs:39-74` 搬过来，行为不变）

```rust
pub fn hex(bytes: &[u8]) -> String;
pub fn unhex(s: &str) -> Option<Vec<u8>>;
pub fn sha256_hex(data: &[u8]) -> String;
/// First 16 bytes of the key's SHA-256, 8 groups of 4 upper-case hex digits (spec §12.2).
pub fn fingerprint(public_key_hex: &str) -> Option<String>;
pub fn verify(public_key_hex: &str, message: &[u8], signature_hex: &str) -> bool;

/// Whoever holds a private key. The kernel implements it with the keychain; the library never sees the key.
pub trait Signer {
    fn public_key(&self) -> String;            // 64 lower-case hex
    fn name(&self) -> String;                  // shown, not trusted
    fn sign(&self, message: &[u8]) -> Result<String, FormatError>; // 128 lower-case hex
}
```

私钥、钥匙串、生成钥匙都**留在内核**（`identity.rs` 的 `signing_key`、`identity_create`）。

**`zip`**（以主进程 `crates/host/src/unpack.rs:124-214` 的严格读取为底子，合并内核 `packages.rs:133-248` 的写入）

```rust
pub struct Entry { pub name: String, pub data: Vec<u8> }

pub struct Limits {
    pub max_bytes: u64,        // whole file and the sum of declared sizes
    pub max_entries: usize,
    pub allow_deflate: bool,   // .odplugin: true (authors' `pnpm plugin:pack` deflates); .odpack/.odletter: false
}

/// Every check of §3.7; entries in the order of the central directory; directories (names ending in `/`)
/// and junk (`is_junk`) left out. Never touches the disk.
pub fn read(bytes: &[u8], limits: &Limits) -> Result<Vec<Entry>, FormatError>;

/// Stored (method 0), flag 0x0800, time and date 0, no extra fields, no comment, CRC-32 right,
/// entries sorted by name (byte order): the same entries give the same bytes (spec §9.1).
pub fn write_stored(entries: &[Entry]) -> Vec<u8>;
```

主进程解开插件包时：`zip::read` 得到一组文件，再由主进程自己写到 `plugins/.tmp/unpacked-…`（写盘、找包的根、核对文件名 `check_file_name` 仍在 `unpack.rs`，那是主进程的事）。

**`sigfile`**（`signature.json`，资源包第 2 版和插件包共用）

```rust
pub const SIGFILE: &str = "signature.json";
pub const SIGFILE_FORMAT: u64 = 1;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SigFile {
    pub format: u64,           // 1
    pub publisher: String,     // the signer's name: shown only, NOT covered by the signature
    pub public_key: String,
    pub fingerprint: String,   // must equal keys::fingerprint(public_key)
    pub signature: String,
    // unknown keys are ignored (R3); stage 2 adds the device certificate here
}

/// The result of checking a signed set of files.
pub enum Signing {
    Unsigned,
    Valid { public_key: String, fingerprint: String, name: String },
    Invalid { why: Reason },   // BadSignature, TooNew, BadJson, Schema
}

/// `<domain>\n<header lines…>\n<path> <sha256>\n…`, paths sorted by byte order, `signature.json` left out,
/// no newline at the end (spec §1.3).
pub fn entries_message(domain: &str, header: &[&str], files: &[(&str, &[u8])]) -> String;

/// Reads a `signature.json` and checks it against `message`.
pub fn check(sigfile: &[u8], message: &[u8]) -> Signing;
/// A `signature.json` for `message`, signed by `signer`.
pub fn make(signer: &dyn Signer, message: &[u8]) -> Result<Vec<u8>, FormatError>;
```

`check` 的规则：不是 JSON 或缺键 → `Invalid{BadJson|Schema}`；`format` 大于 1 → `Invalid{TooNew}`；`fingerprint` 和公钥算出的不同 → `Invalid{BadSignature}`；签名验不过 → `Invalid{BadSignature}`；否则 `Valid`。`name` 取 `publisher`，**它不在签名之内**，界面上要按 §4.7 区分“通讯录里核对过的名字”和“包里自己写的名字”。

**`package`**、**`card`**、**`plugin`**：见 §3.4、§3.5、§3.6、§4.3。

### 3.3 从内核和主进程搬过去的东西（一览）

“搬”是指类型和函数整个移到格式库，原来的地方改成用格式库的；行为在 §3.5–§3.7 写明的收紧以外**不变**。

| 现在在哪 | 是什么 | 去处 |
|---|---|---|
| `kernel/src/packages.rs:39-91` | `PackRow`、`SealedEntry`、`PackageFile` | `formats::package`（`PackageFile` 拆成第 1 版和第 2 版的读法，§3.5） |
| `kernel/src/packages.rs:94-111` | `package_message`（第 1 版的签名原文） | `formats::package::v1::message`，**冻结** |
| `kernel/src/packages.rs:122-124` | 保留字段的指纹 `fingerprint(salt, resource, field, text)` | `formats::package::sealed_fingerprint` |
| `kernel/src/packages.rs:133-248` | `crc32`、`zip_write`、`zip_read` | `formats::zip`（`crc32` 换成 `crc32fast`；读取换成主进程那份严格的） |
| `kernel/src/packages.rs:253-276` | `read_package` | `formats::package::read`（§3.5） |
| `kernel/src/packages.rs:32、34、36` | `FORMAT`、`MAX_PACKAGE_BYTES`、`MAX_PACKAGE_RESOURCES` | `formats::package`（`FORMAT` 改成 `WRITE_FORMAT = 2`，另有 `READ_FORMATS = [1, 2]`） |
| `kernel/src/letters.rs` 里的 `LetterMeta`（及其中的任务、回复的结构）和 `letters.rs:113-115` 来件里编号的算法 | 来件、回件的 `letter` 对象 | `formats::package::LetterMeta`、`formats::package::letter_resource_id` |
| `kernel/src/identity.rs:39-74` | `hex`、`unhex`、`key_of`、`fingerprint`、`verify`、`sha256_hex` | `formats::keys` |
| `kernel/src/identity.rs:76-92` 和 `contact_import` 里的核对（`identity.rs:305-321`） | `card_message`、`Card`、身份卡的核对 | `formats::card`（§3.6） |
| `kernel/src/pluginbuild.rs:34-41` | `plugin_message` | `formats::plugin::plugin_message`（不变，见 §4.3） |
| `kernel/src/pluginbuild.rs:137-144` | 写 `signature.json`、打包 | `formats::plugin::sign_files` + `formats::zip::write_stored` |
| `host/src/unpack.rs:49-179` | zip 的严格读取 | `formats::zip::read`；`unpack.rs` 只留写盘、找根、核对文件名 |
| `kernel/src/util.rs:26-31` 和 `host/src/unpack.rs:57-59` | 两份“垃圾文件”的判断（内核的少了 `__MACOSX`） | `formats::plugin::is_junk`（一份：`._*`、`.DS_Store`、`__MACOSX`），内核和主进程都用它 |

留在内核的：导入、发布、重印、寄出、收件的全部逻辑（要读写库、钥匙串、通讯录、插件）；`util::sha256_hex`（内核里别的地方在用，改成转调 `formats::keys::sha256_hex`）。

### 3.4 格式库对插件包提供的

```rust
pub const PLUGIN_DOMAIN: &str = "onedesk-plugin/1";

/// spec §15.4, unchanged: domain, id, version, then `<path> <sha256 of the file's bytes>` per file.
pub fn plugin_message(id: &str, version: &str, files: &[(&str, &[u8])]) -> String;

/// Every regular file under `dir` as (relative path with `/`, bytes): links refused, junk (`is_junk`) skipped,
/// `signature.json` at the top included as is. Bounded by `max_bytes`.
pub fn read_folder(dir: &Path, max_bytes: u64) -> Result<Vec<(String, Vec<u8>)>, FormatError>;

/// The signing of a package's files: no `signature.json` → Unsigned; otherwise `sigfile::check` against
/// `plugin_message(manifest.id, manifest.version, every other file)`.
pub fn verify_files(files: &[(String, Vec<u8>)]) -> Signing;

/// `signature.json` for these files (what the program book's build writes).
pub fn sign_files(id: &str, version: &str, files: &[(String, Vec<u8>)], signer: &dyn Signer) -> Result<Vec<u8>, FormatError>;
```

`verify_files` 取 `manifest.json` 里的 `id`、`version` 只用于拼原文（不检查清单的其他内容，那是内核 `manifest.rs` 的事）。清单读不出 `id`、`version` 时，有 `signature.json` 的算 `Invalid{Schema("manifest")}`。

### 3.5 资源包和来件的第 2 版

#### 3.5.1 文件

zip（§9.1 的写法不变：只存储、时间 0、UTF-8 文件名、条目按名字排序）。条目：

| 条目 | 必须 | 内容 |
|---|---|---|
| `package.json` | 是 | 包的说明，见下 |
| `signature.json` | 否 | §3.2 的 `SigFile`。来件、回件必须有；存档没有；发布和重印的包有 |
| `blobs/<64 位小写十六进制>` | 否 | 图片等文件，名字等于内容的 SHA-256 |
| 其他名字 | — | 读的一方忽略（R3），但它们照样在签名之内 |

#### 3.5.2 `package.json` 第 2 版

和第 1 版（公开规范 §9.2）相比只有三处不同：

1. `format` 是 `2`。
2. **没有** `publisherKey` 和 `signature` 两个键（挪到了 `signature.json`）。第 2 版的 `package.json` 里出现这两个键，读的一方忽略它们（不当作签名）。
3. 不认识的键忽略，并且它们在签名之内（第 1 版里它们不在签名之内）。

其余键（`publisher`、`publisherName`、`root`、`title`、`edition`、`printing`、`variant`、`publishedAt`、`resources`、`sealed`、`letter`）的含义、必须与否、规则（§9.3 的六条、§9.6、§13.2–§13.4）**完全照第 1 版**。键的顺序、空白随写的一方；OneDesk 写成紧凑的 JSON（`serde_json::to_vec`）。

#### 3.5.3 签名

```
onedesk-package/2
<路径> <该条目原样字节的 SHA-256>
<路径> <该条目原样字节的 SHA-256>
…
```

- 每个条目一行（`package.json`、每个 `blobs/…`、其他名字的条目都算），**不含** `signature.json`；按路径的字节顺序升序；用 `\n` 连接，最后没有换行。
- 就是 `sigfile::entries_message("onedesk-package/2", &[], files)`。
- 来件和回件用同一个域名字符串：它们是同一种文件，`package.json` 里的 `variant` 区分（在签名之内）。

**验证**（`formats::package::read` 里做，结果放在返回值的 `signing`）：

| 情况 | 结果 |
|---|---|
| 没有 `signature.json` | `Unsigned`。资源包可以读，标“未签名”；来件、回件拒绝（`badSignature`，同 §13.3 现在的规则） |
| 有，而且验得过 | `Valid`。出版者的公钥取 `signature.json` 的 `publicKey`；名字取 `package.json` 的 `publisherName`（它在签名之内，可信） |
| 有，验不过或写坏了 | `Invalid` → 拒绝（`badSignature`）；`format` 太新 → 拒绝（`tooNew`，`what: "signature"`） |

内核里“同一出版者”（§10.4）、“是不是自己的包”（`ownPackage`）的判断用的公钥，第 2 版取自 `signature.json`，第 1 版取自 `publisherKey`，其余不变（`packages.rs:588-653`）。`copies.publisher_key` 列照旧记公钥，所以第 1 版导入的副本，可以直接被同一出版者的第 2 版更新。

#### 3.5.4 读

```rust
pub struct ReadPackage {
    pub format: u64,                  // 1 or 2
    pub pkg: PackageFile,             // the known keys; for format 1 also publisher_key/signature as read
    pub blobs: Vec<(String, Vec<u8>)>,// every blobs/<hash>, each already checked against its hash (§3.7)
    pub signing: Signing,             // §3.5.3 for 2; v1::verify for 1 (same three cases as today)
}
pub fn read(bytes: &[u8]) -> Result<ReadPackage, FormatError>;
```

- 先 `zip::read`（`allow_deflate: false`，`max_bytes` 512 MB，`max_entries` 50 000 + 1 + 1）。
- 取 `package.json`，只读出顶层的 `format`：不是整数 → `BadJson`；大于 2 → `TooNew{what: "package", format, known: 2}`；是 1 → 按第 1 版读；是 2 → 按第 2 版读；其他（0、负数）→ `Schema("format")`。
- 第 1 版：**完全照现在的读法和验法**（`v1::message` 就是现在的 `package_message`，冻结），只多 §3.7 的收紧。
- 其余现有的检查照旧：资源数不超过 50 000；除了回件，第一项是根且编号等于 `root`。

#### 3.5.5 写

```rust
/// Always the newest format (2). `signer: None` only for the publisher's own archive.
pub fn write(pkg: &PackageFile, blobs: &[(String, Vec<u8>)], signer: Option<&dyn Signer>) -> Result<Vec<u8>, FormatError>;
```

内核里写包的四处全部换成它：发布时的存档（`packages.rs:413-435`，`signer: None`）；印刷的包（`packages.rs:439-474`）；来件和回件（`letters.rs:369-440`）；`letters.rs:275` 的转出。

**存档**：已有的第 1 版存档（`<工作区>/packages/<根>/e<版次>.odpack`）不转换，照旧读；从它印出的新一次印刷是第 2 版。新发布的版次，存档写第 2 版。所以一个工作区里第 1、2 版的存档可以并存。

#### 3.5.6 旧版 OneDesk 读第 2 版

1.1.x 读到 `format: 2`，按它的规则拒绝，原因是笼统的 `badPackage`（“不是合格的包”）。这改不了。§0.1 里已经说明。

### 3.6 身份卡 `.odid`

- 这一阶段**不改格式**，仍是第 1 版（公开规范 §12.3）。它的签名盖的是逐项列出的字段，不认识的键不受保护——所以按 R3，第 1 版身份卡**不许再加任何键**；要加，就是阶段 2 的第 2 版（按 R4 的“单个文件”写法）。
- 读：`formats::card::read(bytes) -> Result<Card, FormatError>` 做现在 `identity.rs:310-320` 的全部核对；`format` 大于 1 → `TooNew{what: "card", format, known: 1}`（现在是笼统的 `badCard`）；其余不对 → `BadCard`。
- 写：`formats::card::write(signer, name, org, created_at) -> Vec<u8>`（带缩进的 JSON，同现在）。
- `ownCard`（是自己的卡）的判断留在内核。

### 3.7 读包时的收紧（公开规范附录 B2、B3）

**现状：**
- 内核读资源包和来件（`packages.rs:204-248` `zip_read`）只拒绝压缩方法不是 0 的条目；**不查加密标志、不查 CRC-32、不查本地文件头和中央目录是否一致、不查重名**；中央目录从末尾往前找第一个签名，不查注释长度。
- 导入时，内容的 SHA-256 和名字对不上的 `blobs/…` 被**悄悄跳过**（`packages.rs:680-686`，来件 `letters.rs:533-537`），包照样导入；而第 1 版签名的第 7 行仍然包含这个名字（附录 B3）。
- 插件包由主进程读（`unpack.rs`），已经很严：查加密、zip64、分卷、链接、不安全的路径、大小和 CRC、重名（含只差大小写）。

**改成**（`formats::zip::read` 一份，资源包、来件、插件包都用它；第 1、2 版都适用）：

| # | 检查 | 不满足时 |
|---|---|---|
| Z1 | 文件末尾的“中央目录结束记录”：从最后 64 KB + 22 字节里找；它的注释长度必须正好到文件末尾 | `notZip` |
| Z2 | 不分卷（两个盘号都是 0）、条目数两处相同、没有 zip64 的标记值（`0xFFFF`、`0xFFFFFFFF`） | `unsupported` |
| Z3 | 条目数不超过 `max_entries`；整个文件和条目声明的大小之和都不超过 `max_bytes` | `tooBig` |
| Z4 | 中央目录在文件范围内，并且在结束记录之前 | `corrupt` |
| Z5 | 通用标志：第 0 位（加密）、第 6 位（强加密）为 1 → 拒绝；第 3 位（数据描述符）为 1 → 资源包、来件拒绝，**插件包允许**（见 §13 第 1 条） | `unsupported` |
| Z6 | 压缩方法：资源包、来件只许 0；插件包许 0 和 8 | `unsupported` |
| Z7 | 本地文件头的签名、文件名、压缩方法、CRC、两个大小和中央目录的一致（用了数据描述符的条目，本地头里的 CRC 和大小是 0，不比） | `corrupt` |
| Z8 | 解出（或取出）的内容长度等于声明的大小，CRC-32 对 | `corrupt` |
| Z9 | 文件名：UTF-8；不以 `/` 开头；没有 `\`、`:`、空字符；每一段不是空、`.`、`..` | `unsafePath` |
| Z10 | 同一个名字出现两次（只差大小写也算） | `duplicateEntry` |
| Z11 | Unix 的链接条目 | `unsafePath` |
| Z12 | 垃圾条目（`._*`、`.DS_Store`、`__MACOSX/`）不交出去；目录条目不交出去 | 跳过 |

资源包、来件另外（`formats::package::read`）：

| # | 检查 | 不满足时 |
|---|---|---|
| P1 | 必须有 `package.json` | `missing` |
| P2 | 每个名字形如 `blobs/<64 位小写十六进制>` 的条目，内容的 SHA-256 必须等于名字 | **整个包拒绝**，`blobMismatch`（以前是悄悄跳过） |
| P3 | 名字以 `blobs/` 开头但不是上面那个样子的 | 第 1 版：忽略（同现在）；第 2 版：忽略，但在签名之内 |

这样做的后果：以前 OneDesk 自己写出的包从来不会有对不上的文件，所以已有的正常包都不受影响；被改过、写坏了的包，从“导入成功但少了图片”变成“导入不了，并说明原因”。

### 3.8 版本不对、包不对时用户看到的话

错误码一律是 `invalid`，`reason` 如下。界面文字（外壳 `src/workbench/i18n/en-US.ts` 加英文，中文插件 `plugins/org.onedesk.lang.zh-cn/shell/zh-CN.json`、日文插件照加）：

| reason | 中文 | English |
|---|---|---|
| `tooNew`，`what: package` | 这个文件是用更新的 OneDesk 做的（文件格式第 {format} 版，这里只认得到第 {known} 版）。请先更新 OneDesk 再打开。 | This file was made by a newer OneDesk (file format {format}; this one reads up to {known}). Update OneDesk, then open it again. |
| `tooNew`，`what: card` | 这张身份卡是更新的 OneDesk 做的（第 {format} 版，这里只认得到第 {known} 版）。请先更新 OneDesk 再导入。 | This identity card was made by a newer OneDesk (version {format}; this one reads up to {known}). Update OneDesk, then import it again. |
| `tooNew`，`what: signature` | 这个文件的签名是更新的 OneDesk 才认得的写法。请先更新 OneDesk。 | This file is signed in a way only a newer OneDesk understands. Update OneDesk first. |
| `blobMismatch` | 包里有一个文件的内容和它的编号对不上：这个包被改过或者坏了，不能导入。 | A file in the package does not match its id: the package was changed or is damaged, and cannot be imported. |
| `duplicateEntry` | 包里同一个文件出现了两次，不能使用。 | The same file appears twice in the package; it cannot be used. |
| `corrupt` | 这个文件坏了（内容和记录的校验值对不上）。 | The file is damaged (its contents do not match their checksums). |
| `unsupported` | 这个文件用了 OneDesk 不接受的写法（加了密码、分卷或者超大格式）。 | The file uses something OneDesk does not accept (a password, several parts, or the large-file format). |
| `notZip` | 这不是一个 OneDesk 的包文件。 | This is not a OneDesk package file. |
| `badPackage`（保留，用于其余的结构问题） | 这不是一个合格的包。（照现有文字） | （照现有文字） |

`badSignature`、`badCard` 的现有文字不变。

### 3.9 测试

**第 0 步先做样本**（在改任何代码之前，用现在的代码生成，提交进 `crates/formats/tests/data/`，以后不再重新生成）：

| 样本 | 怎么来 |
|---|---|
| `v1-student.odpack` | 一本书，带一张图片、一个保留字段，学生版，签了名 |
| `v1-teacher.odpack` | 同一本书的教师版 |
| `v1-unsigned.odpack` | 一个第 1 版、没签名的包（用现在的 `zip_write` 和不带签名的 `PackageFile` 写） |
| `v1-letter.odletter`、`v1-reply.odletter` | 来件和它的回件 |
| `v1-archive.odpack` | 一份存档 |
| `v1-card.odid` | 一张身份卡 |
| `signed-plugin.odplugin` | 程序书构建出的、签了名的插件包 |
| `keys.json` | 生成上面这些用的测试钥匙的公钥（私钥不入库，只在生成时用一次） |

样本测试（`crates/formats/tests/samples.rs`）：每个样本读得出、签名验得过、字段和生成时记下的一致；把任意一个字节改掉（逐个位置试，至少覆盖 `package.json` 里、图片里、zip 结构里各三处）后，要么读不出，要么签名不对，**不会**读出不同的内容还说“签名有效”。

**格式库的单元测试**（各模块自己的 `#[cfg(test)]`）：
- `zip`：写了再读回来一样；同样的条目两次写出的字节相同；Z1–Z12 每一条各一个反例（手工拼出的 zip：加密标志、数据描述符、zip64 标记、两个同名条目、只差大小写的同名条目、CRC 错、本地头和中央目录不一致、链接、`../a`、注释长度不对、压缩方法 8 在资源包里）。
- `package`：第 2 版写了再读，签名 `Valid`；改 `package.json` 一个字节 → `Invalid`；加一个不认识的顶层键再签名 → 旧的读法（只认已知键）读得出、签名照样 `Valid`（这就是 R3 成立的证明）；删掉一个图片条目 → `Invalid`；图片内容和名字不符 → `blobMismatch`；`format: 3` → `tooNew`；`format: 0`、`"2"`（字符串）→ `schema`/`badJson`；第 2 版的 `package.json` 里塞进 `signature` 键 → 被忽略、按 `signature.json` 验。
- `sigfile`：指纹和公钥对不上 → `Invalid`；`format: 2` → `TooNew`；多出不认识的键 → 照样 `Valid`。
- `card`：现有 `identity.rs:368` 的测试搬过来；`format: 2` → `tooNew`。
- `plugin`：`plugin_message` 的固定样例（和 `pluginbuild.rs` 现在写出的逐字相同）；`read_folder` 跳过垃圾文件、拒绝链接；`verify_files` 的三种结果；多一个文件、少一个文件、改一个字节 → `Invalid`。

**内核的测试**（`crates/kernel/tests/` 里现有的资源包、来件、程序书测试改成写第 2 版后照常通过），另加：
- 用 `v1-student.odpack` 导入，再用同一出版者新印的第 2 版更新它，成功（跨版本的“同一出版者”）。
- 一个第 1 版存档能重印，印出的是第 2 版。
- 来件第 1 版能收下，对它的回件是第 2 版。

**`pnpm test:rust`、`pnpm clippy`** 照常。

### 3.10 `pnpm lint` 加的检查

`scripts/check-arch.mjs`：
- `crates/formats` 算作“内核一类”：不得出现任何具体插件的名字（同内核的检查）。
- `crates/formats/Cargo.toml` 的 `[dependencies]` 只许出现 §3.2 列出的六个包；出现别的就失败。
- 内核、主进程里不得再出现 zip 的读写（`0x0403_4b50`、`0x0201_4b50`、`0x0605_4b50` 这几个签名常数只许出现在 `crates/formats` 里）——防止以后又长出第二份 zip 读取。

---

## 4. 安装插件时验签（插-13、插-14、插-15、核-19）

### 4.1 现状

- 安装的路：外壳的“安装插件…”对话框 → `app.inspectPlugin`（主进程：是包文件就先解开，`crates/host/src/lib.rs:580-605`）→ 工作进程 `plugin.inspect` 读清单、算权限的指纹（`crates/kernel/src/versions.rs:183-245`）→ 确认框（`src/workbench/parts/install-dialogs.tsx:200-258`）→ `app.installPlugin`（`lib.rs:633-698`）：再解开一次、工作进程再看一次、复制到 `plugins/.tmp/`、对着副本再看一次、三次看到的编号、版本、权限指纹都一样才挪进 `plugins/<编号>/<版本>/`，然后重新扫描、记下“已确认”。
- 别的插件请求安装（`host.plugins.requestInstall`，`install_requests.rs`）：外壳弹的是同一个确认框，标题写“某插件请求安装…”，之后也是 `app.installPlugin`。**主进程分不出**这一次是用户自己选的文件，还是插件代为请求的。
- 用户手工把包复制进 `plugins/` 文件夹再“重新扫描”（或者重启），也能装上：这条路只经过主进程的索引（`crates/host/src/index.rs`）和工作进程的加载（`manifest.rs:1780` 起），不经过确认框，新版本按“已确认”的规则决定能不能用。
- **全程没有任何一处读 `signature.json`。** 全仓库只有 `pluginbuild.rs` 写它。清单的 `author` 和签名里的出版者从不核对。
- 现在没有任何从网络来的插件包：插件市场（内置插件 `org.onedesk.market`）只读本机的文件夹（它只要了 `files` 和 `plugins.install` 两个权限）。阶段 3 才有网络来源。

### 4.2 改成：在哪几步验

签名在三个地方算，用的都是格式库的 `plugin::verify_files`（§3.4），结果一样：

| 在哪 | 做什么 | 为什么在这 |
|---|---|---|
| **工作进程的 `plugin.inspect`**（`versions.rs:183`） | 算签名状态、对着出版者的记录（§4.4）判断关系，填进 `InstallPreview`（§4.6），不合规矩的直接 `valid: false` | 确认框要显示出版者，而“这个出版者是不是你自己、通讯录里核对过没有”只有工作进程知道（`identity.rs:191` `signed_by`） |
| **主进程的 `app.installPlugin`**，在“对着副本再看一次”之后、挪进 `plugins/` 之前（`lib.rs:668-677` 之后） | 对 `plugins/.tmp/` 里的副本**自己**再算一次签名，按 §4.5 的规则表决定装不装；和用户在确认框里看到的公钥比对；装上之后写出版者的记录 | 核-19 要求主进程验。真正被装进去的是这份副本，所以验的就是它；不能只信工作进程的回答 |
| **主进程刷新索引时**（`index.rs`，每次启动、每次重新扫描） | 对新出现或变了的版本算签名状态，记进索引（§4.8）；手工复制进来的版本也就有了签名状态 | 手工复制这条路不经过确认框，靠它补上 |

### 4.3 插件包的签名格式不变

`signature.json` 和签名原文（`onedesk-plugin/1`，公开规范 §15.4）**不改**。它本来就是对每个文件原样字节的指纹签名，符合 R4；`signature.json` 自己不在签名之内，所以以后往里加键（阶段 2 的设备证）不影响旧版验签，符合 R3。

验签时要核实的几点（写进公开规范 §15.4）：
1. 参加签名的文件 = 包里除 `signature.json` 和垃圾文件以外的**全部**普通文件。多一个、少一个都验不过（原文是从实际的文件算出来的，所以这一条自然成立）。
2. 路径按字节顺序排序；路径分隔用 `/`。
3. `fingerprint` 必须等于由 `publicKey` 算出的。
4. `publisher`（名字）不在签名之内，只供显示（§4.7）。
5. `format` 大于 1 → 拒绝（`tooNew`，`what: "signature"`）。

程序书构建的包和命令行打的包（附录 B31）的区别这一阶段不统一：命令行打的包没有签名，照样能从本机安装（标“未签名”）。阶段 2 给官方插件签名时统一。

### 4.4 出版者的记录

**放在哪：** `<数据目录>/plugins/.publishers.json`（和插件文件夹、索引 `.index` 在一起：插件是整个应用共用的，不属于某个工作区）。只有主进程写；工作进程只读。名字以 `.` 开头，扫描插件时本来就跳过（`index.rs` `is_hidden`、`manifest.rs:1757`）。

**格式：**

```json
{
  "format": 1,
  "plugins": {
    "com.example.todo": {
      "publicKey": "（64 位十六进制）",
      "fingerprint": "38CD CCC6 92DE 4055 3D82 EC04 13A2 A8EE",
      "name": "张三",
      "since": 1795600000000,
      "firstVersion": "0.1.0"
    }
  }
}
```

- 一个插件编号一项，**只记签了名的**。记下以后不会因为卸载了全部版本而消失（不然别人可以先骗你卸载、再装他的）。这一阶段不提供“忘掉出版者”的操作（原-18；要的话阶段 2、3 再定）。
- `name` 只是记下第一次见到时包里写的名字，供显示；判断只看 `publicKey`。
- 写法：写临时文件再改名（同 `index.rs` 的做法），在主进程的安装锁（`lib.rs:403` `install_lock`）里写。
- **第一次启动阶段 1 的版本时**：这个文件不存在，主进程扫一遍已经装着的每个版本，签名有效的按编号记下。同一个编号下有两个不同的公钥（实际上不会发生：你只有一个身份）时，这个编号**不记**，在日志里写一句，留给下一次安装去定——不因为升级而把正在用的版本停掉。
- 文件读不出、写坏了：按上一条重建，写日志。它在本机数据目录里，能改它的人本来就能改插件文件夹，不在这一层防。

### 4.5 规则表

先说三个词：
- **记录**：`.publishers.json` 里这个插件编号的那一项（§4.4）。
- **签名**：要装的这个包的签名状态：有效（公钥 K）/ 没签名 / 不对。
- **来源**：用户自己在“安装插件…”里选的本机文件或文件夹 = “本机”；别的插件经 `requestInstall` 代为请求的 = “代请求”。

按顺序查，第一条成立的就是结果：

| # | 情况 | 结果 | reason |
|---|---|---|---|
| 1 | 编号是随应用安装的插件的编号（主进程的内置清单里有这个编号；§0.2，用户已同意） | 拒绝 | `builtinPlugin` |
| 2 | 签名**不对**（`signature.json` 坏了、验不过、指纹对不上、多了或少了文件） | 拒绝 | `badSignature` |
| 3 | 签名的 `format` 太新 | 拒绝 | `tooNew` |
| 4 | 有记录（公钥 R），包**没签名** | 拒绝（插-15：从签了名变成没签名不行） | `signedBefore` |
| 5 | 有记录（公钥 R），包签名有效、公钥 K ≠ R | 拒绝（插-13：换了出版者） | `otherPublisher` |
| 6 | 有记录，K = R | 装；确认框写“同一个出版者” | — |
| 7 | 没有记录，包签名有效 | 装，装好后记下 K；确认框按已装的版本里有没有没签名的，写“第一次见到这个出版者”或“以前的版本没有签名，从这一版起只认这个出版者”（插-15：从没签名变成签了名可以） | — |
| 8 | 没有记录，包没签名，来源是“代请求”，请求的插件**不是**随应用安装的 | 拒绝（插-14） | `unsignedRequest` |
| 9 | 没有记录，包没签名，来源是“本机”，或者是随应用安装的插件（插件市场）代为请求 | 装；确认框醒目地写“未签名” | — |

几点说明：
- **第 8、9 条为什么这样分。** 插-14 说“没有签名的包只能从本机文件安装”。用户在对话框里自己选的文件当然是本机的。插件代为请求的，那个插件可能是刚从网上下载了一个包再请求安装，所以要签名；唯一的例外是随应用安装的插件市场——它只读你指定的本机文件夹，没有联网的权限，而且这一阶段官方插件都没签名，不放行的话插件市场就装不了任何官方插件。阶段 3 发行插件接替市场之后，这个例外跟着市场一起去掉。
- **程序书的“安装试用”**（`org.onedesk.program`，外置插件，经 `requestInstall`）：构建的包是用本工作区的身份签的（`pluginbuild.rs:137-140`），走第 6、7 条，不受影响（插-15 的原文）。
- **签名有效，但公钥是自己的**：照第 6、7 条，确认框写“出版者：你自己”。
- **以后接网络来源**（阶段 3）：网络来的包按“代请求”对待，并且第 9 条的例外不适用——**没有签名一律不收**（原-27）。规则表在这一阶段就写成这样，接网络来源时不用再改（核-19“在接任何网络来源之前生效”）。

**手工复制进 `plugins/` 的版本**（不经确认框）：主进程刷新索引时算出签名状态，工作进程加载时按上表第 2–5 条判断（没有来源可言，第 8、9 条不适用）：不合规矩的版本**不加载**，出现在插件列表“没能加载的包”里，原因就是上表的 reason。签名有效、还没有记录的，主进程刷新索引时记下（规则同 §4.4 的第一次启动：同一编号下出现两个公钥就都不记）。没签名、没记录的照旧加载，但要用户确认才能用（现状就是这样：D313 只有内置的版本自动确认），而且永远不自动切换（§5.3）。

### 4.6 协议的改动

全部是**加可选的字段**，旧的客户端不受影响（`crates/protocol/src/lib.rs`，改完 `pnpm gen:types`）：

```rust
/// The signing of a plugin version, as checked.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PluginSigning {
    /// `valid`, `unsigned`, `invalid`.
    pub status: String,
    /// valid: the signer's key, fingerprint, the name the package gives, and who that key is here
    /// (`self`, `checked`, `unchecked`, `unknown`, as `SignedBy.known`).
    pub public_key: Option<String>,
    pub fingerprint: Option<String>,
    pub name: Option<String>,
    pub known: Option<String>,
    /// valid: the name in the contacts when the key is there (checked or not).
    pub contact_name: Option<String>,
    /// invalid: why (`badSignature`, `tooNew`).
    pub problem: Option<String>,
}
```

- `InstallPreview`（`lib.rs:2093`）加：
  - `signing: Option<PluginSigning>`；
  - `publisher: Option<String>`：和记录的关系，`first`（第一次见到这个出版者）、`same`、`firstSigned`（以前的版本没签名）、`unsigned`（没签名，按第 9 条允许）；
  - `programs: Vec<String>`：清单里声明的外部程序，每项“名字”或“名字 → 搜索目录, …”（§5.2；空 = 不运行本机程序）。
  - 规则表第 1–5、8 条成立时 `valid: false`，`problem` 是 `invalid` + 对应的 reason。
- `PluginFolderRef`（`app.inspectPlugin`、`plugin.inspect` 的参数）加 `request: Option<String>`：代请求时外壳带上安装请求的编号。
- `AppInstallParams`（`lib.rs:2129`）加：
  - `public_key: Option<String>`：用户在确认框里看到的签名公钥（没签名就是空）。主进程验副本得到的公钥必须和它相同，否则拒绝（`changedSinceInspect`），同现在比对权限指纹的做法；
  - `request: Option<String>`：同上。主进程拿它向工作进程要 `plugin.installRequests` 的列表，找到这一项，核对 `folder` 相同，取出请求的插件编号，判断第 8、9 条。外壳不带、或者找不到这一项，按“本机”对待（外壳是用户自己的界面，插件碰不到 `app.*`，`install_requests.rs:1-5`）。
- `PluginVersion`（插件详情里每个版本那一行，`lib.rs:1843`）加 `signing: Option<PluginSigning>`、`programs: bool`。
- 新的 reason（`invalid` 之下）：`builtinPlugin`、`signedBefore`、`otherPublisher`、`unsignedRequest`、`tooNew`；`badSignature` 已有（资源包用），插件安装也用它。

### 4.7 确认框里显示什么

在现有确认框（`install-dialogs.tsx`）里、“编号@版本”那一行下面加一块“出版者”。文字（中文 / 英文），键名放在 `signing.` 和 `install.` 下面（它们都属于 §6 的受保护的组）：

**签名有效：**

| 情况 | 中文 | English |
|---|---|---|
| 是你自己 | 出版者：你自己（{fingerprint}） | Publisher: you ({fingerprint}) |
| 通讯录里有，已核对 | 出版者：{contactName}（已核对）· {fingerprint} | Publisher: {contactName} (checked) · {fingerprint} |
| 通讯录里有，未核对 | 出版者：{contactName}（未核对）· {fingerprint} | Publisher: {contactName} (not checked) · {fingerprint} |
| 不认识 | 出版者：{name}（未核对：这个名字是包里自己写的，请和出版者本人对一下指纹）· {fingerprint} | Publisher: {name} (not checked: the package names itself; compare the fingerprint with the publisher) · {fingerprint} |

再加一行关系：

| `publisher` | 中文 | English |
|---|---|---|
| `first` | 第一次安装这个出版者的这个插件。以后它的新版本必须是同一个出版者签的。 | The first version of this plugin from this publisher. Its later versions must be signed by the same publisher. |
| `same` | 和已经装着的版本是同一个出版者。 | The same publisher as the versions already installed. |
| `firstSigned` | 这个插件以前的版本没有签名。从这一版起只认这个出版者。 | Earlier versions of this plugin were not signed. From this version on, only this publisher is accepted. |

**没签名（第 9 条）**：一条警示横幅（`Banner tone="warning"`）：

> **未签名。** 没法确认这个包是谁做的、路上有没有被改过。只在你清楚它的来历时安装。以后这个插件的新版本，每次都要你确认。
> *Not signed. There is no way to tell who made this package or whether it was changed on the way. Install it only if you know where it came from. Every later version of this plugin will need your confirmation.*

**拒绝时**（标题照旧“这个包不能安装”，横幅里的文字）：

| reason | 中文 | English |
|---|---|---|
| `badSignature` | 这个包签名之后被改过，或者签名坏了。不能安装。 | This package was changed after it was signed, or its signature is damaged. It cannot be installed. |
| `otherPublisher` | 这个插件已经装过 {name}（{fingerprint}）签的版本。这个包是另一个出版者签的，不能安装。 | Versions of this plugin signed by {name} ({fingerprint}) are installed. This package is signed by another publisher and cannot be installed. |
| `signedBefore` | 这个插件以前的版本是签了名的，这个包没有签名，不能安装。 | Earlier versions of this plugin were signed; this package is not. It cannot be installed. |
| `unsignedRequest` | 这个包没有签名。别的插件代为安装的包必须有签名。如果你清楚它的来历，可以自己用“安装插件…”从文件安装。 | This package is not signed. A package another plugin asks to install must be signed. If you know where it came from, install it yourself with “Install a plugin…”. |
| `builtinPlugin` | 这个插件随 OneDesk 一起安装，只能随 OneDesk 更新。 | This plugin comes with OneDesk and is updated only with OneDesk. |
| `tooNew`（`what: signature`） | 见 §3.8 | 见 §3.8 |

`otherPublisher` 的 `{name}`、`{fingerprint}` 是记录里的（`params.name`、`params.fingerprint`）。

**插件详情**（插件页每个版本那一行）：在版本号旁边加一个小标记：“已签名 · {名字}” / “未签名”；带外部程序的加 §5.2 的标记。名字的取法同上表（通讯录里有的用通讯录的名字）。

### 4.8 索引的改动

`plugins/.index`（`crates/host/src/index.rs`）升到 `version: 2`：每一项加

```json
"signing": { "status": "valid", "publicKey": "…", "fingerprint": "…", "name": "…" }
```

（`unsigned` 时只有 `status`；`invalid` 时有 `status` 和 `problem`。）

- 何时重算：这一项是新的，或者 `manifest.json`、`signature.json` 两个文件的修改时间或大小有一个变了（现在只看 `manifest.json`）。重算要读这个版本的全部文件算指纹；插件包最大 200 MB（`install.rs:8`），通常几十 KB，只在变化时算一次。
- 旧的 `version: 1` 索引读到时整个作废、重扫一遍（`manifest.rs:1741-1744` 已经是这样处理不认识的版本）。
- 工作进程读到的签名状态放进 `Plugin`（`manifest.rs:625` 附近加 `pub signing: formats::sigfile::Signing`）。没有索引、直接扫文件夹时（`read_root` 的后半），工作进程用 `plugin::verify_files` 自己算。
- 工作进程按 §4.5 第 2–5 条判断要不要加载时，读 `.publishers.json`。

### 4.9 阶段 2 怎么接上

- 阶段 2 里，出版者从“一把公钥”变成“人或单位的根指纹”。`.publishers.json` 的每一项升成记根指纹：
  - 身-10 把现有的工作区钥匙**直接升为根钥匙**，所以这一阶段记下的公钥，就是阶段 2 那个人的根公钥，记录原样有效，只是多记一个字段。
  - 插件包的 `signature.json` 加设备证（R3 允许加）；验签变成“设备签名 + 设备证连到记录里的根”。规则表第 5、6 条的“K = R”换成“连到同一个根，或者有换钥声明连着”；换钥要按身-14 提示用户确认一次。
- 官方插件到阶段 2 用官方的单位身份签名。这一阶段它们没签名、没有记录，所以阶段 2 第一次装签了名的官方插件时走第 7 条（“以前的版本没有签名，从这一版起只认这个出版者”），不会被拒（第十二章阶段 1 的说明正是为此）。
- 插-19（编号前缀属于出版者）在阶段 2 做；那时 §0.2 推荐的第 1 条可以并进前缀的规则。
- 插-20（权限确认按设备记）在阶段 4、5 做；这一阶段确认仍记在工作区的库里。

### 4.10 测试

**主进程**（`crates/host/tests/host.rs`，用临时目录；测试钥匙在内存里生成）：
- 改一个字节的签名包（解开改 `main.js` 一个字、再打包）→ `badSignature`，`plugins/<编号>/` 下没有新版本，`.tmp` 清空。
- 多放一个文件、删掉一个文件的签名包 → `badSignature`。
- 先装 K 签的 0.1.0，再装 K 签的 0.2.0 → 成功；再装 K2 签的 0.3.0 → `otherPublisher`；再装没签名的 0.4.0 → `signedBefore`。
- 先装没签名的 0.1.0（本机），再装 K 签的 0.2.0 → 成功，记录写下 K；再装没签名的 0.3.0 → `signedBefore`。
- 没签名、来源“代请求”、请求者不是内置插件 → `unsignedRequest`；请求者是内置插件 → 成功。
- 确认框看到的公钥和副本的不同（看完之后把文件夹换成另一个人签的）→ `changedSinceInspect`。
- `builtinPlugin`。
- 第一次启动：插件文件夹里已有签了名的版本、没有 `.publishers.json` → 建出来，内容正确；同一编号两个公钥 → 不记，两个版本都照旧能加载。
- 手工复制进来的、换了出版者的版本 → 刷新索引后不加载，“没能加载的包”里原因是 `otherPublisher`。
- 索引 `version: 1` → 作废重扫；`signature.json` 变了 → 那一项重算。

**工作进程**（`crates/kernel/tests/`）：`plugin.inspect` 对三种签名状态、四种 `known`、四种 `publisher` 关系各给出正确的 `InstallPreview`。

**界面**（`e2e/`，改现有的安装测试或新加 `e2e/install-signing.spec.ts`，用 `e2e/fixtures/` 里新加的三个包：签了名的、改坏的、没签名的）：确认框里出现出版者那一块和对应的文字；改坏的包显示“签名之后被改过”，“安装”按钮不可用；没签名的显示“未签名”横幅。截图写到 `test-results/screenshots/`。

---

## 5. 带外部程序的插件；自动切换的条件（插-17、插-18）

### 5.1 现状

- 清单的 `requires.programs`（`manifest.rs:201-245`）声明要运行的本机程序：系统程序（按名字在固定目录里找，可以加最多 8 个搜索目录 `searchPaths`）或插件自带的程序。
- 权限的“原子”（`manifest.rs:642-700` `permission_atoms`）里有 `programs:<名字>`、`programs:<名字> (plugin)`，**没有搜索目录**。所以：确认框里不列搜索目录（待办原 L161）；一个新版本只是多加了搜索目录（比如加一个 `~/Downloads/*`），权限的指纹不变，被当作“权限是子集”而**自动切换**过去。
- 确认框里对 `programs` 已经有一段说明（`install-dialogs.tsx` 的 `ProgramsNotice`，文字键 `programs.warning`：“它会运行外部程序，那些程序能碰到你在这台电脑上能碰到的一切”），插件详情、市场列表里没有。
- 自动切换（D303，`versions.rs:84-88`、`:289-325`）：新版本的权限是某个已确认版本的子集（或者没有任何权限），就算“已确认”，没被固定版本的插件会自动切换过去。**不看签名、不看出版者、不看带不带外部程序。**
- 这样写的地方有三处：`version_confirmed`（判断能不能用）、`refresh_active`（启动和扫描后挑用哪个版本）、`auto_switch`（切换到更新的版本）。

### 5.2 标明带外部程序的插件（插-17）

**怎么算“带外部程序”：** 清单的 `requires.programs` 不是空的。

**权限原子加搜索目录**（解决原 L161）：每个系统程序的每个搜索目录加一个原子 `programs:<名字> in <目录>`，例如 `programs:psql in /opt/homebrew/opt/libpq/bin`。于是：
- 确认框、插件详情的权限列表里，`programs` 一项的说明变成“psql、ssh、docker；在这些地方找 psql：/Library/PostgreSQL/*/bin、/opt/homebrew/opt/libpq/bin、…”（以数据源插件 `plugins-external/org.onedesk.datasource/manifest.json:19-41` 为例）。
- 新版本多加一个搜索目录 = 多了一个原子 = 不是子集，确认框里标“新”。

**标记出现在三处**，同一句话：

> **这个插件会运行本机程序，不受沙箱限制。** 它运行的程序能碰到你在这台电脑上能碰到的一切。它的新版本每次都要你确认，不会自动切换。
> *This plugin runs programs on this computer, outside the sandbox. Those programs can reach everything you can reach on this computer. Each new version needs your confirmation; it is never switched to automatically.*

| 在哪 | 怎么显示 |
|---|---|
| 安装确认框 | 现有的 `ProgramsNotice` 改成上面这句（危险色的横幅），下面列出程序和搜索目录 |
| 插件详情 | 插件名下面一条同样的横幅；版本那一行加小标记“会运行本机程序” |
| 插件市场的列表 | 市场插件（内置 `org.onedesk.market`）自己读清单，它在每一项旁边加一个标记，文字在它自己的语言文件里（它是随应用安装的插件，文字不会被外置语言插件改，§6）。市场插件版本加一，写 `CHANGELOG` |

### 5.3 自动切换的四个条件（插-18）

把“能不能用”和“能不能自动切换过去”分开：

```
明确确认过(p) = 这个工作区记着 confirmed.<p 的版本>，而且记下的权限包含 p 现在的全部权限
自动可接(p)   = 四条同时成立：
                 ① p 的签名有效；
                 ② p 的公钥 = 出版者记录里这个插件的公钥（§4.4）；
                 ③ p 的权限是某个已确认版本的子集（或者 p 没有任何权限）；
                 ④ p 不带外部程序。
能用(p)       = 明确确认过(p) 或 自动可接(p) 或 p 没有任何权限且这个工作区从没见过这个插件（第一次见到时启用，现状 `first_sight_blocking`）
```

- `auto_switch`（`versions.rs:289`）只切到满足 **明确确认过 或 自动可接** 的更新版本。四条有一条不满足，就不自动切换：新版本出现在插件详情里，标“需要你确认”，并说明原因（下表）；用户点“允许并使用”（现有的 `plugin.confirmPermsTitle` 对话框）就是明确确认。
- `refresh_active` 的“换不到存下的版本时挑最新的能用的”同样只挑**能用**的。
- 用户固定了版本的，照旧不切换（不变）。
- 内置插件的版本由主进程报来、记成明确确认（D313，`versions.rs:140-147`），不变：它们随应用的安装包来，由应用自己的签名保证（插-16）。

“需要你确认”的原因（插件详情里的一行，新文字键 `plugin.needsConfirm.*`，属于受保护的组）：

| 原因 | 中文 | English |
|---|---|---|
| 没签名 | 新版本 {version} 没有签名，需要你确认后才使用。 | Version {version} is not signed; it is used only after you confirm. |
| 带外部程序 | 新版本 {version} 会运行本机程序，每个新版本都需要你确认。 | Version {version} runs programs on this computer; every new version needs your confirmation. |
| 多要了权限 | 新版本 {version} 要了新的权限，需要你确认。（现有的说法） | （现有的说法） |

（“换了出版者”不会出现在这里：那样的版本根本装不进来，§4.5。）

### 5.4 已经在用的版本不受影响（一次性的补记）

升级到这一阶段的版本后，第一次打开每个工作区时（`first_sight_blocking` 里；做过之后在每个插件的状态里记一项 `confirmRule = 2`，以后不再做）：

- 对每个插件，**正在使用的那个版本**如果按旧规则算“已确认”而没有明确确认的记录，就补记一条 `confirmed.<版本>`，内容是它现在的权限原子（包括新加的搜索目录原子）。
- 这样：今天在用的插件明天照样能用，不会因为规则变严而突然停用；规则变严只影响**以后出现的新版本**。
- 没在用的旧版本不补记。
- 这一步通过写入管线的一条 `PluginStates` 命令完成（`Actor::Core`），留审计；不改库的结构，不需要迁移。

### 5.5 测试

`crates/kernel/tests/`（用内存库、临时的插件文件夹）：
- 签了名（K）、权限是子集、不带程序的新版本 → 自动切换。
- 同上但没签名 → 不切换，详情里原因是“没签名”；用户确认后切换。
- 同上但带外部程序（权限完全没变）→ 不切换，原因“带外部程序”。
- 只多了一个搜索目录 → 不是子集，不切换，确认框里 `programs` 标“新”。
- 固定了版本 → 什么都不切。
- 补记：一个按旧规则“子集”而启用的、没签名的版本，在升级后的第一次打开时被补记为明确确认、照常能用；`confirmRule` 记下后再打开不重复做。
- 内置插件的新版本（主进程报的）照旧自动确认并切换。

---

## 6. 语言插件不能改写安全提示（插-21）

### 6.1 现状

- 外壳自带英语（`src/workbench/i18n/en-US.ts`，约 1290 条）；别的语言由语言插件提供一张“键 → 文字”的表（清单 `contributes.languages[].shell`），外壳把它整个盖在英语上，**没有受保护的键**（`src/workbench/i18n/index.tsx:56-71` `build`）。
- 内核（`crates/kernel/src/i18n.rs:31-53`）列出启用的插件提供的语言；同一种语言有几个插件时，**编号小的那个生效**；英语不许被替换。
- 内核知道哪些版本是随应用安装的（主进程每次启动报给它的内置清单，`kernel.rs:48` `cfg.builtin`，形如 `<编号>@<版本>`）。
- 随应用安装的语言插件：中文 `plugins/org.onedesk.lang.zh-cn`。日文 `plugins-external/org.onedesk.lang.ja-jp` 是外置的，单独发包。

### 6.2 改成

1. **内核**：
   - `LanguageInfo`（协议 `lib.rs:3189`）加 `builtin: bool`（加可选字段；`#[serde(default)]`）：提供它的插件版本在内置清单里。
   - 同一种语言有几个插件时：**随应用安装的优先**，其次才是编号小的（`i18n.rs:34-46`）。
   - 内核不认识任何界面文字的键，也不过滤键（硬性规则 4：内核不含界面文字）。
2. **外壳**：
   - 新文件 `src/workbench/i18n/protected.ts`：受保护的键的清单（前缀和整键），见 §6.3。
   - `build(locale, texts, builtin)`：`builtin` 为假时，受保护的键**不采用**覆盖表里的文字，一律用英语。
   - `I18nProvider` 从 `i18n.languages` 拿到当前语言的 `builtin`，传给 `build`。
3. 这样“只采用随应用安装的语言”的判断只有一处（内核报的 `builtin`），键的清单只有一处（外壳的 `protected.ts`），都不认识具体的插件。

### 6.3 受保护的几组文字

插-21 列的四组，加上本阶段新加的：

| 组 | 键 | 是什么 |
|---|---|---|
| 安装确认 | `install.*`、`programs.*`、`pages.warning` | 安装确认框的全部文字、带外部程序的说明、借用别的插件页面的说明 |
| 权限说明 | `kernel.permission.*`、`plugin.permission*`、`plugin.confirmPerms*`、`plugin.unconfirmed`、`plugin.needsConfirm.*` | 每种权限叫什么、确认新版本权限的对话框、“需要你确认”的原因 |
| 签名和出版者 | `signing.*`（新）、`stamp.valid`、`stamp.invalid`、`stamp.unsigned`、`contact.checked`、`contact.unchecked`、`contact.checkedSwitch`、`contact.checkedHint` | 签名有效 / 未签名 / 签名不对、出版者是谁、核对过没有 |
| 导入确认 | `package.*`、`letter.*` 里导入和收件确认的部分、`transfer.import*` | 导入资源包、收来件、整库导入的确认和拒绝原因 |
| 上面这些操作的错误说明 | §3.8、§4.7 列出的 reason 对应的错误文字的键（在 `kernel-texts.ts` 的 `KERNEL_ERRORS` 里指到的那些） | 版本太新、签名不对、换了出版者等 |

为了不漏：`protected.ts` 旁边加一个测试 `protected.test.ts`，把 `install-dialogs.tsx`、插件详情的权限和版本部分、资源包和来件的导入对话框、整库导入对话框里用到的每一个 `t("…")` 键扫出来，断言它们都在受保护的清单里；`KERNEL_ERRORS` 里上述 reason 对应的键也都在。以后有人在这些地方加新文字而忘了加进清单，测试就失败。

### 6.4 现有的两个语言插件

- **中文**（内置）：不受影响；它的受保护的键照常生效。本阶段新加的文字（§3.8、§4.7、§5.2、§5.3）加进 `plugins/org.onedesk.lang.zh-cn/shell/zh-CN.json`，版本加一，写 `CHANGELOG`。
- **日文**：照 §0.3 的选择。
  - 选甲（推荐）：`plugins-external/org.onedesk.lang.ja-jp` 整个挪到 `plugins/org.onedesk.lang.ja-jp`（版本加一，写 `CHANGELOG`），从外置插件的发布清单里去掉；打包脚本 `scripts/prepare-bundle.sh` 本来就把 `plugins/` 下的全部插件打进安装包，不用改。新文字同样加日文。
  - 选乙：不挪。新文字照样加日文（外置时不生效，挪回内置时就生效）。
- 两者都要通过现有的“内置语言插件各语言的键相同”的一致性检查（`pnpm plugin:check-all`）。

### 6.5 测试

- `src/workbench/i18n/overlay.test.tsx` 加：同一张覆盖表，`builtin: true` 时受保护的键用覆盖的文字；`builtin: false` 时受保护的键回到英语、不受保护的键照常用覆盖的文字。
- `protected.test.ts`（§6.3）。
- 内核：两个插件都提供 `zh-CN`，外置的编号更小 → 生效的是内置的；`LanguageInfo.builtin` 正确。
- 界面：装一个只含 `install.confirmTitle` 的外置测试语言插件（`e2e/fixtures/`），切到它的语言，确认框标题是英语。

---

## 7. 待办里挂在阶段 1 的条目（`docs/handoff/todo.md`）

| 条目 | 核实的结果 | 做法 |
|---|---|---|
| 导入的指纹还是 FNV-1a | **安装和导入给用户确认的指纹早已是 SHA-256**（D359）：插件权限的指纹 `manifest.rs:734`，整库导入的指纹 `workspace_transfer.rs:673`。还在用 FNV-1a 的只剩两处：①文件读写的“版本标记”`basis`（`files.rs:140`、`:270`、`:320`，插件读一个文件时拿到它，写回时交回来，用来发现“别人在这期间改过这个文件”）；②插件清单的缓存比较 `manifest_hash`（`manifest.rs:974`、`:1787`，重新扫描时同一版本的清单没变就沿用已经解析的结果）。两处都不是给人确认的，但 FNV-1a 能被故意凑出相同的值：①可以让一次覆盖别人修改的写入不被发现，②可以让一个内容变了的清单被当作没变 | 两处都换成 SHA-256（`util::sha256_hex`）；删掉 `util::fingerprint`。`basis` 对插件是不透明的文字，写法从“16 位十六进制-长度”变成 64 位十六进制：升级前拿到、升级后才交回的 `basis` 会被当作“文件变了”而拒绝一次（`conflict`），插件重新读一遍即可，写进 `CHANGELOG` 式的说明（手册 `docs/plugins/` 里 `files.readText` 一节）。测试：`basis` 是 64 位十六进制；内容不变时相同，变一个字节时不同 |
| 语言插件可以覆盖任何界面文字 | 同 §6.1 | §6 |
| 安装确认里不列系统程序的搜索目录 | 同 §5.1：不列，也不在权限的指纹里 | §5.2 |
| 放置期间插件能用全部宿主权限 | 已经由 D394 收紧，见 §0.5 | 按 §0.5 的选择：推荐从待办里删掉，写一句原因 |
| `resources.search` 的全文条件可当探测器 | 仍然成立：`reach.rs:278-317`，按文字搜索比对正文；摘要对没有读权限的类型清空（`reach.rs:301-306`），但“搜得到 / 搜不到”和 `total` 照样告诉它；全仓库只有集合插件用文字条件（`plugins-external/org.onedesk.collection/main.js:72`、`:92`） | 按 §0.4 的选择。推荐甲：`kernel.permission.resourcesAll` 的英文、中文、日文改成“读取工作区里所有资源的名称、类型和位置；能按文字查出哪些资源里有这段文字（看不到内容本身）”。这一组文字属于受保护的组（§6.3） |
| 读资源包不查加密标志和校验和……版本不对时只报笼统的错 | 同 §3.7 | §3.7、§3.8 |
| 签名盖的是“内核重新写一遍的结果” | 同 §0.1 | §3.5 |

公开规范附录 C1、C2（规范写法的 JSON 里键的顺序、浮点数怎么写）和阶段 0 §4 第 9 条：选 §0.1 的甲之后，资源包第 2 版**不再需要**规范写法的 JSON。它只剩两处用途：第 1 版资源包的签名（冻结，只读）、签章的内容摘要（`stamps.rs:49`，只在本工作区里验，阶段 2 改签章时一并按 R4 重定）。本阶段在格式库的样本测试里，用一组含小数、含非 ASCII、含需要转义的字符的 `body` 固定住第 1 版的写法（就是 `serde_json` 1.0 现在的输出），公开规范 §1.3 写明“第 1 版的写法以样本为准”，附录 C1、C2 标为“已用样本固定”。

---

## 8. 分几步做、每步之后怎么查

照 [stages/README](README.md) §1.3 设好 `CARGO_TARGET_DIR` 等环境变量。每一步做完都编译、跑对应的测试，然后提交一次（`pnpm check` 全过才提交）。

| 步 | 做什么 | 做完查什么 |
|---|---|---|
| **0** | 用**现在的**代码生成 §3.9 的样本文件，提交进 `crates/formats/tests/data/`（只加文件，不改代码；这一步可以先建一个只有样本、没有代码的 `crates/formats` 文件夹） | 样本都在；`git diff` 只有新文件 |
| **1** | §2 编号换随机源；§7 两处 FNV-1a 换 SHA-256 | `cargo test -p onedesk-kernel`、`cargo test -p onedesk-host` 通过 |
| **2** | 建 `crates/formats`，按 §3.3 把代码搬过去；内核、主进程改用它。**只搬不改**行为，唯一的例外是 §3.7 的收紧和 §3.8 的 `tooNew` | 全部 Rust 测试通过；样本测试通过；`pnpm lint` 的新检查通过（§3.10）；`crates/kernel/src/packages.rs` 里不再有 zip 代码 |
| **3** | 资源包、来件的第 2 版（§3.5）：写一律第 2 版，第 1 版只读 | 格式库和内核的测试（§3.9）通过；用样本 `v1-student.odpack` 在真内核里导入、再导入新印的第 2 版更新成功 |
| **4** | 安装验签（§4）：格式库 `plugin`、索引第 2 版、`.publishers.json`、工作进程的 `inspect`、主进程的 `installPlugin`、协议字段、确认框和插件详情 | §4.10 的测试通过；`pnpm gen:types` 后 `pnpm typecheck` 通过 |
| **5** | 外部程序的标记和搜索目录、自动切换的四个条件、一次性补记（§5）；市场插件加标记 | §5.5 的测试通过；`pnpm plugin:check-all` 通过 |
| **6** | 受保护的文字（§6）；日文插件按 §0.3 处理；新文字的中文、日文 | §6.5 的测试通过 |
| **7** | 文档（§9.1）；整套 `pnpm check`；走查脚本跑一遍（`ONEDESK_WALKTHROUGH=1 …`，[stages/README](README.md) §1.3）没有退步；从“新建”开始在真内核里走：建一本书 → 发布 → 在另一个工作区导入；程序书构建插件 → 安装试用 → 改坏再装 | `pnpm check` 全过；走查报告和阶段 0 的比没有新的失败 |

第 4、5 步改协议，要先跑 `pnpm gen:types`；它们和第 6 步都改外壳文字，同一时间只有这一个会话改 `src/workbench/i18n/`。

---

## 9. 接口变更、文档和依赖

### 9.1 要跟着改的文档（同一次提交里改，[stages/README](README.md) §1.2）

- `docs/book-spec/book-spec.md`：§1.3（R4；规范写法的 JSON 只用于第 1 版）；§9（第 2 版：`signature.json`、`package.json` 去掉两个键、签名原文；第 1 版标“只读”）；§9.1 的读的一方的要求改成 §3.7 的表；§9.4 第 3 条（对不上的文件整个包拒绝）；§12.3（`tooNew`）；§13（来件、回件第 2 版）；§15.4（验签时核实的五点）；§15.5 整节改写成“安装时验签”（§4.5 的规则表）；§18（R1–R8；§18.2 现状表；§18.3 的三条出入标为已解决或说明）；§19 去掉“安装时验签”“格式库”“编号的随机源”三行；附录 B2、B3、B32、B34、B35 标“已改（阶段 1）”；附录 C1、C2 见 §7 末。草案号升 0.3。
- `docs/plugins/spec.md` 和插件作者手册：安装时验签的规则；没签名的包只能从本机装；自动切换的四个条件；`basis` 的写法变了；搜索目录算权限；`requestInstall` 代为安装的包要签名。
- `docs/manual/`（用户手册）：安装插件一节加“出版者”“未签名”的说明；导入资源包一节加“版本太新”。
- 总设计各章的条文状态（做完之后，[stages/README](README.md) §4 第 2 条）：核-9、核-10、核-11、核-19、插-13、插-14、插-15、插-17、插-18、插-21 从〔新增〕〔要改〕改成〔已有〕；核-10 补上 R4 一句；第三章 §2.2 表里 `util.rs` 一行的“编号的随机源要换”删掉；核-11 里“主进程另一套读 `/dev/urandom`”改成“已在阶段 0 并掉”。
- `docs/handoff/todo.md`：阶段 1 一节逐条写结论后删去。

### 9.2 拟写进 `docs/decisions.md` 的条目

编号接着写进去时的最后一号往下取（现在最后是 D502；另一个会话可能同时在加，所以这里暂记为 D-1 到 D-7）。

- **D-1** 资源编号用系统随机源（核-11）：`util::new_id` 取 `getrandom` 的 16 字节，写法不变（32 位小写十六进制），已有编号不变；随机源坏了就停，不退回别的来源。保留字段的盐跟着变成系统随机的。
- **D-2** 格式库 `crates/formats`（`onedesk-formats`，核-9）：资源包、来件、回件、身份卡、插件包签名、zip 读写搬出内核；依赖只许 `serde`、`serde_json`、`sha2`、`ed25519-dalek`、`flate2`、`crc32fast`（都已在依赖里，不加新包）；不依赖数据库、沙箱、异步运行时、协议包；内核和主进程共用一份严格的 zip 读取。
- **D-3** 文件格式的版本规则 R1–R8（核-10），其中 R4：签名一律盖原始字节。资源包、来件、回件出第 2 版：签名单独放在 `signature.json`，签名原文 `onedesk-package/2` 列出其余每个条目原样字节的 SHA-256；`package.json` 不再有 `publisherKey`、`signature`；不认识的键忽略并在签名之内。第 1 版只读不写，代码冻结，用样本守住。旧版 OneDesk 读不了第 2 版（用户 2026-11-27 选 §0.1 的甲）。修改阶段 0 §4 第 2 条“等用户确认”的状态。
- **D-4** 读包收紧：加密、数据描述符、zip64、分卷、重名、CRC、本地头和中央目录不一致一律拒绝；内容和编号对不上的文件整个包拒绝（`blobMismatch`，以前悄悄跳过）；版本太新给 `tooNew`（带 `what`、`format`、`known`）。
- **D-5** 安装插件时验签（插-13、插-14、插-15、核-19，修改 D312 的安装流程）：工作进程的检查、主进程对副本的检查、索引刷新三处用同一套验法；出版者记在 `plugins/.publishers.json`（只记签了名的，不随卸载消失）；规则表见阶段 1 设计 §4.5；别的插件代为请求安装的包必须签名，随应用安装的插件市场除外（阶段 3 市场并入发行时去掉）；随应用安装的插件的编号不接受外来的包（用户 2026-11-27 同意）。协议：`PluginSigning`；`InstallPreview.signing/publisher/programs`；`PluginFolderRef.request`；`AppInstallParams.publicKey/request`；`PluginVersion.signing/programs`；reason `builtinPlugin`、`signedBefore`、`otherPublisher`、`unsignedRequest`、`tooNew`。索引 `.index` 升到第 2 版。
- **D-6** 自动切换的四个条件（插-17、插-18，修改 D303、D299 里“权限是子集即已确认”）：同一出版者、签名有效、权限是子集、不带外部程序；带外部程序的每个新版本都要确认；系统程序的搜索目录算进权限（`programs:<名字> in <目录>`）；升级时正在使用的版本补记为明确确认（插件状态里记 `confirmRule = 2`）。`files` 的 `basis` 和清单缓存比较从 FNV-1a 换成 SHA-256。
- **D-7** 受保护的界面文字（插-21，修改 D379 的“覆盖表整个盖在英语上”）：安装确认、权限说明、签名和出版者、导入确认几组文字只用随应用安装的语言插件的译文；`LanguageInfo.builtin`；同一种语言随应用安装的插件优先；键的清单在外壳 `src/workbench/i18n/protected.ts`，有测试防漏。日文语言插件改为随应用安装；`resourcesAll` 的说明写明能按文字查到哪些资源里有这段文字（功能不变）；待办“放置期间的权限”关闭（D394 已收紧）。以上用户 2026-11-27 同意。

### 9.3 依赖（硬性规则 9）

**不加新的第三方包。** 格式库用的六个包都已经在 `Cargo.lock` 里、许可都在允许的范围：

| 包 | 现在谁在用 | 许可 |
|---|---|---|
| `serde`、`serde_json` | 全部 | MIT / Apache-2.0 |
| `sha2` | 内核（D359） | MIT / Apache-2.0 |
| `ed25519-dalek` 2 | 内核（D489 第⑫步） | BSD-3-Clause |
| `flate2` 1 | 主进程 `crates/host`（D456） | MIT / Apache-2.0（它用的 `miniz_oxide` 是 MIT / Zlib / Apache-2.0） |
| `crc32fast` 1 | 主进程 `crates/host` | MIT / Apache-2.0 |

只是“谁依赖谁”变了：内核从此经格式库间接依赖 `flate2`、`crc32fast`（内核自己的 CRC 实现删掉）。D-2 里写明这一点。`getrandom` 0.3 已是内核的直接依赖，不变。

---

## 10. “做完”的验收清单

第十二章的三条，加上本设计的：

- [x] **改一个字节的插件包装不上**：确认框说“签名之后被改过”，“安装”不可用；手工复制进插件文件夹的也不加载。
- [x] **换了出版者的新版装不上**：说明已装版本的出版者是谁。
- [x] **没签名的包只能从本机装，并且写着“未签名”**；别的插件代为请求的没签名的包装不上（插件市场除外）。
- [x] 从签了名变成没签名的新版装不上；从没签名变成签了名的可以装，之后只认这个出版者。
- [x] 带外部程序的插件在确认框、插件详情、市场列表里都有标记；确认框列出搜索目录；它的新版本即使权限没变也不自动切换。
- [x] 自动切换只在四个条件都满足时发生；升级前在用的插件升级后照常能用。
- [x] 外置语言插件改不了受保护的文字（界面测试）；同一种语言随应用安装的优先。
- [x] 资源包、来件、回件写出的是第 2 版；第 1 版的样本照旧能导入、能验章、能被第 2 版更新；在第 2 版的 `package.json` 里加一个不认识的键再签名，读得出、验得过。
- [x] 内容和编号对不上的图片、加了密码的条目、重名的条目、CRC 错的条目：整个包拒绝，并说明原因。
- [x] 版本太新的包、身份卡、签名：说“请先更新 OneDesk”。
- [x] 资源编号来自系统随机源；内核、主进程里没有第二处生成随机编号的代码。
- [x] `crates/formats` 不依赖数据库、沙箱、异步运行时、协议包（`pnpm lint` 查）；内核、主进程里没有 zip 代码。
- [x] `pnpm check` 全过；走查没有退步。
- [x] §9.1 的文档都改了；§9.2 的决定都写进 `decisions.md`；总设计里这些条文的状态改成〔已有〕。

## 11. “用过”：请你试的事

做完以后，请你自己试这几件（每件几分钟）：

1. **程序书签名、安装、升级。** 先在“我的身份”建好身份（§13 第 12 条）。在程序书里做一个小插件，“构建”出 0.1.0，“安装试用”；改一点，构建 0.1.1，再装。看确认框：出版者是“你自己”，第二次写“和已经装着的版本是同一个出版者”。
2. **改坏一个包。** 把那个 `.odplugin` 改名成 `.zip` 再在访达里双击解开，用文本编辑打开 `main.js` 改一个字，存好，选中整个文件夹“压缩”，再用“安装插件…”装这个压缩包。应该说“签名之后被改过”，装不上。
3. **换出版者。** 新建第二个工作区，给它建一个**不同的身份**，在里面用同一个程序书（同一个插件编号）构建 0.2.0，回到第一个工作区装它。应该说“已经装过你自己签的版本，这个包是另一个出版者签的”。
4. **没签名的包。** 用“安装插件…”装一个外置的官方插件（`dist/plugins/` 里的 `.odplugin`）：确认框里有“未签名”的横幅，能装。
5. **带外部程序的插件。** 装数据源插件：确认框里有“会运行本机程序”的横幅，并列出它在哪些目录里找 `psql`、`docker`。
6. **发书和收书。** 发布一本书的新版，在另一个工作区导入；再拿阶段 1 之前导出过的旧包（如果有）导入。两种都应该能导入，签名都是“有效”。
7. **语言。** 界面切到中文和日文各看一遍安装确认框：文字都是这种语言，没有英文混进来。

记下任何看不懂的话、不对的地方，清零之后这一阶段才算“用过”。

---

## 12. 和第一章逐条的对照

| 条文 | 这一阶段怎么守 |
|---|---|
| 原-1、原-2 | 不加任何具体功能；格式库、验签都不认识任何具体插件 |
| 原-3 到原-11（书） | 不碰书和角色。资源包第 2 版的字段含义和第 1 版完全相同；版权页（发布、重印）、来件的逻辑都留在原来的插件和内核模块里，只换了“写出文件”这一步 |
| 原-12 到原-17（产品要求） | 不涉及新的资源和页面。确认框、插件详情只多了说明，没有新的入口和设置（原-16） |
| 原-18（不乱加东西） | 本设计在总设计之外加的东西，都列在 §0 请你定：§0.2 自带插件的编号、§0.3 日文插件、§0.4 搜索的说明；“插件代为请求的包要签名（插件市场除外）”是插-14 的具体写法，写在 §4.5；一次性补记（§5.4）是为了不改坏现有的功能。没有加任何总设计没写的功能 |
| 原-19（从“新建”走一遍） | 第 7 步从“新建”建书、发布、导入；程序书从新建开始构建、安装（§8） |
| 原-20、原-21（内核要小） | 格式库从内核里抽出几百行（zip、包、身份卡、签名的写法），内核只留要读写库的部分；格式库是纯的读写和验签，不依赖数据库和沙箱，以后手机、服务器都能直接用 |
| 原-22（核心和模块） | 格式库不属于内核的任何一层，是内核和主进程共用的底层库（核-9） |
| 原-23（一条写入管线） | 补记确认（§5.4）、记出版者以外的一切写入照旧走管线；`.publishers.json` 和索引一样是主进程管的插件文件夹里的文件，不是工作区的数据 |
| 原-24（密钥只在钥匙串） | 私钥不进格式库（`Signer` 只交出签名）；`signature.json`、`.publishers.json` 里只有公钥 |
| 原-25（策略只能加严） | 所有改动都是收紧；一次性补记只承认用户已经在用的版本，不放宽任何以后的情况 |
| 原-26（离开本机的加密） | 不涉及（加密在阶段 2） |
| 原-27（来路要验明） | 这一阶段的主体：插件包验签；没签名只在“用户亲手从本机安装”时收并标明；资源包第 2 版签名盖原始字节，改一个字都验得出 |
| 原-28（服务器） | 不涉及。格式库就是以后服务器和内核共用的那一份（核-9） |
| 原-29（先设计后开发） | 本文件；确认之前不写代码 |
| 原-30（做完先用过） | §11 |
| 原-31 / 硬性规则 1 | 格式库、内核、主进程不出现具体插件的名字（`pnpm lint` 把格式库加进检查） |
| 硬性规则 2 | 不改插件的工作方式；市场插件的标记由它自己经视图树显示 |
| 硬性规则 3 | 确认框、插件详情只用现有的 `Banner`、`Badge`、`Text` 等基础组件，不写新样式 |
| 硬性规则 4 | 新文字都在 `src/workbench/i18n/` 和语言插件里；内核只给 reason 码和 `builtin` 标记 |
| 硬性规则 5 | 文字已按核-24 改好，本阶段不动 |
| 硬性规则 6 | 不改库的结构，不加迁移（补记确认写的是插件状态的行；`confirmRule` 也是插件状态的一行） |
| 硬性规则 7 | 同原-24 |
| 硬性规则 8 | 新测试只用内存库、临时目录、内存里生成的测试钥匙；样本的私钥不入库 |
| 硬性规则 9 | 不加新依赖（§9.3） |
| 硬性规则 10 | 协议、清单之外的文件格式、宿主接口的变更都列在 §9.2，写进 `decisions.md` |

---

## 13. 开发中发现的出入（1-开发，2026-11-28）

做的过程中发现设计没写到或者写得不对的地方，按 README §1.2 记在这里。都是小处，不改功能。

1. **访达“压缩”出来的 zip 用了“数据描述符”（Z5）。** 设计 Z5 写的是“第 3 位为 1 一律拒绝”。实测 macOS 访达的“压缩”（`ditto -c -k`）给每个文件都设了这一位（大小和校验值写在内容后面）。照原文做，§11 第 2 件“改坏一个包、在访达里压缩、再安装”会被说成“用了不接受的写法”而不是“签名之后被改过”，而且现在能装的访达压缩包也装不上了。**做法：** `zip::Limits` 多一项 `allow_descriptor`：插件包允许（大小和 CRC 取中央目录的，照样逐个核对），资源包和来件仍然拒绝（OneDesk 自己写的从来不用它）。Z7 对这种条目不比本地头里的 CRC 和大小（那里是 0）。
2. **错误码给界面的是 §3.8 那一组。** §3.2 写“`params.reason = reason.code()`”，§3.8 的表只有 `tooNew`、`blobMismatch`、`duplicateEntry`、`corrupt`、`unsupported`、`notZip` 和保留的 `badPackage`。**做法：** 内核按 §3.8：`unsafePath`、`tooBig`、`missing`、`badJson`、`schema` 都报成 `badPackage`（“不是一个合格的包”），其余照 `reason.code()`。主进程装插件包时照旧用它自己的那套（`notPackage`、`unsafePath`……），只是读 zip 换成了格式库。插件包里的链接从此报 `unsafePath`（设计 Z11），原来的 `symlink` 只剩“文件夹里有链接”这一种。
3. **样本的私钥没有留，§3.9 的“用 `v1-student.odpack` 导入、再用同一出版者的第 2 版更新”没法用样本本身做。** 同一出版者要用同一把私钥签第 2 版，而样本的私钥按设计不入库。**做法：** 样本测试（格式库）只管“读得出、验得过、内容不变、改一个字节验不过”；跨版本的那几条（第 1 版副本被第 2 版更新、第 1 版存档重印出第 2 版、第 1 版来件的回件是第 2 版）在内核测试里用测试时现生成的工作区身份做出第 1 版文件（`tests/common` 的 `as_format_1`，写法就是冻结的第 1 版读法的逆过程）。
4. **第 2 版读出来时，`PackageFile.publisher_key` 填的是 `signature.json` 里验过的公钥。** 设计 §3.5.3 说内核判断“同一出版者”时第 2 版取 `signature.json` 的公钥。为了内核里只有一种写法，格式库读第 2 版时把验过的公钥放进 `publisher_key`（签名不对、没签名时为空），`signature` 永远为空；写的时候这两项不写进 `package.json`。
5. **第 1 版的结构单独冻结一份。** §3.3 说 `PackageFile` 拆成两版的读法。第 1 版的签名盖的是“已知键重写一遍”，以后 `PackageFile` 一加字段，第 1 版的签名原文就变了。所以格式库的 `package::v1` 里留了一份第 1 版的 `Package`、`Row`、`Sealed`、`Letter`，第 1 版只按它们读、算签名，再转成现在的类型。
6. **第 2、3 步合成一次提交。** 第 2 步“只搬不改”要求内核还写第 1 版，但格式库按 R7 不再有第 1 版的写法；为了不另造一份第 1 版的写法，搬家和出第 2 版一起做、一起验。
7. **签了名以后，从前没签名的版本还能不能用（§4.5 手工复制那一段）。** 照“有记录、包没签名 → 不加载（`signedBefore`）”字面做，一个插件从没签名换成签了名（第 7 条，`firstSigned`）的那一刻，已经装着、正在用的没签名旧版本就全加载不了了，正在用的插件突然停掉。**做法：** 记录多一项 `unsignedUpTo`：记下的那一刻已经装着的没签名版本里最高的那个版本号。版本号不超过它的没签名版本照常加载（它们本来就在）；更新的没签名版本照旧不加载。安装时的第 4 条不变（新装的没签名包一律 `signedBefore`）。
8. **“第一次见到时启用”也记成一次确认（§5.3）。** “能用”的第三种情况“没有任何权限且这个工作区从没见过这个插件”，在第一次见到的那一刻之后就不再成立（已经“见过”了），下一次挑版本时又会被判成不能用。**做法：** 第一次见到、因为没有权限而启用的那个版本，同时记一条 `confirmed.<版本>`（空的权限表）。效果和设计说的一样，只是落在了记录里。
9. **协议字段写成可选的。** §4.6 的 `InstallPreview.programs`、`PluginVersion.programs` 写成 `Option`（不带外部程序时不出现），和同一结构里其他新字段一样是可选字段，旧的界面代码不用改。
10. **`onedesk-plugin check` 报的签名状态**（§3.2 的表）：结果里多一项 `signing`，写法同索引（§4.8）。
11. **固定了版本的插件，以前在一种情况下照样会被换掉**（原有的毛病，做 §5.5 的测试时发现）。挑“正在用哪个版本”时只看记下的 `active`；一个插件如果是靠“确认权限”启用的，从来没记过 `active`，固定版本之后出现更新的可用版本，重新扫描时就被换过去了。**做法：** 挑版本时先看固定的版本，再看记下的。只改这一行，其余不动。
12. **程序书的“安装试用”原来没有签名（§4.5 写错了）。** 设计 §4.5 说“安装试用”构建的包是用本工作区的身份签的、走第 6、7 条；实际上它把文件写进一个文件夹再请求安装，**没有签名**。程序书是外置插件，照第 8 条，它代为请求的没签名的包会被拒（`unsignedRequest`）——“安装试用”在真实的 OneDesk 里会整个用不了。界面测试没测出来，是因为测试工具把外置的官方插件也当作“随应用安装”的（见 `docs/handoff/todo.md`）。**做法（照设计的本意）：** “安装试用”改成用 `host.plugins.build` 做一个签了名的开发版插件包（`<编号>-<版本>-dev.<n>.odplugin`，写在构建页的文件夹里），再请求安装这个包；确认框写“出版者：你自己”。代价：和“构建…”一样，**要先有身份**才能试用（没有身份时说“先在‘我的身份’建一个”）。程序书 0.1.2。

